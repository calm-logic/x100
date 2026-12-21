mod common;

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use common::*;
use x100_client::{Client, Options};
use x100_core::action::{
    Action, ActionEvent, ActionKind, Classification, ClassifiedBy, Request, Risk,
};
use x100_core::effort::Effort;
use x100_core::event::{ProjectEvent, Seq};
use x100_core::harness::ModelName;
use x100_core::id::{ActionId, AgentId, HarnessId, MachineId, ProjectId, RunId, TaskId};
use x100_core::party::Actor;
use x100_core::run::{Lease, LeaseStart, RunPurpose, View};
use x100_core::terminal::{Chunk, ChunkKind};
use x100_core::thread::{
    ItemBody, NewThreadItem, Partial, Pos, Step, SubEnd, ThreadInfo, ThreadItem, ThreadKey,
    ThreadState, TurnEnd, View as ThreadView,
};
use x100_core::time::{FakeClock, Timestamp};
use x100_proto::{
    ListThreads, ReadTerminal, ReadThread, ReadToolUsage, SearchThreads, ThreadMatches, ThreadPage,
};
use x100_store::ProjectStore;

const T0: u64 = 1_794_387_600_000;

struct Rig {
    stop: x100d::Stop,
    task: Option<tokio::task::JoinHandle<x100d::Ended>>,
    clock: FakeClock,
    client: Client,
    project: ProjectId,
    store: ProjectStore,
    agent: AgentId,
    next_id: AtomicU64,
    _env: Env,
}

impl Rig {
    async fn start() -> Rig {
        let env = Env::new();
        let clock = FakeClock::new(Timestamp::from_millis(T0));
        let mut config = env.config();
        config.clock = Arc::new(clock.clone());
        config.fake_clock = Some(clock.clone());
        let daemon = x100d::Daemon::start(config)
            .await
            .expect("the daemon starts");
        let (handle, stop) = (daemon.handle(), daemon.stop_handle());
        let task = tokio::spawn(daemon.run());
        let mut options = Options::new(env.socket(), "test");
        options.startup_timeout = STARTUP;
        let client = Client::connect(options).await.unwrap();
        on_any_host(&client).await;
        let project = create_project(&client, &env, "threads").await;
        let store = handle.project_store(project).expect("the project's stores");
        let agent = client.with_state(|s| s.projects[&project].project().unwrap().lead);
        Rig {
            stop,
            task: Some(task),
            clock,
            client,
            project,
            store,
            agent,
            next_id: AtomicU64::new(1),
            _env: env,
        }
    }

    async fn finish(mut self) {
        self.stop.now();
        self.task.take().unwrap().await.unwrap();
    }

    fn at(&self, ms: u64) {
        self.clock.set(Timestamp::from_millis(T0 + ms)).unwrap();
    }

    fn say(&self, lease: Lease, ms: u64, body: ItemBody) -> Pos {
        let key = ThreadKey::run(self.agent, lease.run);
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let mut item = NewThreadItem::for_run(
            &key,
            lease,
            lease.run,
            format!("item-{id}"),
            Timestamp::from_millis(T0 + ms),
            body,
        );
        item.turn = Some(1);
        self.store.threads.upsert(item).unwrap().1.position
    }

    fn text(&self, lease: Lease, ms: u64, text: &str) -> Pos {
        self.say(lease, ms, ItemBody::Text { text: text.into() })
    }

    fn propose(&self, lease: Lease, n: u128, command: &str) -> ActionId {
        let id = ActionId::from_u128(n);
        self.store
            .log
            .append(
                Actor::Daemon,
                ProjectEvent::ActionProposed(Action {
                    id,
                    agent: self.agent,
                    request: Request::Command {
                        lease,
                        command: command.into(),
                    },
                }),
            )
            .unwrap();
        id
    }

    fn rule(&self, action: ActionId, event: ActionEvent) -> Seq {
        self.store
            .log
            .append(Actor::Daemon, ProjectEvent::Action { action, event })
            .unwrap()
            .seq
    }

