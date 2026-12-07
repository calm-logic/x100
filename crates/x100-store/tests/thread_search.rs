use std::sync::Arc;
use x100_core::comment::{Comment, Target};
use x100_core::driver::RunPurpose;
use x100_core::event::ProjectEvent;
use x100_core::id::{AgentId, CommentId, DriverId, RunId, TaskId};
use x100_core::party::{Actor, Party};
use x100_core::testing::{Fernleaf, fernleaf};
use x100_core::thread::{ItemBody, NewThreadItem, Partial, SubEnd, ThreadKey};
use x100_core::thread_search::{BlockKind, Query, ThreadKind};
use x100_core::time::{FakeClock, Timestamp};
use x100_store::{ProjectStore, thread_search::Reader};

fn run_reader(agent: AgentId, driver: DriverId, task: Option<TaskId>) -> Reader {
    Reader::Run {
        run: RunId::from_driver(driver),
        agent,
        driver,
        task,
        purpose: RunPurpose::Work,
        parent_run: None,
    }
}

fn project(before_schema_delegation: bool) -> (tempfile::TempDir, ProjectStore, Fernleaf) {
    let dir = tempfile::tempdir().unwrap();
    let f = fernleaf();
    let clock = FakeClock::new(f.log[0].at);
    let store = ProjectStore::open(dir.path(), Arc::new(clock.clone())).unwrap();
    for e in &f.log {
        if before_schema_delegation
            && matches!(&e.event, ProjectEvent::TaskOpened { task, .. } if task.id == f.schema)
        {
            break;
        }
        clock.set(e.at).unwrap();
        store.log.append(e.by, e.event.clone()).unwrap();
    }
    (dir, store, f)
}

#[allow(clippy::too_many_arguments)]
fn push_item(
    store: &ProjectStore,
    agent: AgentId,
    driver: DriverId,
    task: Option<TaskId>,
    parent: Option<String>,
    at: Timestamp,
    id: &str,
    body: ItemBody,
) {
    let parent_key = ThreadKey::driver(agent, driver);
    let key = match &parent {
        Some(c) => parent_key.child(c),
        None => parent_key,
    };
    let run = match &parent {
        Some(c) => RunId::subagent(RunId::from_driver(driver), c),
        None => RunId::from_driver(driver),
    };
    let mut item = NewThreadItem::for_run(&key, run, id, at, body);
    item.task_id = task;
    store.threads.upsert(item).unwrap();
}

#[test]
fn a_run_lists_three_verified_children_by_latest_activity_and_reads_the_returned_thread() {
    let (_dir, store, f) = project(true);
    let caller = run_reader(f.backend, f.backend_driver, Some(f.api));
    let mut seq = 0u64;
    let mut write = |at: u64, parent: Option<String>, body: ItemBody| {
        seq += 1;
        push_item(
            &store,
            f.backend,
            f.backend_driver,
            Some(f.api),
            parent,
            Timestamp::from_millis(at),
            &format!("it:{seq}"),
            body,
        );
    };
    for i in 1..=3 {
        let call = format!("child-{i}");
        write(
            i,
            None,
            ItemBody::SubagentStart {
                call: call.clone(),
                child_run: Some(RunId::subagent(RunId::from_driver(f.backend_driver), &call)),
                kind: None,
                description: Some(format!("prior task {i}")),
                model: Some("model-a".into()),
                agent: None,
            },
        );
        write(
            i,
            Some(call.clone()),
            ItemBody::Text {
                text: format!("child {i} evidence"),
            },
        );
        write(
            i,
            None,
            ItemBody::SubagentEnd {
                call,
                how: SubEnd::Completed {
                    summary: Some(format!("outcome {i}")),
                },
            },
        );
    }
    write(
        4,
        None,
        ItemBody::CaptureGap {
            call: Some("child-3".into()),
            why: Partial::SummaryOnly,
        },
    );
    write(
        5,
        Some("child-1".into()),
        ItemBody::Text {
            text: "late evidence from first child".into(),
        },
    );
    write(
        6,
        Some("unverified".into()),
        ItemBody::Text {
            text: "no link".into(),
        },
    );
    let parent = ThreadKey::driver(f.backend, f.backend_driver);
    let list = store
        .search_threads(
            caller,
            &Query {
                thread: Some(parent.to_string()),
                kind: Some(BlockKind::Subagent),
                ..Default::default()
            },
            str::to_owned,
        )
        .unwrap()
        .passages;
    assert_eq!(
        list.iter().map(|p| p.quote.as_str()).collect::<Vec<_>>(),
        ["prior task 1", "prior task 3", "prior task 2"]
    );
    assert_eq!(list[0].outcome.as_deref(), Some("outcome 1"));
    assert_eq!(list[0].model.as_deref(), Some("model-a"));
    assert!(list[1].capture.as_ref().unwrap().is_partial());
    let read = |thread| {
        store
            .search_threads(
                caller,
                &Query {
                    thread: Some(thread),
                    ..Default::default()
                },
                str::to_owned,
            )
            .unwrap()
            .passages
    };
    let child = read(list[0].child.clone().unwrap());
    assert_eq!(child.len(), 2);
    assert_eq!(child[1].quote, "late evidence from first child");
    assert!(read(parent.child("unverified").to_string()).is_empty());
}

