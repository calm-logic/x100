use std::sync::Arc;
use x100_core::comment::{Comment, Target};
use x100_core::event::ProjectEvent;
use x100_core::id::{AgentId, CommentId, RunId, TaskId};
use x100_core::party::{Actor, Party};
use x100_core::run::{Lease, RunPurpose};
use x100_core::testing::{Fernleaf, fernleaf};
use x100_core::thread::{ItemBody, NewThreadItem, Partial, SubEnd, ThreadKey};
use x100_core::thread_search::{BlockKind, Query, ThreadKind};
use x100_core::time::{FakeClock, Timestamp};
use x100_store::{ProjectStore, thread_search::Reader};

fn run_reader(agent: AgentId, lease: Lease, task: Option<TaskId>) -> Reader {
    Reader::Run {
        run: lease.run,
        agent,
        task,
        purpose: RunPurpose::Work,
        parent_run: None,
    }
}

fn work_lease(store: &ProjectStore, agent: AgentId, task: TaskId, fresh: u128) -> Lease {
    store.log.with_state(|s| {
        let open = s
            .open_run(agent, Some(task))
            .map(|r| (r.run.id, r.generations));
        x100_core::run::next_lease(open, RunId::from_u128(fresh))
    })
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
    lease: Lease,
    task: Option<TaskId>,
    parent: Option<String>,
    at: Timestamp,
    id: &str,
    body: ItemBody,
) {
    let parent_key = ThreadKey::run(agent, lease.run);
    let key = match &parent {
        Some(c) => parent_key.child(c),
        None => parent_key,
    };
    let run = match &parent {
        Some(c) => RunId::subagent(lease.run, c),
        None => lease.run,
    };
    let mut item = NewThreadItem::for_run(&key, lease, run, id, at, body);
    item.task_id = task;
    store.threads.upsert(item).unwrap();
}