    fn classified() -> ActionEvent {
        ActionEvent::Classified(Classification {
            kind: ActionKind::Other,
            risk: Risk::Medium,
            by: ClassifiedBy::Rules,
            why: "a command that deletes".into(),
        })
    }

    async fn read(&self, key: &ThreadKey, after: Option<Pos>, limit: u32) -> ThreadPage {
        self.client
            .request(ReadThread {
                project: self.project,
                thread: x100_core::thread::ThreadAddress::Run(key.clone()),
                after,
                limit,
            })
            .await
            .unwrap()
    }

    async fn pages(&self, key: &ThreadKey, limit: u32) -> Vec<ThreadItem> {
        let (mut rows, mut after) = (Vec::new(), None);
        loop {
            let page = self.read(key, after, limit).await;
            assert!(page.slice.rows.len() <= limit as usize);
            rows.extend(page.slice.rows);
            after = page.slice.cursor;
            if !page.slice.more {
                return rows;
            }
        }
    }

    async fn list(&self, agent: Option<AgentId>, task: Option<TaskId>) -> Vec<ThreadInfo> {
        self.client
            .request(ListThreads {
                project: self.project,
                agent,
                task,
            })
            .await
            .unwrap()
            .threads
    }
}

fn positions(rows: &[ThreadItem]) -> Vec<Pos> {
    rows.iter().map(|r| r.position).collect()
}

fn steps(rows: &[ThreadItem]) -> Vec<Step> {
    rows.iter()
        .filter_map(|r| match &r.body {
            ItemBody::Action { steps, .. } => steps.last().map(|s| s.step.clone()),
            _ => None,
        })
        .collect()
}

