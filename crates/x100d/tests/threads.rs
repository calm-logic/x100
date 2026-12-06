//! Threads through a daemon in this process: what one driver, and each subagent it spawned, saw
//! and did, read from the agent's transcript and the project's log through one cursor, a page at a
//! time or followed.
//!
//! The transcript and the log are written straight into the project's stores, as the orchestrator
//! writes them, so a test can say exactly when each row happened. The clock is a fake one that
//! moves only when a test moves it.

mod common;

use std::sync::Arc;

use common::*;
use x100_client::{Client, Options};
use x100_core::action::{
    Action, ActionEvent, ActionKind, Classification, ClassifiedBy, Request, Risk,
};
use x100_core::driver::{Driver, Purpose, StartReason, View};
use x100_core::effort::Effort;
use x100_core::event::{ProjectEvent, Seq};
use x100_core::harness::ModelName;
use x100_core::id::{ActionId, AgentId, DriverId, HarnessId, MachineId, ProjectId, TaskId};
use x100_core::party::Actor;
use x100_core::terminal::{Chunk, ChunkKind};
use x100_core::thread::{
    Cursor, Origin, Row, RowItem, Step, ThreadInfo, ThreadKey, ThreadState, View as ThreadView,
};
use x100_core::time::{FakeClock, Timestamp};
use x100_core::transcript::{Entry, Item, Partial, Pos, SubEnd, SubEvent};
use x100_proto::{ListThreads, ReadTerminal, ReadThread, SearchThreads, ThreadMatches, ThreadPage};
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
        let project = create_project(&client, &env, "threads").await;
        let store = handle.project_store(project).expect("the project's stores");
        let agent = client.with_state(|s| s.projects[&project].project().unwrap().ceo);
        Rig {
            stop,
            task: Some(task),
            clock,
            client,
            project,
            store,
            agent,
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

    /// The driver's own entry at `ms` after the start.
    fn say(&self, driver: DriverId, ms: u64, item: Item) -> Pos {
        let mut e = Entry::new(Timestamp::from_millis(T0 + ms), driver, item);
        e.turn = Some(1);
        self.store.transcripts.append(self.agent, e).unwrap()
    }

    fn text(&self, driver: DriverId, ms: u64, text: &str) -> Pos {
        self.say(driver, ms, Item::Text { text: text.into() })
    }

    /// An action of `driver`'s, proposed now.
    fn propose(&self, driver: DriverId, n: u128, command: &str) -> ActionId {
        let id = ActionId::from_u128(n);
        self.store
            .log
            .append(
                Actor::Daemon,
                ProjectEvent::ActionProposed(Action {
                    id,
                    agent: self.agent,
                    request: Request::Command {
                        driver,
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

    async fn read(&self, key: &ThreadKey, after: Cursor, limit: u32) -> ThreadPage {
        self.client
            .request(ReadThread {
                project: self.project,
                thread: key.clone(),
                after,
                limit,
            })
            .await
            .unwrap()
    }

    /// Every row of a thread, a page at a time, with each page's cursor.
    async fn pages(&self, key: &ThreadKey, limit: u32) -> Vec<Row> {
        let (mut rows, mut after) = (Vec::new(), Cursor::default());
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

fn origins(rows: &[Row]) -> Vec<Origin> {
    rows.iter().map(|r| r.origin).collect()
}

fn steps(rows: &[Row]) -> Vec<Step> {
    rows.iter()
        .filter_map(|r| match &r.item {
            RowItem::Action(a) => Some(a.step.clone()),
            _ => None,
        })
        .collect()
}

fn said(rows: &[Row]) -> Vec<String> {
    rows.iter()
        .filter_map(|r| match &r.item {
            RowItem::Entry {
                item: Item::Text { text },
            } => Some(text.clone()),
            _ => None,
        })
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn two_drivers_of_one_agent_on_two_tasks_are_two_threads_and_a_task_lists_its_own() {
    let r = Rig::start().await;
    let (a, b) = (DriverId::from_u128(11), DriverId::from_u128(12));
    let (task_a, task_b) = (TaskId::from_u128(21), TaskId::from_u128(22));
    // The agent serves two tasks at once, each in a driver of its own, so their entries
    // interleave in the agent's one numbering.
    for (i, ms) in (1..=3u64).zip([10, 20, 30]) {
        for (d, task, name) in [(a, task_a, "a"), (b, task_b, "b")] {
            let mut e = Entry::new(
                Timestamp::from_millis(T0 + ms),
                d,
                Item::Text {
                    text: format!("{name}{i}"),
                },
            );
            (e.task, e.turn) = (Some(task), Some(1));
            r.store.transcripts.append(r.agent, e).unwrap();
        }
    }
    let threads = r.list(Some(r.agent), None).await;
    assert_eq!(threads.len(), 2, "{threads:#?}");
    assert_ne!(threads[0].key, threads[1].key);
    assert!(threads.iter().all(|t| t.entries == 3 && !t.historical));
    let only_b = r.list(None, Some(task_b)).await;
    assert_eq!(only_b.len(), 1);
    assert_eq!(only_b[0].key, ThreadKey::driver(r.agent, b));
    assert_eq!(only_b[0].task, Some(task_b));
    for (d, want) in [(a, ["a1", "a2", "a3"]), (b, ["b1", "b2", "b3"])] {
        let rows = r.pages(&ThreadKey::driver(r.agent, d), 2).await;
        assert_eq!(said(&rows), want);
    }
    // A thread that is not there is not found.
    let missing = r
        .client
        .request(ReadThread {
            project: r.project,
            thread: ThreadKey::driver(r.agent, DriverId::from_u128(99)),
            after: Cursor::default(),
            limit: 10,
        })
        .await
        .unwrap_err();
    assert!(
        matches!(missing, x100_client::ClientError::Rpc(e) if e.code == x100_proto::ErrorCode::NotFound)
    );
    r.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_builder_searches_threads_through_the_daemon_and_reads_a_window_around_a_hit() {
    let r = Rig::start().await;
    let d = DriverId::from_u128(31);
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
                .request(SearchThreads { project, filter })
                .await
                .unwrap()
        }
    };
    let ThreadMatches { passages } = search(x100_core::thread_search::Query {
        query: Some("zucchini".into()),
        ..Default::default()
    })
    .await;
    assert_eq!(passages.len(), 1, "{passages:#?}");
    let hit = &passages[0];
    assert_eq!(hit.quote, "zucchini bread");
    assert_eq!(hit.reference.agent, Some(r.agent));
    assert_eq!(hit.reference.run, Some(d));
    // The reference leads into its thread: a window around it holds the hit and what is near.
    let ThreadMatches { passages } = search(x100_core::thread_search::Query {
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
    // A word no thread holds finds nothing.
    let ThreadMatches { passages } = search(x100_core::thread_search::Query {
        query: Some("rutabaga".into()),
        ..Default::default()
    })
    .await;
    assert!(passages.is_empty());
    r.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_gates_steps_are_placed_where_they_happened_among_the_transcript_and_paging_loses_none()
{
    let r = Rig::start().await;
    let d = DriverId::from_u128(11);
    // before the command · the command is proposed · what the driver says as it waits · it is
    // rated, held, approved and done · after. Each entry is stored with the event it came after,
    // so this is the order whatever the clock says.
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
    let key = ThreadKey::driver(r.agent, d);

    let whole = r.pages(&key, 500).await;
    let shape: Vec<String> = whole
        .iter()
        .map(|row| match &row.item {
            RowItem::Entry {
                item: Item::Text { text },
            } => text.clone(),
            RowItem::Action(a) => format!("{:?}", a.step)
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
    // Every page size, down to one row, reads the same rows in the same order, so a page may end
    // between two events of the project.
    for limit in [1, 2, 3, 5] {
        assert_eq!(
            origins(&r.pages(&key, limit).await),
            origins(&whole),
            "limit {limit}"
        );
    }
    // The rows fold into one block for the action, from proposal to its outcome.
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

#[tokio::test(flavor = "multi_thread")]
async fn rows_of_equal_time_are_in_one_order_across_every_page_boundary() {
    // The clock never moves: every entry and every event of the project has the same time.
    let r = Rig::start().await;
    let d = DriverId::from_u128(11);
    for i in 0..4 {
        r.text(d, 0, &format!("said {i}"));
    }
    let a1 = r.propose(d, 31, "one");
    r.rule(a1, Rig::classified());
    let a2 = r.propose(d, 32, "two");
    r.rule(a2, Rig::classified());
    let key = ThreadKey::driver(r.agent, d);
    let whole = r.pages(&key, 500).await;
    // The transcript first where the milliseconds are equal, then the log in its own order.
    let kinds: Vec<&str> = whole
        .iter()
        .map(|row| match row.origin {
            Origin::Transcript { .. } => "t",
            Origin::Event { .. } => "e",
        })
        .collect();
    assert_eq!(
        kinds,
        ["t", "t", "t", "t", "e", "e", "e", "e"],
        "{whole:#?}"
    );
    let seqs: Vec<u64> = whole
        .iter()
        .filter_map(|r| match r.origin {
            Origin::Event { seq } => Some(seq.0),
            _ => None,
        })
        .collect();
    assert!(seqs.windows(2).all(|w| w[0] < w[1]));
    for limit in [1, 2, 3, 4, 5, 7] {
        assert_eq!(
            origins(&r.pages(&key, limit).await),
            origins(&whole),
            "limit {limit}"
        );
    }
    // Reading again changes nothing.
    assert_eq!(origins(&r.pages(&key, 3).await), origins(&whole));
    r.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_ruling_that_comes_after_the_last_transcript_entry_reaches_a_follower() {
    let r = Rig::start().await;
    let d = DriverId::from_u128(11);
    r.text(d, 0, "I will run it.");
    let action = r.propose(d, 31, "rm -rf build");
    let key = ThreadKey::driver(r.agent, d);
    let mut follow = r
        .client
        .follow_thread(r.project, key.clone(), Cursor::default())
        .await
        .unwrap();
    let mut seen = Vec::new();
    // What there already is: the entry and the proposal.
    for _ in 0..2 {
        let (_, row) = tokio::time::timeout(WAIT, follow.next())
            .await
            .unwrap()
            .unwrap();
        seen.push(row);
    }
    assert_eq!(said(&seen), ["I will run it."]);
    assert_eq!(steps(&seen), [Step::Proposed]);
    // The driver says nothing more. The ruling, and then the builder's approval and the
    // outcome, are all that follow, and each reaches the follower.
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
        assert!(cursor.events.is_some());
        later.push(row);
    }
    let got = steps(&later);
    assert_eq!(got.len(), 4);
    assert!(matches!(got[0], Step::Classified { .. }));
    assert_eq!(got[1..], [Step::Held, Step::Approved, Step::CarriedOut]);
    // The rows a follower had are what a read gives, once each.
    seen.extend(later);
    assert_eq!(origins(&seen), origins(&r.pages(&key, 500).await));
    // Following from where the last row left off hears nothing again.
    let (cursor, _) = (
        Cursor {
            transcript: Some(Pos(1)),
            events: Some(Seq(0)),
        },
        (),
    );
    drop(follow);
    let mut again = r
        .client
        .follow_thread(r.project, key, cursor)
        .await
        .unwrap();
    let (_, first) = tokio::time::timeout(WAIT, again.next())
        .await
        .unwrap()
        .unwrap();
    assert!(matches!(first.origin, Origin::Event { .. }));
    r.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_subagent_is_a_thread_under_the_call_that_spawned_it_and_a_late_one_is_still_attributed()
{
    let r = Rig::start().await;
    let d = DriverId::from_u128(11);
    r.say(d, 10, Item::TurnStarted);
    r.say(
        d,
        20,
        Item::ToolCall {
            call: "toolu_a".into(),
            name: "Agent".into(),
            input: serde_json::json!({"description": "look"}),
        },
    );
    r.say(
        d,
        30,
        Item::Subagent {
            call: "toolu_a".into(),
            event: SubEvent::Started {
                kind: Some("Explore".into()),
                description: Some("look".into()),
                model: Some("claude-haiku-5-5".into()),
                agent: Some("a1".into()),
            },
        },
    );
    // The subagent's own words, and a call of the driver that is not its own.
    let child = |ms: u64, text: &str| {
        let mut e = Entry::new(
            Timestamp::from_millis(T0 + ms),
            d,
            Item::Text { text: text.into() },
        );
        (e.turn, e.parent) = (Some(1), Some("toolu_a".into()));
        r.store.transcripts.append(r.agent, e).unwrap();
    };
    child(40, "the log is in x100-store");
    r.say(
        d,
        50,
        Item::TurnEnded {
            how: x100_core::transcript::TurnEnd::Completed,
        },
    );
    // After the turn ended, the subagent goes on, and ends.
    child(60, "and read in x100d");
    r.say(
        d,
        70,
        Item::Subagent {
            call: "toolu_a".into(),
            event: SubEvent::Ended {
                how: SubEnd::Completed {
                    summary: Some("found it".into()),
                },
            },
        },
    );
    let key = ThreadKey::driver(r.agent, d);
    let own = r.pages(&key, 500).await;
    // The driver's own thread holds its calls and the subagent's start and end, and none of the
    // subagent's words.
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

#[tokio::test(flavor = "multi_thread")]
async fn a_subagent_whose_capture_is_partial_says_so_in_the_list_and_on_the_drivers_thread() {
    let r = Rig::start().await;
    let d = DriverId::from_u128(11);
    r.text(d, 10, "starting");
    r.say(
        d,
        20,
        Item::Subagent {
            call: "agent:a9".to_owned(),
            event: SubEvent::Partial {
                why: Partial::Unattributed,
            },
        },
    );
    let threads = r.list(Some(r.agent), None).await;
    let own = threads.iter().find(|t| !t.key.is_child()).unwrap();
    assert!(own.capture.is_partial(), "{own:#?}");
    r.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn what_a_terminal_driver_showed_only_on_its_screen_is_not_in_the_thread_but_is_in_its_terminal()
 {
    let r = Rig::start().await;
    let d = DriverId::from_u128(11);
    r.store
        .log
        .append(
            Actor::Daemon,
            ProjectEvent::DriverStarted(Driver {
                id: d,
                agent: r.agent,
                harness: HarnessId::from_u128(9),
                model: ModelName("claude-sonnet-5-5".into()),
                effort: Effort::Medium,
                machine: MachineId::from_u128(1),
                purpose: Purpose::Work,
                view: View::Terminal,
                why: StartReason::Wake,
                chosen: Default::default(),
                task: None,
            }),
        )
        .unwrap();
    r.text(d, 10, "Waiting for your answer.");
    // A dialog the program drew and no row of its session holds.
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
    let key = ThreadKey::driver(r.agent, d);
    let page = r.read(&key, Cursor::default(), 100).await;
    assert!(
        page.info.terminal,
        "the thread says its raw terminal is recorded"
    );
    assert!(
        !format!("{:?}", page.slice.rows).contains("trust the files"),
        "the thread holds what the transcript holds"
    );
    // It stays reachable through the raw terminal.
    let terminal = r
        .client
        .request(ReadTerminal {
            project: r.project,
            driver: d,
            after: None,
            limit: 100,
        })
        .await
        .unwrap();
    assert!(terminal.chunks.iter().any(|c| matches!(&c.chunk.what,
        ChunkKind::Output { bytes } if String::from_utf8_lossy(&bytes.0).contains("trust the files"))));
    r.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_follower_and_a_later_reader_see_one_order_at_one_millisecond() {
    // The clock never moves: an entry and an event stored in turn have the same time, so only
    // what each came after can say which was first.
    let r = Rig::start().await;
    let d = DriverId::from_u128(11);
    let key = ThreadKey::driver(r.agent, d);
    // The entry, then the action, then another entry, then the ruling: an action is proposed
    // between two things the driver said, and ruled on after the second. The follower is
    // there from the first.
    r.text(d, 0, "first");
    let mut follow = r
        .client
        .follow_thread(r.project, key.clone(), Cursor::default())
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
        origins(&live),
        origins(&read),
        "live {live:#?}\nread {read:#?}"
    );
    let kinds: Vec<&str> = read
        .iter()
        .map(|row| match row.origin {
            Origin::Transcript { .. } => "entry",
            Origin::Event { .. } => "event",
        })
        .collect();
    assert_eq!(kinds, ["entry", "event", "entry", "event"]);
    r.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_subagent_known_only_by_its_start_and_its_gap_is_still_a_thread_that_reads() {
    let r = Rig::start().await;
    let d = DriverId::from_u128(11);
    r.text(d, 10, "starting");
    for event in [
        SubEvent::Started {
            kind: Some("Explore".into()),
            description: Some("look".into()),
            model: None,
            agent: Some("a1".into()),
        },
        SubEvent::Partial {
            why: Partial::Gap {
                detail: "its file never appeared".into(),
            },
        },
        SubEvent::Ended {
            how: SubEnd::Completed { summary: None },
        },
    ] {
        r.say(
            d,
            20,
            Item::Subagent {
                call: "toolu_a".into(),
                event,
            },
        );
    }
    let threads = r.list(Some(r.agent), None).await;
    let child = threads
        .iter()
        .find(|t| t.key.is_child())
        .unwrap_or_else(|| panic!("no thread for the subagent: {threads:#?}"));
    assert_eq!(child.key, ThreadKey::driver(r.agent, d).child("toolu_a"));
    assert_eq!((child.entries, child.kind.as_deref()), (0, Some("Explore")));
    assert!(child.capture.is_partial(), "{child:#?}");
    assert_eq!(child.state, ThreadState::Ended);
    // It reads: nothing of its own is in it, and it is not a thread that is not there.
    let page = r.read(&child.key, Cursor::default(), 10).await;
    assert!(page.slice.rows.is_empty());
    assert_eq!(page.info.key, child.key);
    r.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn steering_the_chief_is_a_message_in_the_projects_chat_and_a_bad_target_is_refused() {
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
    // The agent here is the chief, which is spoken to in the chat: the message is the builder's
    // to the chief and is a line of the chat, as any message sent there is.
    rig.client
        .steer(rig.project, rig.agent, body.into(), vec![])
        .await
        .unwrap();
    rig.store.log.with_state(|s| {
        let message = s.messages().find(|m| m.message.body == body).unwrap();
        assert_eq!(message.message.route, Route::BuilderToCeo);
        assert_eq!(s.chat().len(), before + 1);
        let rows = x100_client::thread_view::with_posts(Vec::new(), s, rig.agent, true);
        assert!(rows.iter().any(|row| matches!(
            &row.item,
            x100_client::thread_view::Item::Posted(post) if post.author == "You" && post.text == body
        )));
    });
    rig.finish().await;
}