#[test]
fn mixed_hits_windows_and_counts_use_the_authenticated_scope() {
    let (_dir, store, f) = project(false);
    let caller = run_reader(f.backend, f.backend_driver, Some(f.api));
    let reviewer = Reader::Run {
        run: RunId::from_driver(f.takeover_driver),
        agent: f.tech,
        driver: f.takeover_driver,
        task: Some(f.api),
        purpose: RunPurpose::Review,
        parent_run: None,
    };
    let redact = |s: &str| s.replace("secretvalue", "[redacted]");
    store.index_threads(redact).unwrap();
    store
        .log
        .append(
            Actor::Builder,
            ProjectEvent::ObjectiveSet {
                objective: x100_core::objective::Objective {
                    command: "hiddenevaluator".into(),
                    dir: ".".into(),
                    direction: x100_core::objective::Direction::Lower,
                    eval_limit: std::time::Duration::from_secs(5),
                    round_budget: x100_core::money::Money::from_dollars(2),
                    round_time: None,
                    network: false,
                },
                hidden: "hidden".into(),
            },
        )
        .unwrap();
    push_item(
        &store,
        f.backend,
        f.backend_driver,
        Some(f.api),
        None,
        f.log.last().unwrap().at,
        "thinking:1",
        ItemBody::Thinking {
            text: "marigold privatepass secretvalue hiddenevaluator".into(),
        },
    );
    store
        .log
        .append(
            Actor::Builder,
            ProjectEvent::Commented(Comment {
                id: CommentId::from_u128(90000),
                on: Target::Task(f.api),
                by: Party::Builder,
                body: "marigold task evidence secretvalue hiddenevaluator".into(),
                in_reply_to: None,
                at: None,
                mentions: vec![],
                evidence: vec![],
                attachments: vec![],
            }),
        )
        .unwrap();
    let search = |who, q| {
        store
            .search_threads(who, &q, |s| s.replace("secretvalue", "[redacted]"))
            .unwrap()
            .passages
    };
    let q = Query {
        query: Some("marigold".into()),
        ..Default::default()
    };
    let index = rusqlite::Connection::open(store.dir.join(x100_store::DATABASE)).unwrap();
    for (word, count) in [("hiddenevaluator", 0), ("secretvalue", 0), ("marigold", 2)] {
        assert_eq!(
            index
                .query_row(
                    "SELECT count(*) FROM thread_items_fts WHERE thread_items_fts MATCH ?1",
                    [word],
                    |r| r.get::<_, usize>(0)
                )
                .unwrap(),
            count,
            "fts count for {word}"
        );
    }
    assert!(
        search(
            reviewer,
            Query {
                query: Some("hiddenevaluator".into()),
                ..Default::default()
            }
        )
        .is_empty()
    );
    let hits = search(caller, q.clone());
    assert_eq!(hits.len(), 2);
    let landed = search(
        Reader::Builder,
        Query {
            thread_kind: Some(ThreadKind::Task),
            task_state: Some(x100_core::task_search::TaskStatus::Done),
            landed: Some(true),
            ..Default::default()
        },
    );
    assert!(!landed.is_empty());
    assert!(landed.iter().all(|row| row.task_state
        == Some(x100_core::task_search::TaskStatus::Done)
        && row.landed == Some(true)));
    let private = hits.iter().find(|p| p.kind == BlockKind::Thinking).unwrap();
    let around = Query {
        around: Some(private.reference.clone()),
        ..Default::default()
    };
    assert!(
        search(caller, around.clone())
            .iter()
            .any(|p| p.reference == private.reference)
    );
    assert!(search(reviewer, around).is_empty());
    assert_eq!(search(reviewer, q.clone()).len(), 1);
    assert_eq!(
        search(
            caller,
            Query {
                thread_kind: Some(ThreadKind::Task),
                ..q.clone()
            }
        )
        .len(),
        1
    );
    assert!(
        search(
            caller,
            Query {
                query: Some("secretvalue".into()),
                ..Default::default()
            }
        )
        .is_empty()
    );
    assert!(
        search(
            reviewer,
            Query {
                query: Some("privatepass".into()),
                ..Default::default()
            }
        )
        .is_empty()
    );
    assert!(
        search(
            caller,
            Query {
                agent: Some(f.tech),
                ..q.clone()
            }
        )
        .is_empty()
    );
    assert!(
        search(
            caller,
            Query {
                until: Some(Timestamp::from_millis(0)),
                ..q
            }
        )
        .is_empty()
    );
}