#[test]
fn a_run_lists_three_verified_children_by_latest_activity_and_reads_the_returned_thread() {
    let (_dir, store, f) = project(true);
    let caller = run_reader(f.backend, f.backend_lease, Some(f.api));
    let mut seq = 0u64;
    let mut write = |at: u64, parent: Option<String>, body: ItemBody| {
        seq += 1;
        push_item(
            &store,
            f.backend,
            f.backend_lease,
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
                child_run: Some(RunId::subagent(f.backend_lease.run, &call)),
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
    let parent = ThreadKey::run(f.backend, f.backend_lease.run);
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
    let caller = run_reader(f.backend, f.backend_lease, Some(f.api));
    let reviewer = Reader::Run {
        run: RunId::from_u128(0x5e_0001),
        agent: f.tech,
        task: Some(f.api),
        purpose: RunPurpose::Review,
        parent_run: None,
    };
    let redact = |s: &str| s.replace("secretvalue", "[redacted]");
    store.set_redactor(redact);
    push_item(
        &store,
        f.backend,
        f.backend_lease,
        Some(f.api),
        None,
        f.log.last().unwrap().at,
        "thinking:1",
        ItemBody::Thinking {
            text: "marigold privatepass secretvalue".into(),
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
                body: "marigold task evidence secretvalue".into(),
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
    for (word, count) in [("secretvalue", 0), ("marigold", 2)] {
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
fn three_delegations_link_to_readable_task_evidence_without_granting_private_connection_access() {
    use x100_core::task::{Assignment, Opening};
    let (_dir, store, f) = project(true);
    let parent = f.api;
    let caller = run_reader(f.backend, f.backend_lease, Some(parent));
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
    let private_run = Lease::first(RunId::from_u128(700000));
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
    let child_runs: Vec<RunId> = (1..=3).map(|i| RunId::from_u128(800000 + i)).collect();
    for (run, task) in child_runs.iter().zip(&children) {
        store
            .log
            .append(
                Actor::Daemon,
                ProjectEvent::RunOpened(x100_core::run::Run {
                    id: *run,
                    agent: f.frontend,
                    purpose: x100_core::run::RunPurpose::Work,
                    task: Some(*task),
                    parent: Some(f.backend_lease.run),
                    continues: None,
                }),
            )
            .unwrap();
    }
    let listed = store
        .search_threads(
            caller,
            &Query {
                kind: Some(BlockKind::Subagent),
                thread_kind: Some(ThreadKind::Run),
                thread: Some(ThreadKey::run(f.backend, f.backend_lease.run).to_string()),
                ..Default::default()
            },
            str::to_owned,
        )
        .unwrap()
        .passages;
    let ours: Vec<(RunId, Option<TaskId>)> = listed
        .iter()
        .map(|hit| (hit.child_run.as_ref().unwrap().run, hit.reference.task))
        .filter(|(run, _)| child_runs.contains(run))
        .collect();
    assert_eq!(
        ours,
        child_runs
            .iter()
            .copied()
            .zip(children.iter().copied().map(Some))
            .rev()
            .collect::<Vec<_>>(),
        "the run thread lists the caller's child runs, newest first"
    );
    let delegator = |run: RunId| {
        store.log.with_state(|s| {
            let parent = s.run(run)?.run.parent?;
            Some(s.run(parent)?.run.agent)
        })
    };
    assert!(
        listed
            .iter()
            .all(|hit| delegator(hit.child_run.as_ref().unwrap().run) == Some(f.backend)),
        "and no other agent's"
    );
    let hits = store
        .search_threads(
            caller,
            &Query {
                kind: Some(BlockKind::Subagent),
                thread_kind: Some(ThreadKind::Task),
                thread: Some(parent.to_string()),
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
    let private = store
        .search_threads(
            caller,
            &Query {
                thread: Some(ThreadKey::run(f.frontend, private_run.run).to_string()),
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
    let caller = run_reader(f.backend, f.backend_lease, Some(f.api));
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
    let frontend_lease = store
        .log
        .with_state(|s| s.agent(f.frontend).map(|a| a.leases[0]))
        .expect("the frontend has a lease");
    push_item(
        &store,
        f.frontend,
        frontend_lease,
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
fn a_run_on_a_new_connection_reads_its_own_earlier_connection_on_the_same_task_only() {
    let (_dir, store, f) = project(false);
    let earlier = Lease::first(RunId::from_u128(0xe4_11e4));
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
    let resumed = run_reader(f.backend, f.backend_lease, Some(f.api));
    let reviewer = Reader::Run {
        run: RunId::from_u128(0x5e_0001),
        agent: f.tech,
        task: Some(f.api),
        purpose: RunPurpose::Review,
        parent_run: None,
    };
    let q = Query {
        query: Some("quincefruit".into()),
        ..Default::default()
    };
    store.set_redactor(str::to_owned);
    let hits = store
        .search_threads(resumed, &q, str::to_owned)
        .unwrap()
        .passages;
    assert_eq!(
        hits.iter().map(|p| p.quote.as_str()).collect::<Vec<_>>(),
        ["quincefruit left off at the router"],
        "its earlier connection on this task, and not its work on another task"
    );
    assert_eq!(hits[0].reference.run, Some(earlier.run));
    assert!(
        store
            .search_threads(reviewer, &q, str::to_owned)
            .unwrap()
            .passages
            .is_empty(),
        "another agent never reads it"
    );
}

#[test]
fn two_stream_non_leakage_keeps_run_chatter_out_of_task_and_lead_threads() {
    let (_dir, store, f) = project(false);
    let at = f.log.last().unwrap().at;
    for (idx, body) in [
        ItemBody::Text {
            text: "private_chatter_19_3 text".into(),
        },
        ItemBody::Thinking {
            text: "private_chatter_19_3 thinking".into(),
        },
        ItemBody::ToolCall {
            call: "call_19_3".into(),
            name: "bash".into(),
            input: serde_json::json!({ "cmd": "echo private_chatter_19_3" }),
        },
        ItemBody::ToolResult {
            call: "call_19_3".into(),
            output: "private_chatter_19_3 output".into(),
            is_error: false,
        },
    ]
    .into_iter()
    .enumerate()
    {
        push_item(
            &store,
            f.backend,
            f.backend_lease,
            Some(f.api),
            None,
            at,
            &format!("chatter:{idx}"),
            body,
        );
    }
    store
        .log
        .append(
            Actor::Agent(f.backend),
            ProjectEvent::Commented(Comment {
                id: CommentId::from_u128(91903),
                on: Target::Task(f.api),
                by: Party::Agent(f.backend),
                body: "deliberate_task_post_19_3".into(),
                in_reply_to: None,
                at: None,
                mentions: vec![],
                evidence: vec![],
                attachments: vec![],
            }),
        )
        .unwrap();
    store
        .log
        .append(
            Actor::Agent(f.lead),
            ProjectEvent::MessageSent(x100_core::message::Message {
                id: x100_core::id::MessageId::from_u128(91904),
                route: x100_core::message::Route::LeadToBuilder,
                body: "deliberate_lead_post_19_3".into(),
                attachments: vec![],
                in_reply_to: None,
                question: None,
                written: None,
            }),
        )
        .unwrap();

    let task_rows = store
        .search_threads(
            Reader::Builder,
            &Query {
                thread_kind: Some(ThreadKind::Task),
                thread: Some(f.api.to_string()),
                limit: Some(100),
                ..Default::default()
            },
            str::to_owned,
        )
        .unwrap();
    assert!(
        task_rows
            .passages
            .iter()
            .any(|p| p.quote.contains("deliberate_task_post_19_3")),
        "deliberate task post appears in task thread: {:#?}",
        task_rows.passages
    );
    assert!(
        task_rows
            .passages
            .iter()
            .all(|p| !p.quote.contains("private_chatter_19_3")),
        "run-private chatter never leaks into task thread: {:#?}",
        task_rows.passages
    );
    let task_leak_fts = store
        .search_threads(
            Reader::Builder,
            &Query {
                query: Some("private_chatter_19_3".into()),
                thread_kind: Some(ThreadKind::Task),
                ..Default::default()
            },
            str::to_owned,
        )
        .unwrap();
    assert!(task_leak_fts.passages.is_empty());

    let lead_rows = store
        .search_threads(
            Reader::Builder,
            &Query {
                thread_kind: Some(ThreadKind::Lead),
                thread: Some("lead".into()),
                limit: Some(100),
                ..Default::default()
            },
            str::to_owned,
        )
        .unwrap();
    assert!(
        lead_rows
            .passages
            .iter()
            .any(|p| p.quote.contains("deliberate_lead_post_19_3")),
        "deliberate lead post appears in lead thread"
    );
    assert!(
        lead_rows
            .passages
            .iter()
            .all(|p| !p.quote.contains("private_chatter_19_3")),
        "run-private chatter never leaks into lead thread"
    );
    let lead_leak_fts = store
        .search_threads(
            Reader::Builder,
            &Query {
                query: Some("private_chatter_19_3".into()),
                thread_kind: Some(ThreadKind::Lead),
                ..Default::default()
            },
            str::to_owned,
        )
        .unwrap();
    assert!(lead_leak_fts.passages.is_empty());
}

#[test]
fn two_store_reviewer_isolation_hides_author_rows_snippets_and_bound_runs() {
    let (_dir_a, store_a, f) = project(false);
    let (_dir_b, store_b, _fb) = project(false);
    let at = f.log.last().unwrap().at;

    let parent_lease = work_lease(&store_a, f.backend, f.api, 0xaa_1101);
    let parent_run = parent_lease.run;
    let reviewer_lease = Lease::first(RunId::from_u128(0xaa_1102));
    let reviewer_run = reviewer_lease.run;
    let child_lease = Lease::first(RunId::from_u128(0xaa_1103));
    let child_run = child_lease.run;

    let check = TaskId::from_u128(0xaa_1106);
    let reviewer = AgentId::from_u128(0xaa_1107);
    let (reviewer_agent, review) = store_a
        .log
        .with_state(|s| s.review_opening(f.api, reviewer, reviewer_run))
        .expect("Tech delegated the API");
    let reported_again = x100_core::task::Report {
        outcome: x100_core::task::Outcome::Completed,
        summary: "Rate limits added.".into(),
        shown: x100_core::evidence::Shown::Nothing,
        change: None,
        coverage: vec![],
    };
    for store in [&store_a, &store_b] {
        store
            .log
            .append(
                Actor::Agent(f.backend),
                ProjectEvent::Task {
                    task: f.api,
                    event: x100_core::task::TaskEvent::Reported(reported_again.clone()),
                },
            )
            .unwrap();
        store
            .log
            .append(
                Actor::Daemon,
                ProjectEvent::AgentAdded(reviewer_agent.clone()),
            )
            .unwrap();
        let mut asked = x100_core::task::Assignment::new(
            Party::Agent(reviewer),
            f.product,
            x100_core::effort::Effort::Low,
        );
        asked.parent_run = Some(reviewer_run);
        store
            .log
            .append(
                Actor::Agent(reviewer),
                ProjectEvent::TaskOpened {
                    task: x100_core::task::Task {
                        id: check,
                        title: "Check the API's limits".into(),
                        ask: "Try the rate limits.".into(),
                        part: None,
                        raised_by: Party::Agent(reviewer),
                        attachments: vec![],
                        parent: Some(f.api),
                        specs: vec![],
                        codebases: vec![],
                    },
                    opening: x100_core::task::Opening::Delegated(asked),
                },
            )
            .unwrap();
        for (lease, run, purpose, parent, agent, effort, task) in [
            (
                parent_lease,
                parent_run,
                RunPurpose::Work,
                None,
                f.backend,
                x100_core::effort::Effort::Medium,
                f.api,
            ),
            (
                reviewer_lease,
                reviewer_run,
                RunPurpose::Review,
                review.parent,
                reviewer,
                x100_core::effort::Effort::Medium,
                f.api,
            ),
            (
                child_lease,
                child_run,
                RunPurpose::Work,
                Some(reviewer_run),
                f.product,
                x100_core::effort::Effort::Low,
                check,
            ),
        ] {
            let live: Vec<Lease> = store.log.with_state(|s| {
                s.leases()
                    .filter(|d| d.run.agent == agent && d.state.is_live())
                    .map(|d| d.lease)
                    .collect()
            });
            for prev in live {
                store
                    .log
                    .append(
                        Actor::Daemon,
                        ProjectEvent::Lease {
                            lease: prev,
                            event: x100_core::run::LeaseEvent::Stopped(
                                x100_core::run::StopReason::StoppedByBuilder,
                            ),
                        },
                    )
                    .unwrap();
            }
            if lease.generation == 1 {
                store
                    .log
                    .append(
                        Actor::Daemon,
                        ProjectEvent::RunOpened(x100_core::run::Run {
                            continues: None,
                            id: run,
                            agent,
                            purpose,
                            task: Some(task),
                            parent,
                        }),
                    )
                    .unwrap();
            }
            store
                .log
                .append(
                    Actor::Daemon,
                    ProjectEvent::Run {
                        run,
                        event: x100_core::run::RunEvent::LeaseGranted {
                            generation: lease.generation,
                            grant: x100_core::run::LeaseGrant {
                                harness: x100_core::id::HarnessId::from_u128(1),
                                model: x100_core::harness::ModelName("fake".into()),
                                effort,
                                machine: x100_core::id::MachineId::from_u128(1),
                                view: x100_core::run::View::Headless,
                                why: x100_core::run::LeaseStart::Wake,
                                chosen: Default::default(),
                            },
                        },
                    },
                )
                .unwrap();
        }
    }

    let author_run = f.backend_lease.run;
    push_item(
        &store_b,
        f.backend,
        f.backend_lease,
        Some(f.api),
        None,
        at,
        "author:secret",
        ItemBody::Text {
            text: "crimson_secret_needle_777 private implementation attempt".into(),
        },
    );
    push_item(
        &store_b,
        f.backend,
        parent_lease,
        Some(f.api),
        None,
        at,
        "parent:secret",
        ItemBody::Text {
            text: "crimson_secret_needle_777 parent saw author".into(),
        },
    );

    let author_reader = Reader::Run {
        run: parent_run,
        agent: f.backend,
        task: Some(f.api),
        purpose: RunPurpose::Work,
        parent_run: None,
    };
    let reviewer_reader = Reader::Run {
        run: reviewer_run,
        agent: reviewer,
        task: Some(f.api),
        purpose: RunPurpose::Review,
        parent_run: review.parent,
    };
    let reviewer_child = Reader::Run {
        run: child_run,
        agent: f.product,
        task: Some(f.api),
        purpose: RunPurpose::Work,
        parent_run: Some(reviewer_run),
    };

    let fts_query = Query {
        query: Some("crimson_secret_needle_777".into()),
        ..Default::default()
    };
    let direct_author_query = Query {
        run: Some(author_run),
        limit: Some(50),
        ..Default::default()
    };
    let parent_query = Query {
        thread: Some("parent".into()),
        limit: Some(50),
        ..Default::default()
    };
    let task_query = Query {
        thread: Some(f.api.to_string()),
        limit: Some(50),
        ..Default::default()
    };

    for store in [&store_a, &store_b] {
        store
            .threads
            .upsert(NewThreadItem::for_task(
                f.api,
                "post:reviewer-visible",
                Some(f.backend),
                f.backend.to_string(),
                at,
                ItemBody::Text {
                    text: "task_discussion_needle_777 shared with the reviewer".into(),
                },
            ))
            .unwrap();
    }

    assert_eq!(
        store_b
            .search_threads(author_reader, &fts_query, str::to_owned)
            .unwrap()
            .passages
            .len(),
        2,
        "parent run itself can see the author's needle"
    );
    let author_direct = store_b
        .search_threads(author_reader, &direct_author_query, str::to_owned)
        .unwrap();
    assert!(
        author_direct
            .passages
            .iter()
            .any(|p| p.quote.contains("crimson_secret_needle_777")),
        "the author's run id is real and readable by its own lineage: {:#?}",
        author_direct.passages
    );
    let author_task = store_b
        .search_threads(author_reader, &task_query, str::to_owned)
        .unwrap();
    assert!(
        author_task.runs.iter().any(|r| r.run == author_run),
        "the author's run is a bound run for its own lineage: {:#?}",
        author_task.runs
    );
    let work_twin = Reader::Run {
        run: RunId::from_u128(0xaa_1104),
        agent: f.tech,
        task: Some(f.api),
        purpose: RunPurpose::Work,
        parent_run: Some(parent_run),
    };
    let twin_parent = store_b
        .search_threads(work_twin, &parent_query, str::to_owned)
        .unwrap();
    assert!(
        twin_parent
            .passages
            .iter()
            .any(|p| p.quote.contains("crimson_secret_needle_777")),
        "a Work run in the reviewer's place reads the parent that saw the author: {:#?}",
        twin_parent.passages
    );

    push_item(
        &store_b,
        f.product,
        child_lease,
        Some(f.api),
        None,
        at,
        "child:own",
        ItemBody::Text {
            text: "reviewer_child_needle_555 written under the review".into(),
        },
    );
    let grandchild = Reader::Run {
        run: RunId::from_u128(0xaa_1105),
        agent: f.frontend,
        task: Some(f.api),
        purpose: RunPurpose::Work,
        parent_run: Some(child_run),
    };
    let up = store_b
        .search_threads(grandchild, &parent_query, str::to_owned)
        .unwrap();
    assert!(
        up.passages
            .iter()
            .any(|p| p.quote.contains("reviewer_child_needle_555")),
        "a grandchild under a review reads its own Work parent: {:#?}",
        up.passages
    );
    let reviewer_up = store_b
        .search_threads(reviewer_reader, &parent_query, str::to_owned)
        .unwrap();
    assert!(
        reviewer_up.passages.is_empty(),
        "a review run never reads its parent"
    );

    for (reader, checks_parent) in [
        (reviewer_reader, true),
        (reviewer_child, true),
        (grandchild, false),
    ] {
        let queries = if checks_parent {
            vec![&fts_query, &direct_author_query, &parent_query]
        } else {
            vec![&fts_query, &direct_author_query]
        };
        for q in queries {
            let a = store_a.search_threads(reader, q, str::to_owned).unwrap();
            let b = store_b.search_threads(reader, q, str::to_owned).unwrap();
            assert_eq!(a.passages, b.passages, "identical passages across stores");
            assert!(
                b.passages.is_empty(),
                "reviewer lineage sees zero author rows or snippets: {:#?}",
                b.passages
            );
        }
        let task_b = store_b
            .search_threads(reader, &task_query, str::to_owned)
            .unwrap();
        assert!(
            task_b
                .passages
                .iter()
                .any(|p| p.quote.contains("task_discussion_needle_777")),
            "the reviewer lineage reads the task discussion: {:#?}",
            task_b.passages
        );
        assert!(
            task_b
                .passages
                .iter()
                .all(|p| !p.quote.contains("crimson_secret_needle_777")),
            "{:#?}",
            task_b.passages
        );
        assert!(
            task_b
                .runs
                .iter()
                .all(|r| r.run != author_run && r.run != parent_run),
            "author runs omitted from task bound runs for reviewer lineage: {:#?}",
            task_b.runs
        );
    }
}

#[test]
fn immediate_parent_grant_is_non_transitive_across_grandparent_parent_child() {
    let (_dir, store, f) = project(false);
    let at = f.log.last().unwrap().at;

    let gp_lease = work_lease(&store, f.lead, f.brief, 0xbb_2201);
    let gp_run = gp_lease.run;
    let parent_lease = work_lease(&store, f.tech, f.site, 0xbb_2202);
    let parent_run = parent_lease.run;
    let child_lease = work_lease(&store, f.frontend, f.landing, 0xbb_2203);
    let child_run = child_lease.run;

    for (lease, run, parent, agent, task, effort) in [
        (
            gp_lease,
            gp_run,
            None,
            f.lead,
            Some(f.brief),
            x100_core::effort::Effort::High,
        ),
        (
            parent_lease,
            parent_run,
            Some(gp_run),
            f.tech,
            Some(f.site),
            x100_core::effort::Effort::Medium,
        ),
        (
            child_lease,
            child_run,
            Some(parent_run),
            f.frontend,
            Some(f.landing),
            x100_core::effort::Effort::Medium,
        ),
    ] {
        let live: Vec<Lease> = store.log.with_state(|s| {
            s.leases()
                .filter(|d| d.run.agent == agent && d.state.is_live())
                .map(|d| d.lease)
                .collect()
        });
        for prev in live {
            store
                .log
                .append(
                    Actor::Daemon,
                    ProjectEvent::Lease {
                        lease: prev,
                        event: x100_core::run::LeaseEvent::Stopped(
                            x100_core::run::StopReason::StoppedByBuilder,
                        ),
                    },
                )
                .unwrap();
        }
        if lease.generation == 1 {
            store
                .log
                .append(
                    Actor::Daemon,
                    ProjectEvent::RunOpened(x100_core::run::Run {
                        continues: None,
                        id: run,
                        agent,
                        purpose: RunPurpose::Work,
                        task,
                        parent,
                    }),
                )
                .unwrap();
        }
        store
            .log
            .append(
                Actor::Daemon,
                ProjectEvent::Run {
                    run,
                    event: x100_core::run::RunEvent::LeaseGranted {
                        generation: lease.generation,
                        grant: x100_core::run::LeaseGrant {
                            harness: x100_core::id::HarnessId::from_u128(1),
                            model: x100_core::harness::ModelName("fake".into()),
                            effort,
                            machine: x100_core::id::MachineId::from_u128(1),
                            view: x100_core::run::View::Headless,
                            why: x100_core::run::LeaseStart::Wake,
                            chosen: Default::default(),
                        },
                    },
                },
            )
            .unwrap();
    }

    push_item(
        &store,
        f.lead,
        gp_lease,
        Some(f.brief),
        None,
        at,
        "gp:1",
        ItemBody::Text {
            text: "grandparent_only_needle_888".into(),
        },
    );
    push_item(
        &store,
        f.tech,
        parent_lease,
        Some(f.site),
        None,
        at,
        "p:1",
        ItemBody::Text {
            text: "immediate_parent_needle_888".into(),
        },
    );
    push_item(
        &store,
        f.frontend,
        child_lease,
        Some(f.landing),
        None,
        at,
        "c:1",
        ItemBody::Text {
            text: "child_own_needle_888".into(),
        },
    );

    let child = Reader::Run {
        run: child_run,
        agent: f.frontend,
        task: Some(f.landing),
        purpose: RunPurpose::Work,
        parent_run: Some(parent_run),
    };

    let via_alias = store
        .search_threads(
            child,
            &Query {
                thread: Some("parent".into()),
                limit: Some(20),
                ..Default::default()
            },
            str::to_owned,
        )
        .unwrap();
    assert!(
        via_alias
            .passages
            .iter()
            .any(|p| p.quote.contains("immediate_parent_needle_888")),
        "child reads immediate parent via alias: {:#?}",
        via_alias.passages
    );

    let via_run = store
        .search_threads(
            child,
            &Query {
                run: Some(parent_run),
                limit: Some(20),
                ..Default::default()
            },
            str::to_owned,
        )
        .unwrap();
    assert!(
        via_run
            .passages
            .iter()
            .any(|p| p.quote.contains("immediate_parent_needle_888")),
        "child reads immediate parent via RunId"
    );

    let gp_by_run = store
        .search_threads(
            child,
            &Query {
                run: Some(gp_run),
                limit: Some(20),
                ..Default::default()
            },
            str::to_owned,
        )
        .unwrap();
    assert!(
        gp_by_run.passages.is_empty(),
        "grandparent refused by RunId"
    );
    let gp_by_thread = store
        .search_threads(
            child,
            &Query {
                thread: Some(ThreadKey::run(f.lead, gp_lease.run).to_string()),
                limit: Some(20),
                ..Default::default()
            },
            str::to_owned,
        )
        .unwrap();
    assert!(
        gp_by_thread.passages.is_empty(),
        "grandparent refused by thread key"
    );
    let gp_fts = Query {
        query: Some("grandparent_only_needle_888".into()),
        ..Default::default()
    };
    assert!(
        store
            .search_threads(child, &gp_fts, str::to_owned)
            .unwrap()
            .passages
            .is_empty(),
        "grandparent refused in FTS"
    );
}

#[test]
fn byte_budget_continuation_utf8_bound_runs_and_unattributed_children_work() {
    let (_dir, store, f) = project(false);
    let at = f.log.last().unwrap().at;
    let lease = f.backend_lease;
    let run = store.log.with_state(|s| s.lease(lease).unwrap().lease.run);

    let long_utf8 = "héllo 🌍 ".repeat(40);
    push_item(
        &store,
        f.backend,
        lease,
        Some(f.api),
        None,
        at,
        "utf8:1",
        ItemBody::Text {
            text: long_utf8.clone(),
        },
    );
    push_item(
        &store,
        f.backend,
        lease,
        Some(f.api),
        None,
        at,
        "utf8:2",
        ItemBody::Text {
            text: "second_utf8_tail_marker".into(),
        },
    );
    push_item(
        &store,
        f.backend,
        lease,
        Some(f.api),
        Some("agent:orphan-7".to_string()),
        at,
        "orphan:1",
        ItemBody::Text {
            text: "unattributed_child_evidence_marker".into(),
        },
    );

    let first = store
        .search_threads(
            Reader::Builder,
            &Query {
                run: Some(run),
                byte_budget: Some(120),
                ..Default::default()
            },
            str::to_owned,
        )
        .unwrap();
    assert!(!first.passages.is_empty());
    assert!(
        first.continuation.is_some(),
        "small byte budget yields continuation cursor"
    );
    let mut assembled = String::new();
    for p in &first.passages {
        assembled.push_str(&p.quote);
    }
    let mut next = first.continuation;
    let mut saw_tail = false;
    let mut steps = 0;
    while let Some(cont) = next {
        steps += 1;
        assert!(steps < 30, "continuation must terminate");
        let page = store
            .search_threads(
                Reader::Builder,
                &Query {
                    run: Some(run),
                    byte_budget: Some(120),
                    continuation: Some(cont),
                    ..Default::default()
                },
                str::to_owned,
            )
            .unwrap();
        for p in &page.passages {
            if p.quote.contains("second_utf8_tail_marker") {
                saw_tail = true;
            } else {
                assembled.push_str(&p.quote);
            }
        }
        next = page.continuation;
    }
    assert!(
        assembled.contains(&long_utf8),
        "UTF-8 content preserved across continuation slices"
    );
    assert!(saw_tail, "subsequent rows reached via continuation");

    let task_page = store
        .search_threads(
            Reader::Builder,
            &Query {
                thread: Some(f.api.to_string()),
                ..Default::default()
            },
            str::to_owned,
        )
        .unwrap();
    assert!(
        task_page.runs.iter().any(|r| r.run == run),
        "task read exposes bound run links: {:#?}",
        task_page.runs
    );

    let orphan = store
        .search_threads(
            Reader::Builder,
            &Query {
                query: Some("unattributed_child_evidence_marker".into()),
                ..Default::default()
            },
            str::to_owned,
        )
        .unwrap();
    assert_eq!(orphan.passages.len(), 1, "unattributed child not dropped");
    assert_eq!(
        orphan.passages[0].capture,
        Some(x100_core::thread::Capture::Partial {
            why: vec![Partial::Unattributed]
        }),
        "unattributed child marked partial"
    );
}

#[test]
fn latest_before_and_around_reads_reach_past_ten_thousand_items_of_one_thread() {
    let dir = tempfile::tempdir().unwrap();
    let clock = FakeClock::new(Timestamp::from_millis(1_000));
    let store = ProjectStore::open(dir.path(), Arc::new(clock)).unwrap();
    let (agent, lease) = (AgentId::from_u128(1), Lease::first(RunId::from_u128(1)));
    let key = ThreadKey::run(agent, lease.run);
    let total = 12_000u64;
    let mut batch = Vec::new();
    for n in 1..=total {
        batch.push(NewThreadItem::for_run(
            &key,
            lease,
            lease.run,
            format!("row:{n}"),
            Timestamp::from_millis(1_000 + n),
            ItemBody::Text {
                text: format!("line {n}"),
            },
        ));
        if batch.len() == 1_000 {
            store
                .log
                .commit_with_items(Vec::new(), std::mem::take(&mut batch))
                .unwrap();
        }
    }
    let positions = |q: Query| -> Vec<u64> {
        store
            .search_threads(Reader::Builder, &q, str::to_owned)
            .unwrap()
            .passages
            .iter()
            .map(|p| p.reference.position)
            .collect()
    };

    let latest = positions(Query {
        limit: Some(3),
        ..Default::default()
    });
    assert_eq!(latest, [12_000, 11_999, 11_998], "the newest items first");

    let before = positions(Query {
        thread: Some(key.to_string()),
        before: Some(11_500),
        limit: Some(3),
        ..Default::default()
    });
    assert_eq!(before, [11_499, 11_498, 11_497]);

    let after = positions(Query {
        thread: Some(key.to_string()),
        after: Some(11_000),
        limit: Some(2),
        ..Default::default()
    });
    assert_eq!(after, [11_001, 11_002]);

    let anchor = store
        .search_threads(
            Reader::Builder,
            &Query {
                thread: Some(key.to_string()),
                before: Some(11_001),
                limit: Some(1),
                ..Default::default()
            },
            str::to_owned,
        )
        .unwrap()
        .passages
        .remove(0)
        .reference;
    assert_eq!(anchor.position, 11_000);
    let around = positions(Query {
        around: Some(anchor),
        limit: Some(5),
        ..Default::default()
    });
    assert_eq!(around, [10_998, 10_999, 11_000, 11_001, 11_002]);

    let found = positions(Query {
        query: Some("11999".into()),
        ..Default::default()
    });
    assert_eq!(found, [11_999]);
}

#[test]
fn full_text_hits_keep_their_rank_and_are_not_dropped_by_their_snippet() {
    let dir = tempfile::tempdir().unwrap();
    let clock = FakeClock::new(Timestamp::from_millis(1_000));
    let store = ProjectStore::open(dir.path(), Arc::new(clock)).unwrap();
    let (agent, lease) = (AgentId::from_u128(1), Lease::first(RunId::from_u128(1)));
    let key = ThreadKey::run(agent, lease.run);
    let filler = "ordinary words about the build ".repeat(60);
    let bodies = [
        ItemBody::Text {
            text: "zephyr zephyr zephyr".into(),
        },
        ItemBody::Text {
            text: format!("{filler} zephyr {filler}"),
        },
        ItemBody::ToolResult {
            call: "c1".into(),
            output: format!("deadlock found first. {filler} and at the very end sqlite"),
            is_error: false,
        },
        ItemBody::Text {
            text: "a café au lait".into(),
        },
    ];
    for (n, body) in bodies.into_iter().enumerate() {
        store
            .threads
            .upsert(NewThreadItem::for_run(
                &key,
                lease,
                lease.run,
                format!("row:{n}"),
                Timestamp::from_millis(2_000 + n as u64),
                body,
            ))
            .unwrap();
    }
    let hits = |query: &str| -> Vec<u64> {
        store
            .search_threads(
                Reader::Builder,
                &Query {
                    query: Some(query.into()),
                    ..Default::default()
                },
                str::to_owned,
            )
            .unwrap()
            .passages
            .iter()
            .map(|p| p.reference.position)
            .collect()
    };
    assert_eq!(hits("zephyr"), [1, 2], "the denser, older hit ranks first");
    assert_eq!(hits("deadlock sqlite"), [3], "words far apart in one item");
    assert_eq!(hits("cafe"), [4], "diacritics fold as the index folds them");
}

#[test]
fn before_and_after_without_a_thread_are_refused() {
    let (_dir, store, f) = project(false);
    let refused = store
        .search_threads(
            Reader::Builder,
            &Query {
                run: Some(f.backend_lease.run),
                before: Some(5),
                ..Default::default()
            },
            str::to_owned,
        )
        .unwrap_err();
    assert!(refused.to_string().contains("pass `thread`"), "{refused}");
}