fn said(rows: &[ThreadItem]) -> Vec<String> {
    rows.iter()
        .filter_map(|r| match &r.body {
            ItemBody::Text { text } => Some(text.clone()),
            _ => None,
        })
        .collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn two_connections_of_one_agent_on_two_tasks_are_two_threads_and_a_task_lists_its_own() {
    let r = Rig::start().await;
    let (a, b) = (
        Lease::first(RunId::from_u128(11)),
        Lease::first(RunId::from_u128(12)),
    );
    let (task_a, task_b) = (TaskId::from_u128(21), TaskId::from_u128(22));
    for (i, ms) in (1..=3u64).zip([10, 20, 30]) {
        for (d, task, name) in [(a, task_a, "a"), (b, task_b, "b")] {
            let key = ThreadKey::run(r.agent, d.run);
            let mut item = NewThreadItem::for_run(
                &key,
                d,
                d.run,
                format!("{name}-{i}"),
                Timestamp::from_millis(T0 + ms),
                ItemBody::Text {
                    text: format!("{name}{i}"),
                },
            );
            item.task_id = Some(task);
            item.turn = Some(1);
            r.store.threads.upsert(item).unwrap();
        }
    }
    let threads = r.list(Some(r.agent), None).await;
    assert_eq!(threads.len(), 2, "{threads:#?}");
    assert_ne!(threads[0].key, threads[1].key);
    assert!(threads.iter().all(|t| t.entries == 3));
    let only_b = r.list(None, Some(task_b)).await;
    assert_eq!(only_b.len(), 1);
    assert_eq!(only_b[0].key, ThreadKey::run(r.agent, b.run));
    assert_eq!(only_b[0].task, Some(task_b));
    for (d, want) in [(a, ["a1", "a2", "a3"]), (b, ["b1", "b2", "b3"])] {
        let rows = r.pages(&ThreadKey::run(r.agent, d.run), 2).await;
        assert_eq!(said(&rows), want);
    }
    let missing = r
        .client
        .request(ReadThread {
            project: r.project,
            thread: x100_core::thread::ThreadAddress::Run(ThreadKey::run(
                r.agent,
                RunId::from_u128(99),
            )),
            after: None,
            limit: 10,
        })
        .await
        .unwrap_err();
    assert!(
        matches!(missing, x100_client::ClientError::Rpc(e) if e.code == x100_proto::ErrorCode::NotFound)
    );
    r.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_builder_searches_threads_through_the_daemon_and_reads_a_window_around_a_hit() {
    let r = Rig::start().await;
    let d = Lease::first(RunId::from_u128(31));
    for (ms, text) in [
        (10, "tomato soup"),
        (20, "zucchini bread"),
        (30, "pepper stew"),
    ] {
        r.text(d, ms, text);
    }
    let search = |filter| {
        let client = r.client.clone();
        let project = r.project;
        async move {
            client
                .request(SearchThreads {
                    project,
                    filter: Box::new(filter),
                })
                .await
                .unwrap()
        }
    };
    let ThreadMatches { passages, .. } = search(x100_core::thread_search::Query {
        query: Some("zucchini".into()),
        ..Default::default()
    })
    .await;
    assert_eq!(passages.len(), 1, "{passages:#?}");
    let hit = &passages[0];
    assert_eq!(hit.quote, "zucchini bread");
    assert_eq!(hit.reference.agent, Some(r.agent));
    assert_eq!(hit.reference.run, Some(d.run));
    let ThreadMatches { passages, .. } = search(x100_core::thread_search::Query {
        around: Some(hit.reference.clone()),
        ..Default::default()
    })
    .await;
    assert!(
        passages.iter().any(|p| p.reference == hit.reference),
        "{passages:#?}"
    );
    assert!(
        passages
            .iter()
            .all(|p| p.reference.thread == hit.reference.thread)
    );
    let ThreadMatches { passages, .. } = search(x100_core::thread_search::Query {
        query: Some("rutabaga".into()),
        ..Default::default()
    })
    .await;
    assert!(passages.is_empty());
    r.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_gates_steps_are_placed_where_they_happened_among_the_transcript_and_paging_loses_none()
{
    let r = Rig::start().await;
    let d = Lease::first(RunId::from_u128(11));
    r.text(d, 100, "before");
    r.at(200);
    let action = r.propose(d, 31, "rm -rf build");
    r.text(d, 205, "while it waits");
    r.at(210);
    r.rule(action, Rig::classified());
    r.rule(action, ActionEvent::Held);
    r.at(300);
    r.rule(action, ActionEvent::Approved);
    r.rule(action, ActionEvent::CarriedOut);
    r.text(d, 400, "after");
    let key = ThreadKey::run(r.agent, d.run);

    let whole = r.pages(&key, 500).await;
    let shape: Vec<String> = whole
        .iter()
        .map(|row| match &row.body {
            ItemBody::Text { text } => text.clone(),
            ItemBody::Action { steps, .. } => format!("{:?}", steps.last().unwrap().step)
                .split([' ', '{'])
                .next()
                .unwrap()
                .to_owned(),
            other => panic!("{other:?}"),
        })
        .collect();
    assert_eq!(
        shape,
        [
            "before",
            "Proposed",
            "while it waits",
            "Classified",
            "Held",
            "Approved",
            "CarriedOut",
            "after"
        ],
        "{whole:#?}"
    );
    for limit in [1, 2, 3, 5] {
        assert_eq!(
            positions(&r.pages(&key, limit).await),
            positions(&whole),
            "limit {limit}"
        );
    }
    let mut view = ThreadView::default();
    view.extend(whole);
    let blocks = view
        .blocks
        .iter()
        .filter(|b| matches!(b, x100_core::thread::Block::Action(_)))
        .count();
    assert_eq!(blocks, 1);
    r.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn rows_of_equal_time_are_in_one_order_across_every_page_boundary() {
    let r = Rig::start().await;
    let d = Lease::first(RunId::from_u128(11));
    for i in 0..4 {
        r.text(d, 0, &format!("said {i}"));
    }
    let a1 = r.propose(d, 31, "one");
    r.rule(a1, Rig::classified());
    let a2 = r.propose(d, 32, "two");
    r.rule(a2, Rig::classified());
    let key = ThreadKey::run(r.agent, d.run);
    let whole = r.pages(&key, 500).await;
    let kinds: Vec<&str> = whole
        .iter()
        .map(|row| match row.body {
            ItemBody::Action { .. } => "e",
            _ => "t",
        })
        .collect();
    assert_eq!(
        kinds,
        ["t", "t", "t", "t", "e", "e", "e", "e"],
        "{whole:#?}"
    );
    assert!(whole.windows(2).all(|w| w[0].position < w[1].position));
    for limit in [1, 2, 3, 4, 5, 7] {
        assert_eq!(
            positions(&r.pages(&key, limit).await),
            positions(&whole),
            "limit {limit}"
        );
    }
    assert_eq!(positions(&r.pages(&key, 3).await), positions(&whole));
    r.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_ruling_that_comes_after_the_last_transcript_entry_reaches_a_follower() {
    let r = Rig::start().await;
    let d = Lease::first(RunId::from_u128(11));
    r.text(d, 0, "I will run it.");
    let action = r.propose(d, 31, "rm -rf build");
    let key = ThreadKey::run(r.agent, d.run);
    let mut follow = r
        .client
        .follow_thread(r.project, key.clone(), None)
        .await
        .unwrap();
    let mut seen = Vec::new();
    for _ in 0..2 {
        let (_, row) = tokio::time::timeout(WAIT, follow.next())
            .await
            .unwrap()
            .unwrap();
        seen.push(row);
    }
    assert_eq!(said(&seen), ["I will run it."]);
    assert_eq!(steps(&seen), [Step::Proposed]);
    r.at(500);
    r.rule(action, Rig::classified());
    r.rule(action, ActionEvent::Held);
    r.at(900);
    r.rule(action, ActionEvent::Approved);
    r.rule(action, ActionEvent::CarriedOut);
    let mut later = Vec::new();
    for _ in 0..4 {
        let (cursor, row) = tokio::time::timeout(WAIT, follow.next())
            .await
            .unwrap()
            .unwrap();
        assert!(cursor.is_some());
        later.push(row);
    }
    let got = steps(&later);
    assert_eq!(got.len(), 4);
    assert!(matches!(got[0], Step::Classified { .. }));
    assert_eq!(got[1..], [Step::Held, Step::Approved, Step::CarriedOut]);
    seen.extend(later);
    assert_eq!(positions(&seen), positions(&r.pages(&key, 500).await));
    drop(follow);
    let mut again = r
        .client
        .follow_thread(r.project, key, Some(Pos(1)))
        .await
        .unwrap();
    let (_, first) = tokio::time::timeout(WAIT, again.next())
        .await
        .unwrap()
        .unwrap();
    assert!(matches!(first.body, ItemBody::Action { .. }));
    r.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_subagent_is_a_thread_under_the_call_that_spawned_it_and_a_late_one_is_still_attributed()
{
    let r = Rig::start().await;
    let d = Lease::first(RunId::from_u128(11));
    r.say(d, 10, ItemBody::TurnStarted);
    r.say(
        d,
        20,
        ItemBody::ToolCall {
            call: "toolu_a".into(),
            name: "Agent".into(),
            input: serde_json::json!({"description": "look"}),
        },
    );
    r.say(
        d,
        30,
        ItemBody::SubagentStart {
            call: "toolu_a".into(),
            child_run: Some(RunId::subagent(d.run, "toolu_a")),
            kind: Some("Explore".into()),
            description: Some("look".into()),
            model: Some("claude-haiku-5-5".into()),
            agent: Some("a1".into()),
        },
    );
    let child = |ms: u64, text: &str| {
        let key = ThreadKey::run(r.agent, d.run).child("toolu_a");
        let id = r.next_id.fetch_add(1, Ordering::Relaxed);
        let mut item = NewThreadItem::for_run(
            &key,
            d,
            RunId::subagent(d.run, "toolu_a"),
            format!("child-{id}"),
            Timestamp::from_millis(T0 + ms),
            ItemBody::Text { text: text.into() },
        );
        item.turn = Some(1);
        r.store.threads.upsert(item).unwrap();
    };
    child(40, "the log is in x100-store");
    r.say(
        d,
        50,
        ItemBody::TurnEnded {
            how: TurnEnd::Completed,
        },
    );
    child(60, "and read in x100d");
    r.say(
        d,
        70,
        ItemBody::SubagentEnd {
            call: "toolu_a".into(),
            how: SubEnd::Completed {
                summary: Some("found it".into()),
            },
        },
    );
    let key = ThreadKey::run(r.agent, d.run);
    let own = r.pages(&key, 500).await;
    assert!(said(&own).is_empty(), "{own:#?}");
    let mut view = ThreadView::default();
    view.extend(own);
    let sub = view.subagent_of("toolu_a").expect("its block");
    assert!(sub.ended.is_some());
    assert_eq!(sub.kind.as_deref(), Some("Explore"));
    let childs = r.pages(&key.child("toolu_a"), 500).await;
    assert_eq!(
        said(&childs),
        ["the log is in x100-store", "and read in x100d"]
    );
    assert!(
        childs.iter().all(|row| row.turn == Some(1)),
        "the turn that spawned it"
    );

    let threads = r.list(Some(r.agent), None).await;
    let child_info = threads.iter().find(|t| t.key.is_child()).unwrap();
    assert_eq!(child_info.kind.as_deref(), Some("Explore"));
    assert_eq!(child_info.state, ThreadState::Ended);
    assert_eq!(child_info.entries, 2);
    r.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_subagent_whose_capture_is_partial_says_so_in_the_list_and_on_the_connections_thread() {
    let r = Rig::start().await;
    let d = Lease::first(RunId::from_u128(11));
    r.text(d, 10, "starting");
    r.say(
        d,
        20,
        ItemBody::CaptureGap {
            call: Some("agent:a9".to_owned()),
            why: Partial::Unattributed,
        },
    );
    let threads = r.list(Some(r.agent), None).await;
    let own = threads.iter().find(|t| !t.key.is_child()).unwrap();
    assert!(own.capture.is_partial(), "{own:#?}");
    r.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn what_a_terminal_connection_showed_only_on_its_screen_is_not_in_the_thread_but_is_in_its_terminal()
 {
    let r = Rig::start().await;
    let d = Lease::first(RunId::from_u128(11));
    r.store
        .log
        .append(
            Actor::Daemon,
            ProjectEvent::RunOpened(x100_core::run::Run {
                continues: None,
                id: d.run,
                agent: r.agent,
                purpose: RunPurpose::Work,
                task: None,
                parent: None,
            }),
        )
        .unwrap();
    r.store
        .log
        .append(
            Actor::Daemon,
            ProjectEvent::Run {
                run: d.run,
                event: x100_core::run::RunEvent::LeaseGranted {
                    generation: d.generation,
                    grant: x100_core::run::LeaseGrant {
                        harness: HarnessId::from_u128(9),
                        model: ModelName("claude-sonnet-5-5".into()),
                        effort: Effort::Medium,
                        machine: MachineId::from_u128(1),
                        view: View::Terminal,
                        why: LeaseStart::Wake,
                        chosen: Default::default(),
                    },
                },
            },
        )
        .unwrap();
    r.text(d, 10, "Waiting for your answer.");
    let prompt = "Do you trust the files in this folder? [y/n]";
    r.store
        .terminals
        .append(
            d,
            Chunk {
                at: Timestamp::from_millis(T0 + 12),
                what: ChunkKind::Output {
                    bytes: x100_proto::Bytes(prompt.as_bytes().to_vec()),
                },
            },
        )
        .unwrap();
    let key = ThreadKey::run(r.agent, d.run);
    let page = r.read(&key, None, 100).await;
    assert!(
        page.info.unwrap().terminal,
        "the thread says its raw terminal is recorded"
    );
    assert!(
        !format!("{:?}", page.slice.rows).contains("trust the files"),
        "the thread holds what the transcript holds"
    );
    let terminal = r
        .client
        .request(ReadTerminal {
            project: r.project,
            run: d.run,
            generation: Some(d.generation),
            after: None,
            limit: 100,
        })
        .await
        .unwrap();
    assert!(terminal.chunks.iter().any(|c| matches!(&c.chunk.what,
        ChunkKind::Output { bytes } if String::from_utf8_lossy(&bytes.0).contains("trust the files"))));
    r.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_follower_and_a_later_reader_see_one_order_at_one_millisecond() {
    let r = Rig::start().await;
    let d = Lease::first(RunId::from_u128(11));
    let key = ThreadKey::run(r.agent, d.run);
    r.text(d, 0, "first");
    let mut follow = r
        .client
        .follow_thread(r.project, key.clone(), None)
        .await
        .unwrap();
    let action = r.propose(d, 31, "cargo test");
    r.text(d, 0, "second");
    r.rule(action, Rig::classified());
    let mut live = Vec::new();
    for _ in 0..4 {
        let (_, row) = tokio::time::timeout(WAIT, follow.next())
            .await
            .unwrap()
            .unwrap();
        live.push(row);
    }
    let read = r.pages(&key, 500).await;
    assert_eq!(
        positions(&live),
        positions(&read),
        "live {live:#?}\nread {read:#?}"
    );
    let kinds: Vec<&str> = read
        .iter()
        .map(|row| match row.body {
            ItemBody::Action { .. } => "event",
            _ => "entry",
        })
        .collect();
    assert_eq!(kinds, ["entry", "event", "entry", "event"]);
    r.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_subagent_known_only_by_its_start_and_its_gap_is_still_a_thread_that_reads() {
    let r = Rig::start().await;
    let d = Lease::first(RunId::from_u128(11));
    r.text(d, 10, "starting");
    for body in [
        ItemBody::SubagentStart {
            call: "toolu_a".into(),
            child_run: Some(RunId::subagent(d.run, "toolu_a")),
            kind: Some("Explore".into()),
            description: Some("look".into()),
            model: None,
            agent: Some("a1".into()),
        },
        ItemBody::CaptureGap {
            call: Some("toolu_a".into()),
            why: Partial::Gap {
                detail: "its file never appeared".into(),
            },
        },
        ItemBody::SubagentEnd {
            call: "toolu_a".into(),
            how: SubEnd::Completed { summary: None },
        },
    ] {
        r.say(d, 20, body);
    }
    let threads = r.list(Some(r.agent), None).await;
    let child = threads
        .iter()
        .find(|t| t.key.is_child())
        .unwrap_or_else(|| panic!("no thread for the subagent: {threads:#?}"));
    assert_eq!(child.key, ThreadKey::run(r.agent, d.run).child("toolu_a"));
    assert_eq!((child.entries, child.kind.as_deref()), (0, Some("Explore")));
    assert!(child.capture.is_partial(), "{child:#?}");
    assert_eq!(child.state, ThreadState::Ended);
    let page = r.read(&child.key, None, 10).await;
    assert!(page.slice.rows.is_empty());
    assert_eq!(page.info.unwrap().key, child.key);
    r.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn steering_the_lead_is_a_message_in_the_projects_chat_and_a_bad_target_is_refused() {
    use x100_client::ClientError;
    use x100_core::message::Route;
    use x100_proto::ErrorCode;

    let rig = Rig::start().await;
    let body = "Please check the revised drawing.";
    let before = rig.store.log.with_state(|s| s.chat().len());
    for (agent, text, expected) in [
        (AgentId::from_u128(848), body, ErrorCode::NotFound),
        (rig.agent, " ", ErrorCode::Rejected),
    ] {
        let result = rig
            .client
            .steer(rig.project, agent, text.into(), vec![])
            .await;
        assert!(matches!(result, Err(ClientError::Rpc(error)) if error.code == expected));
    }
    rig.client
        .steer(rig.project, rig.agent, body.into(), vec![])
        .await
        .unwrap();
    let lead_page = rig
        .client
        .request(ReadThread {
            project: rig.project,
            thread: x100_core::thread::ThreadAddress::lead(),
            after: None,
            limit: 100,
        })
        .await
        .unwrap();
    let mut lead_view = x100_core::thread::View::default();
    for row in lead_page.slice.rows {
        lead_view.push(row);
    }
    rig.store.log.with_state(|s| {
        let message = s.messages().find(|m| m.message.body == body).unwrap();
        assert_eq!(message.message.route, Route::BuilderToLead);
        assert_eq!(s.chat().len(), before + 1);
        let rows = x100_client::thread_view::interleave_lead_chat(Vec::new(), &lead_view, s, false);
        assert!(rows.iter().any(|row| matches!(
            &row.item,
            x100_client::thread_view::Item::Posted(post) if post.by == x100_client::thread_view::By::Builder && post.text == body
        )));
    });
    rig.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn steering_saves_only_the_recipients_pick_and_rejects_the_whole_message_on_error() {
    use x100_client::ClientError;
    use x100_core::agent::Agent;
    use x100_core::message::{ChatPick, Route};
    use x100_proto::{ErrorCode, GetProject, PauseProject};

    let rig = Rig::start().await;
    let project = rig.project;
    let client = &rig.client;
    client.request(PauseProject { project }).await.unwrap();
    let worker = AgentId::from_u128(422);
    let other = AgentId::from_u128(423);
    for (id, name) in [(worker, "Writer"), (other, "Editor")] {
        rig.store
            .log
            .append(
                Actor::Agent(rig.agent),
                ProjectEvent::AgentAdded(Agent {
                    id,
                    name: name.into(),
                }),
            )
            .unwrap();
    }
    let pick = ChatPick {
        model: Some(ModelName("fake-small".into())),
        effort: Some(Effort::Medium),
        fix_subagents: false,
    };
    let send = |agent, body: &str, pick| {
        client.steer_with(project, agent, body.to_owned(), vec![], Some(pick))
    };
    send(worker, "Check the copy.", pick.clone()).await.unwrap();
    client
        .steer(project, worker, "And the heading.".into(), vec![])
        .await
        .unwrap();
    let state = client.request(GetProject { project }).await.unwrap();
    assert_eq!(state.agent_pick(worker), Some(&pick));
    assert_eq!(state.agent_pick(other), None);
    assert_eq!(state.project().unwrap().chat_pick, None);
    assert_eq!(state.agent(worker).unwrap().inbox.waiting().count(), 2);
    let fixed = ChatPick {
        fix_subagents: true,
        ..pick.clone()
    };
    for (recipient, bad, why) in [
        (rig.agent, pick.clone(), "project chat"),
        (worker, fixed.clone(), "Fix subagents"),
        (
            worker,
            ChatPick {
                model: Some(ModelName("unknown".into())),
                ..pick.clone()
            },
            "provider",
        ),
        (
            worker,
            ChatPick {
                effort: Some(Effort::Max),
                ..pick.clone()
            },
            "effort",
        ),
    ] {
        let err = send(recipient, "Rejected", bad).await.unwrap_err();
        assert!(
            matches!(&err, ClientError::Rpc(e) if e.code == ErrorCode::Rejected && e.message.contains(why)),
            "{err:?}"
        );
    }
    rig.store
        .log
        .append(
            Actor::Builder,
            ProjectEvent::ChatPickSet(Some(fixed.clone())),
        )
        .unwrap();
    let err = send(other, "Rejected", pick.clone()).await.unwrap_err();
    assert!(
        matches!(err, ClientError::Rpc(e) if e.code == ErrorCode::Rejected && e.message.contains("Fix subagents"))
    );
    let state = client.request(GetProject { project }).await.unwrap();
    assert_eq!(state.agent_pick(worker), Some(&pick));
    assert_eq!(state.agent_pick(other), None);
    assert!(!state.messages().any(|m| m.message.body == "Rejected"));
    send(worker, "Automatic.", ChatPick::default())
        .await
        .unwrap();
    let state = client.request(GetProject { project }).await.unwrap();
    assert_eq!(state.agent_pick(worker), None);
    assert_eq!(state.project().unwrap().chat_pick.as_ref(), Some(&fixed));
    assert_eq!(
        state
            .messages()
            .filter(|m| m.message.route == Route::BuilderToAgent { to: worker })
            .count(),
        3
    );
    rig.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_builder_reads_where_an_agents_tokens_go_by_tool_across_pages_and_subagents() {
    let r = Rig::start().await;
    let d = Lease::first(RunId::from_u128(41));
    let key = ThreadKey::run(r.agent, d.run);
    let put = |key: &ThreadKey, n: u64, body: ItemBody| {
        let mut item = NewThreadItem::for_run(
            key,
            d,
            d.run,
            format!("tu-{n}"),
            Timestamp::from_millis(T0 + n),
            body,
        );
        item.turn = Some(1);
        r.store.threads.upsert(item).unwrap();
    };
    let call = |n: u64, name: &str, input: serde_json::Value| {
        put(
            &key,
            n,
            ItemBody::ToolCall {
                call: format!("c{n}"),
                name: name.into(),
                input,
            },
        )
    };
    let result = |n: u64, size: usize| {
        put(
            &key,
            n + 1,
            ItemBody::ToolResult {
                call: format!("c{n}"),
                output: "x".repeat(size),
                is_error: false,
            },
        )
    };
    call(
        1,
        "Bash",
        serde_json::json!({"command": "cd x && cargo build 2>&1 | tail -3"}),
    );
    result(1, 400);
    for n in (3..=520).step_by(2) {
        call(n, "Read", serde_json::json!({"file_path": "/a"}));
        result(n, 40);
    }
    put(
        &key,
        600,
        ItemBody::Text {
            text: "done".into(),
        },
    );
    let child = key.child("toolu_a");
    put(
        &child,
        700,
        ItemBody::ToolCall {
            call: "k1".into(),
            name: "Bash".into(),
            input: serde_json::json!({"command": "git log"}),
        },
    );
    put(
        &child,
        701,
        ItemBody::ToolResult {
            call: "k1".into(),
            output: "y".repeat(80),
            is_error: false,
        },
    );
    put(
        &child,
        702,
        ItemBody::Text {
            text: "found".into(),
        },
    );

    let usage = |agent| {
        r.client.request(ReadToolUsage {
            project: r.project,
            agent,
        })
    };
    let own = usage(Some(r.agent)).await.unwrap();
    assert_eq!(own, usage(None).await.unwrap());
    assert_eq!(own.total.calls, 259 + 2);
    assert_eq!(own.total.result_tokens, 100 + 259 * 10 + 20);
    let tools: Vec<_> = own
        .by_tool
        .iter()
        .map(|t| (t.name.as_str(), t.calls))
        .collect();
    assert_eq!(tools, [("Read", 259), ("Bash", 2)]);
    let cargo = own.by_program.iter().find(|p| p.name == "cargo").unwrap();
    assert_eq!(
        (cargo.calls, cargo.trimmed, cargo.carried_tokens),
        (1, 1, 100 * 260)
    );
    let git = own.by_program.iter().find(|p| p.name == "git").unwrap();
    assert_eq!((git.calls, git.carried_tokens), (1, 20));
    assert_eq!(own.top_calls[0].position, Pos(1));
    assert_eq!(own.top_calls[0].thread, key.to_string());
    assert_eq!(own.input_tokens, 0);

    let missing = usage(Some(AgentId::from_u128(99))).await.unwrap_err();
    assert!(
        matches!(missing, x100_client::ClientError::Rpc(e) if e.code == x100_proto::ErrorCode::NotFound)
    );
    r.finish().await;
}