#[test]
fn three_delegations_link_to_readable_task_evidence_without_granting_private_driver_access() {
    use x100_core::task::{Assignment, Opening};
    let (_dir, store, f) = project(true);
    let parent = f.api;
    let caller = run_reader(f.backend, f.backend_driver, Some(parent));
    let template = store
        .log
        .with_state(|s| s.task(parent).unwrap().task.clone());
    let children = (1..=3)
        .map(|i| TaskId::from_u128(100000 + i))
        .collect::<Vec<_>>();
    for (i, id) in children.iter().enumerate() {
        let mut task = template.clone();
        task.id = *id;
        task.parent = Some(parent);
        task.raised_by = Party::Agent(f.backend);
        task.title = format!("child task {i}");
        task.ask = format!("public evidence {i}");
        store
            .log
            .append(
                Actor::Agent(f.backend),
                ProjectEvent::TaskOpened {
                    task,
                    opening: Opening::Delegated(Assignment::new(
                        Party::Agent(f.backend),
                        f.frontend,
                        x100_core::effort::Effort::Low,
                    )),
                },
            )
            .unwrap();
    }
    let private_run = DriverId::from_u128(700000);
    push_item(
        &store,
        f.frontend,
        private_run,
        Some(children[2]),
        None,
        f.log.last().unwrap().at,
        "priv:1",
        ItemBody::Text {
            text: "private child session".into(),
        },
    );
    for (thread_kind, thread) in [
        (ThreadKind::Task, parent.to_string()),
        (
            ThreadKind::Run,
            ThreadKey::driver(f.backend, f.backend_driver).to_string(),
        ),
    ] {
        let hits = store
            .search_threads(
                caller,
                &Query {
                    kind: Some(BlockKind::Subagent),
                    thread_kind: Some(thread_kind),
                    thread: Some(thread),
                    ..Default::default()
                },
                str::to_owned,
            )
            .unwrap()
            .passages;
        assert_eq!(
            hits.iter()
                .map(|hit| hit.reference.task.unwrap())
                .collect::<Vec<_>>(),
            children.iter().copied().rev().collect::<Vec<_>>()
        );
        let read = store
            .search_threads(
                caller,
                &Query {
                    thread: hits[0].child.clone(),
                    ..Default::default()
                },
                str::to_owned,
            )
            .unwrap()
            .passages;
        assert!(read.iter().any(|p| p.quote.contains("public evidence 2")));
        assert!(
            read.iter()
                .all(|p| !p.quote.contains("private child session"))
        );
    }
    let private = store
        .search_threads(
            caller,
            &Query {
                thread: Some(ThreadKey::driver(f.frontend, private_run).to_string()),
                ..Default::default()
            },
            str::to_owned,
        )
        .unwrap()
        .passages;
    assert!(private.is_empty());
}

#[test]
fn a_run_finds_landed_done_work_of_other_agents_but_never_their_transcripts() {
    let (_dir, store, f) = project(false);
    let caller = run_reader(f.backend, f.backend_driver, Some(f.api));
    let state = store.log.state();
    let others: Vec<_> = state
        .tasks()
        .filter(|t| {
            t.task.id != f.api
                && t.merged.is_some()
                && x100_core::task_search::TaskStatus::of(&state, t)
                    == x100_core::task_search::TaskStatus::Done
                && t.task.raised_by != Party::Agent(f.backend)
                && t.state.assignment().is_none_or(|a| {
                    a.assignee != f.backend && !a.delegated_by(Party::Agent(f.backend))
                })
        })
        .map(|t| t.task.id)
        .collect();
    assert!(!others.is_empty(), "Fernleaf lands work of other agents");
    let done = Query {
        task_state: Some(x100_core::task_search::TaskStatus::Done),
        landed: Some(true),
        ..Default::default()
    };
    let hits = store
        .search_threads(caller, &done, str::to_owned)
        .unwrap()
        .passages;
    assert!(
        hits.iter()
            .any(|p| p.reference.task.is_some_and(
                |t| others.contains(&t) && p.reference.thread_kind == ThreadKind::Task
            )),
        "landed work of another agent is found: {hits:#?}"
    );
    assert!(
        hits.iter().all(
            |p| p.task_state == Some(x100_core::task_search::TaskStatus::Done)
                && p.landed == Some(true)
        ),
        "only landed, done work matches"
    );
    push_item(
        &store,
        f.frontend,
        f.takeover_driver,
        others.first().copied(),
        None,
        f.log.last().unwrap().at,
        "priv:peachtree",
        ItemBody::Thinking {
            text: "peachtree private reasoning".into(),
        },
    );
    let transcripts = store
        .search_threads(
            caller,
            &Query {
                query: Some("peachtree".into()),
                ..Default::default()
            },
            str::to_owned,
        )
        .unwrap()
        .passages;
    assert!(transcripts.is_empty(), "{transcripts:#?}");
}

#[test]
fn a_run_on_a_new_driver_reads_its_own_earlier_driver_on_the_same_task_only() {
    let (_dir, store, f) = project(false);
    let earlier = DriverId::from_u128(0xe4_11e4);
    push_item(
        &store,
        f.backend,
        earlier,
        Some(f.api),
        None,
        f.log.last().unwrap().at,
        "q1",
        ItemBody::Text {
            text: "quincefruit left off at the router".into(),
        },
    );
    push_item(
        &store,
        f.backend,
        earlier,
        Some(f.schema),
        None,
        f.log.last().unwrap().at,
        "q2",
        ItemBody::Text {
            text: "quincefruit on another task".into(),
        },
    );
    let resumed = run_reader(f.backend, f.backend_driver, Some(f.api));
    let reviewer = Reader::Run {
        run: RunId::from_driver(f.takeover_driver),
        agent: f.tech,
        driver: f.takeover_driver,
        task: Some(f.api),
        purpose: RunPurpose::Review,
        parent_run: None,
    };
    let q = Query {
        query: Some("quincefruit".into()),
        ..Default::default()
    };
    store.index_threads(str::to_owned).unwrap();
    let hits = store
        .search_threads(resumed, &q, str::to_owned)
        .unwrap()
        .passages;
    assert_eq!(
        hits.iter().map(|p| p.quote.as_str()).collect::<Vec<_>>(),
        ["quincefruit left off at the router"],
        "its earlier driver on this task, and not its work on another task"
    );
    assert_eq!(hits[0].reference.run, Some(RunId::from_driver(earlier)));
    assert!(
        store
            .search_threads(reviewer, &q, str::to_owned)
            .unwrap()
            .passages
            .is_empty(),
        "another agent never reads it"
    );
}
