mod common;

use std::sync::Arc;
use std::time::Instant;

use x100_core::action::{
    Action, ActionEvent, ActionKind, Classification, ClassifiedBy, Request, Risk,
};
use x100_core::event::{ProjectEvent, Seq};
use x100_core::fold::ProjectState;
use x100_core::id::{ActionId, AgentId, InboxItemId, RunId, TaskId};
use x100_core::money::Usage;
use x100_core::party::Actor;
use x100_core::run::{Lease, LeaseEvent, LeaseState, Via};
use x100_core::testing::{LogBuilder, fernleaf};
use x100_core::thread::{
    InputKind, ItemBody, NewThreadItem, Pos, ReadState, ThreadKey, steer_item_id,
};
use x100_core::time::{FakeClock, Timestamp};
use x100_store::{Error, ItemFilter, ProjectStore, UpsertOutcome};

fn run_item(agent: AgentId, lease: Lease, item_id: &str, ms: u64, body: ItemBody) -> NewThreadItem {
    let key = ThreadKey::run(agent, lease.run);
    NewThreadItem::for_run(
        &key,
        lease,
        lease.run,
        item_id,
        Timestamp::from_millis(ms),
        body,
    )
}

#[test]
fn streaming_deltas_upsert_in_place_with_stable_position_and_no_duplicates() {
    let dir = tempfile::tempdir().unwrap();
    let (_, clock) = common::clock();
    let store = ProjectStore::open(dir.path(), clock).unwrap();
    let (agent, lease) = (AgentId::from_u128(1), Lease::first(RunId::from_u128(1)));
    let key = ThreadKey::run(agent, lease.run);
    let thread = key.to_string();

    let mut d1 = run_item(
        agent,
        lease,
        "msg:1",
        10,
        ItemBody::Text { text: "Hel".into() },
    );
    d1.streaming = true;
    let (o1, s1) = store.threads.upsert(d1).unwrap();
    assert_eq!(o1, UpsertOutcome::Inserted(Pos(1)));
    assert!(s1.streaming);

    let mut d2 = run_item(
        agent,
        lease,
        "msg:1",
        11,
        ItemBody::Text {
            text: "Hello world".into(),
        },
    );
    d2.streaming = true;
    let (o2, s2) = store.threads.upsert(d2).unwrap();
    assert_eq!(o2, UpsertOutcome::Updated(Pos(1)));
    assert_eq!(s2.position, Pos(1));
    assert!(s2.streaming);

    let final_item = run_item(
        agent,
        lease,
        "msg:1",
        12,
        ItemBody::Text {
            text: "Hello world!".into(),
        },
    );
    let (o3, s3) = store.threads.upsert(final_item.clone()).unwrap();
    assert_eq!(o3, UpsertOutcome::Updated(Pos(1)));
    assert_eq!(s3.position, Pos(1));
    assert!(!s3.streaming);

    let (o4, s4) = store.threads.upsert(final_item).unwrap();
    assert_eq!(o4, UpsertOutcome::Duplicate(Pos(1)));
    assert_eq!(s4.position, Pos(1));

    let next = run_item(
        agent,
        lease,
        "msg:2",
        13,
        ItemBody::Text {
            text: "Second".into(),
        },
    );
    let (o5, _) = store.threads.upsert(next).unwrap();
    assert_eq!(o5, UpsertOutcome::Inserted(Pos(2)));

    let rows = store.threads.read_thread(&thread, None, 100).unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].position, Pos(1));
    assert_eq!(
        rows[0].body,
        ItemBody::Text {
            text: "Hello world!".into()
        }
    );
    assert!(!rows[0].streaming);
    assert_eq!(rows[1].position, Pos(2));

    let hits = store
        .threads
        .search_items(
            &ItemFilter {
                query: Some("world".into()),
                ..Default::default()
            },
            10,
        )
        .unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].0.position, Pos(1));
}

#[test]
fn a_steer_read_event_marks_its_thread_item_read_in_the_same_commit() {
    let dir = tempfile::tempdir().unwrap();
    let f = fernleaf();
    let mut b = LogBuilder::after(f.log.clone());
    b.builder_says("pivot to tests", None);
    let given: Vec<InboxItemId> = b.state().agent(f.lead).unwrap().inbox.waiting().collect();
    let (lease, running) = b
        .state()
        .live_leases()
        .find(|d| d.run.agent == f.lead)
        .map(|d| (d.lease, d.state == LeaseState::Running))
        .expect("the project lead's live connection");
    let on = |event| (Actor::Daemon, ProjectEvent::Lease { lease, event });
    if !running {
        b.push(
            Actor::Daemon,
            on(LeaseEvent::TurnStarted { given: Vec::new() }).1,
        );
    }
    let steered = LeaseEvent::ItemsGiven {
        given: given.clone(),
        via: Via::Steer,
    };
    b.push(Actor::Daemon, on(steered).1);
    let log = b.finish();
    let clock = FakeClock::new(log[0].at);
    let store = ProjectStore::open(dir.path(), Arc::new(clock.clone())).unwrap();
    for e in &log {
        clock.set(e.at).unwrap();
        store.log.append(e.by, e.event.clone()).unwrap();
    }
    let thread = ThreadKey::run(f.lead, lease.run).to_string();
    let mut steer = run_item(
        f.lead,
        lease,
        &steer_item_id(lease, given[0]),
        log.last().unwrap().at.as_millis(),
        ItemBody::Input {
            kind: InputKind::Steer,
            text: "pivot to tests".into(),
            inbox: given.clone(),
        },
    );
    steer.read_state = Some(ReadState::Unread);
    let (_, stored) = store.threads.upsert(steer).unwrap();
    assert_eq!(stored.read_state, Some(ReadState::Unread));
    assert_eq!(store.threads.unread_steers(&thread).unwrap().len(), 1);

    let read = LeaseEvent::SteerRead {
        items: given.clone(),
    };
    store
        .log
        .commit_with_items(vec![on(read.clone())], Vec::new())
        .unwrap();
    assert!(store.threads.unread_steers(&thread).unwrap().is_empty());
    assert!(store.log.with_state(|s| {
        s.agent(f.lead)
            .unwrap()
            .inbox
            .unread_steers(lease)
            .next()
            .is_none()
    }));
    let again = store.log.commit_with_items(vec![on(read)], Vec::new());
    assert!(matches!(again, Err(Error::Rejected(_))), "{again:?}");
}

#[test]
fn an_item_from_a_lease_that_is_not_its_runs_live_one_is_not_written() {
    let dir = tempfile::tempdir().unwrap();
    let f = fernleaf();
    let clock = FakeClock::new(f.log[0].at);
    let store = ProjectStore::open(dir.path(), Arc::new(clock.clone())).unwrap();
    for e in &f.log {
        clock.set(e.at).unwrap();
        store.log.append(e.by, e.event.clone()).unwrap();
    }
    let (lease, end) = store
        .log
        .with_state(|s| {
            s.live_leases()
                .find(|d| d.run.agent == f.lead)
                .map(|d| (d.lease, x100_core::run::at_restart(&d.state, d.receipts)))
        })
        .expect("the project lead's live connection");
    let thread = ThreadKey::run(f.lead, lease.run).to_string();
    let at = f.log.last().unwrap().at.as_millis();
    let said = |id: &str, text: &str| {
        run_item(f.lead, lease, id, at, ItemBody::Text { text: text.into() })
    };
    store
        .threads
        .upsert_from_live(said("live:1", "while live"))
        .expect("the live lease writes its thread");
    store
        .log
        .append(
            Actor::Daemon,
            ProjectEvent::Lease {
                lease,
                event: end.expect("a live lease ends at a restart"),
            },
        )
        .unwrap();
    let late = store
        .threads
        .upsert_from_live(said("late:1", "after its end"));
    assert!(late.is_err(), "{late:?}");
    let ids: Vec<String> = store
        .threads
        .read_thread(&thread, None, 1000)
        .unwrap()
        .into_iter()
        .map(|i| i.item_id)
        .collect();
    assert!(ids.contains(&"live:1".to_owned()), "{ids:?}");
    assert!(!ids.contains(&"late:1".to_owned()), "{ids:?}");
}

#[test]
fn crash_between_item_write_and_event_commit_leaves_neither_and_project_state_unchanged() {
    let dir = tempfile::tempdir().unwrap();
    let f = fernleaf();
    let clock = FakeClock::new(f.log[0].at);
    let store = ProjectStore::open(dir.path(), Arc::new(clock.clone())).unwrap();
    for e in &f.log {
        clock.set(e.at).unwrap();
        store.log.append(e.by, e.event.clone()).unwrap();
    }
    let state_before = store.log.state();
    let seq_before = store.log.last().unwrap();
    let key = ThreadKey::run(f.backend, f.backend_lease.run);
    let thread = key.to_string();
    let count_before = store
        .threads
        .read_thread(&thread, None, 1000)
        .unwrap()
        .len();

    let (_, mut event_rx) = store.log.snapshot_and_follow();
    let mut thread_rx = store.threads.follow_thread(&thread, None, &[]).unwrap().1;
    while thread_rx.try_recv().is_ok() {}

    store.log.inject_fault_between_item_and_event();
    let item = run_item(
        f.backend,
        f.backend_lease,
        "atomic:item:1",
        f.log.last().unwrap().at.as_millis() + 100,
        ItemBody::Compaction {
            detail: Some("should roll back".into()),
        },
    );
    let event = (
        Actor::Daemon,
        ProjectEvent::PreviewSet {
            url: "http://should-not-persist".into(),
        },
    );
    let err = store
        .log
        .commit_with_items(vec![event], vec![item])
        .unwrap_err();
    assert!(matches!(err, Error::InjectedFault(_)), "{err:?}");

    assert_eq!(store.log.state(), state_before);
    assert_eq!(store.log.last(), Some(seq_before));
    assert_eq!(
        store
            .threads
            .read_thread(&thread, None, 1000)
            .unwrap()
            .len(),
        count_before
    );
    assert!(
        event_rx.try_recv().is_err(),
        "no event follower woken on rollback"
    );
    assert!(
        thread_rx.try_recv().is_err(),
        "no thread follower woken on rollback"
    );
    drop(store);

    let reopened = ProjectStore::open(dir.path(), Arc::new(clock)).unwrap();
    assert_eq!(reopened.log.state(), state_before);
    assert_eq!(reopened.log.last(), Some(seq_before));
    let rows = reopened.threads.read_thread(&thread, None, 1000).unwrap();
    assert_eq!(rows.len(), count_before);
    assert!(rows.iter().all(|r| r.item_id != "atomic:item:1"));
    let all_events = reopened.log.read_after(None, 10_000).unwrap();
    assert_eq!(ProjectState::fold(&all_events).unwrap(), state_before);
}

#[test]
fn large_fixture_uses_indexes_has_zero_fts_rebuild_on_reopen_and_stays_fast() {
    let dir = tempfile::tempdir().unwrap();
    let (_, clock) = common::clock();
    let agent_a = AgentId::from_u128(10);
    let agent_b = AgentId::from_u128(20);
    let lease_a = Lease::first(RunId::from_u128(100));
    let lease_b = Lease::first(RunId::from_u128(200));
    let run_a = lease_a.run;
    let task_a = TaskId::from_u128(1000);
    let task_b = TaskId::from_u128(2000);
    let key_a = ThreadKey::run(agent_a, lease_a.run);
    let key_b = ThreadKey::run(agent_b, lease_b.run);
    let total_rows = 10_200usize;

    {
        let store = ProjectStore::open(dir.path(), clock.clone()).unwrap();
        let mut batch = Vec::with_capacity(500);
        for i in 0..total_rows {
            let is_a = i % 2 == 0;
            let (agent, lease, task) = if is_a {
                (agent_a, lease_a, task_a)
            } else {
                (agent_b, lease_b, task_b)
            };
            let needle = if i == 7_500 {
                "cobaltphoenix unique sentinel payload"
            } else {
                "ordinary working step output"
            };
            let body = match i % 5 {
                0 => ItemBody::Text {
                    text: format!("step {i} {needle}"),
                },
                1 => ItemBody::Thinking {
                    text: format!("reasoning {i} {needle}"),
                },
                2 => ItemBody::ToolCall {
                    call: format!("c{i}"),
                    name: "Bash".into(),
                    input: serde_json::json!({"command": format!("echo {i}")}),
                },
                3 => ItemBody::ToolResult {
                    call: format!("c{}", i - 1),
                    output: format!("result {i}"),
                    is_error: false,
                },
                _ => ItemBody::Usage {
                    usage: Usage {
                        input: 10,
                        output: 5,
                        ..Usage::default()
                    },
                },
            };
            let mut item = run_item(agent, lease, &format!("row:{i}"), 1_000 + i as u64, body);
            item.task_id = Some(task);
            item.turn = Some((i / 100) as u32 + 1);
            batch.push(item);
            if batch.len() == 500 {
                store
                    .log
                    .commit_with_items(Vec::new(), std::mem::take(&mut batch))
                    .unwrap();
            }
        }
        if !batch.is_empty() {
            store.log.commit_with_items(Vec::new(), batch).unwrap();
        }
    }

    let reopen_start = Instant::now();
    let store = ProjectStore::open(dir.path(), clock).unwrap();
    let reopen_ms = reopen_start.elapsed().as_millis();
    assert_eq!(
        store.log.total_changes(),
        0,
        "reopening the store must perform zero writes / zero FTS rebuilds"
    );

    let cases: [(&str, ItemFilter); 7] = [
        (
            "fts_match",
            ItemFilter {
                query: Some("cobaltphoenix".into()),
                ..Default::default()
            },
        ),
        (
            "by_thread",
            ItemFilter {
                thread: Some(key_a.to_string()),
                after_pos: Some(Pos(100)),
                ..Default::default()
            },
        ),
        (
            "by_run",
            ItemFilter {
                run_id: Some(run_a),
                ..Default::default()
            },
        ),
        (
            "by_task",
            ItemFilter {
                task_id: Some(task_a),
                ..Default::default()
            },
        ),
        (
            "by_agent",
            ItemFilter {
                agent_id: Some(agent_b),
                ..Default::default()
            },
        ),
        (
            "by_thread_turn",
            ItemFilter {
                thread: Some(key_b.to_string()),
                turn: Some(12),
                ..Default::default()
            },
        ),
        (
            "by_kind_and_time",
            ItemFilter {
                kinds: vec!["thinking"],
                since: Some(Timestamp::from_millis(5_000)),
                until: Some(Timestamp::from_millis(6_000)),
                ..Default::default()
            },
        ),
    ];

    let is_table_scan = |plan: &[String]| {
        plan.iter().any(|line| {
            line.starts_with("SCAN t ")
                || line == "SCAN t"
                || line.starts_with("SCAN thread_items ")
                || line == "SCAN thread_items"
        })
    };

    for (name, filter) in &cases {
        let plan = store.threads.explain_search_plan(filter, 50).unwrap();
        let joined = plan.join(" | ");
        assert!(
            !is_table_scan(&plan),
            "{name} fell back to full table scan: {joined}"
        );
        let t0 = Instant::now();
        let hits = store.threads.search_items(filter, 50).unwrap();
        let elapsed = t0.elapsed();
        assert!(!hits.is_empty(), "{name} returned no rows");
        assert!(
            elapsed.as_millis() < 500,
            "{name} took {:?} (> 500ms) on {total_rows} rows",
            elapsed
        );
        eprintln!("PLAN {name}: {joined} ({:?}, {} hits)", elapsed, hits.len());
    }

    let time_only = ItemFilter {
        since: Some(Timestamp::from_millis(9_000)),
        until: Some(Timestamp::from_millis(9_100)),
        ..Default::default()
    };
    let time_plan = store.threads.explain_search_plan(&time_only, 50).unwrap();
    let time_joined = time_plan.join(" | ");
    assert!(
        !is_table_scan(&time_plan),
        "by_time fell back to full table scan: {time_joined}"
    );
    let t0 = Instant::now();
    let time_hits = store.threads.search_items(&time_only, 50).unwrap();
    eprintln!(
        "PLAN by_time: {time_joined} ({:?}, {} hits); reopen={}ms",
        t0.elapsed(),
        time_hits.len(),
        reopen_ms
    );
    assert!(!time_hits.is_empty());
}

#[test]
fn actions_project_into_thread_items_atomically_with_events() {
    let dir = tempfile::tempdir().unwrap();
    let f = fernleaf();
    let clock = FakeClock::new(f.log[0].at);
    let store = ProjectStore::open(dir.path(), Arc::new(clock.clone())).unwrap();
    for e in &f.log {
        clock.set(e.at).unwrap();
        store.log.append(e.by, e.event.clone()).unwrap();
    }
    let key = ThreadKey::run(f.backend, f.backend_lease.run);
    let thread = key.to_string();
    let action_id = ActionId::from_u128(555);
    clock
        .set(Timestamp::from_millis(
            f.log.last().unwrap().at.as_millis() + 10,
        ))
        .unwrap();
    store
        .log
        .append(
            Actor::Daemon,
            ProjectEvent::ActionProposed(Action {
                id: action_id,
                agent: f.backend,
                request: Request::Command {
                    lease: f.backend_lease,
                    command: "cargo test".into(),
                },
            }),
        )
        .unwrap();
    store
        .log
        .append(
            Actor::Daemon,
            ProjectEvent::Action {
                action: action_id,
                event: ActionEvent::Classified(Classification {
                    kind: ActionKind::Other,
                    risk: Risk::Medium,
                    by: ClassifiedBy::Rules,
                    why: "needs approval".into(),
                }),
            },
        )
        .unwrap();
    store
        .log
        .append(
            Actor::Daemon,
            ProjectEvent::Action {
                action: action_id,
                event: ActionEvent::Held,
            },
        )
        .unwrap();
    let rows = store.threads.read_thread(&thread, None, 1000).unwrap();
    let actions: Vec<_> = rows
        .iter()
        .filter(|r| matches!(r.body, ItemBody::Action { action, .. } if action == action_id))
        .collect();
    assert_eq!(actions.len(), 3);
    assert_eq!(rows.last().unwrap().position, Pos(rows.len() as u64));

    let seq_before = store.log.last();
    let approved = ProjectEvent::Action {
        action: action_id,
        event: ActionEvent::Approved,
    };
    store.log.inject_fault_between_item_and_event();
    let err = store
        .log
        .append(Actor::Builder, approved.clone())
        .unwrap_err();
    assert!(matches!(err, Error::InjectedFault(_)), "{err:?}");
    assert_eq!(store.log.last(), seq_before, "the event is not kept");
    assert_eq!(
        store.threads.read_thread(&thread, None, 1000).unwrap(),
        rows,
        "nor is the item it projects"
    );

    let unknown = ProjectEvent::Action {
        action: ActionId::from_u128(999),
        event: ActionEvent::Held,
    };
    store.log.append(Actor::Daemon, unknown).unwrap_err();
    assert_eq!(store.log.last(), seq_before);
    assert_eq!(
        store.threads.read_thread(&thread, None, 1000).unwrap(),
        rows
    );

    let kept = store.log.append(Actor::Builder, approved).unwrap();
    assert_eq!(kept.seq, Seq(seq_before.unwrap().0 + 1));
    let after = store.threads.read_thread(&thread, None, 1000).unwrap();
    assert_eq!(after.len(), rows.len() + 1, "{after:#?}");
    assert!(
        matches!(&after.last().unwrap().body, ItemBody::Action { action, .. } if *action == action_id),
        "the event and its item are kept together: {after:#?}"
    );
}

#[test]
fn a_live_thread_follower_hears_an_item_told_twice_once() {
    let dir = tempfile::tempdir().unwrap();
    let (_, clock) = common::clock();
    let store = ProjectStore::open(dir.path(), clock).unwrap();
    let (agent, lease) = (AgentId::from_u128(3), Lease::first(RunId::from_u128(3)));
    let thread = ThreadKey::run(agent, lease.run).to_string();
    let mut heard = store.threads.follow_thread(&thread, None, &[]).unwrap().1;
    let said = |id: &str, text: &str| {
        run_item(
            agent,
            lease,
            id,
            1_000,
            ItemBody::Text { text: text.into() },
        )
    };
    let (first, _) = store.threads.upsert(said("row-1", "once")).unwrap();
    let (again, _) = store.threads.upsert(said("row-1", "once")).unwrap();
    store.threads.upsert(said("row-2", "next")).unwrap();
    assert!(matches!(first, UpsertOutcome::Inserted(_)), "{first:?}");
    assert!(matches!(again, UpsertOutcome::Duplicate(_)), "{again:?}");
    let mut ids = Vec::new();
    while let Ok(item) = heard.try_recv() {
        ids.push(item.item_id);
    }
    assert_eq!(ids, ["row-1", "row-2"]);
}

#[test]
fn a_resumed_session_replayed_by_a_later_connection_of_the_agent_is_stored_once() {
    let dir = tempfile::tempdir().unwrap();
    let (_, clock) = common::clock();
    let agent = AgentId::from_u128(1);
    let (first, resumed, other_task) = (
        Lease::first(RunId::from_u128(1)),
        Lease {
            run: RunId::from_u128(1),
            generation: 2,
        },
        Lease::first(RunId::from_u128(3)),
    );
    let run = first.run;
    let session = |lease: Lease| {
        let key = ThreadKey::run(agent, lease.run);
        ["claude:s:text:u-1", "claude:s:usage:msg_1"].map(|source| {
            NewThreadItem::for_run(
                &key,
                lease,
                lease.run,
                source,
                Timestamp::from_millis(10),
                ItemBody::Text {
                    text: format!("said in {source}"),
                },
            )
        })
    };
    {
        let store = ProjectStore::open(dir.path(), clock.clone()).unwrap();
        for item in session(first) {
            assert!(matches!(
                store.threads.upsert(item).unwrap().0,
                UpsertOutcome::Inserted(_)
            ));
        }
    }
    let store = ProjectStore::open(dir.path(), clock).unwrap();
    for item in session(resumed) {
        assert!(
            matches!(
                store.threads.upsert(item).unwrap().0,
                UpsertOutcome::Duplicate(_)
            ),
            "a later connection of the same run replays the session"
        );
    }
    for item in session(other_task) {
        assert!(
            matches!(
                store.threads.upsert(item).unwrap().0,
                UpsertOutcome::Duplicate(_)
            ),
            "a resume that moved to another task replays the session too"
        );
    }
    let key = ThreadKey::run(agent, resumed.run);
    let fresh = NewThreadItem::for_run(
        &key,
        resumed,
        run,
        "claude:s:text:u-2",
        Timestamp::from_millis(20),
        ItemBody::Text {
            text: "new after the resume".into(),
        },
    );
    assert_eq!(
        store.threads.upsert(fresh).unwrap().0,
        UpsertOutcome::Inserted(Pos(3)),
        "the run's thread goes on across its lease generations"
    );
    let all = store.threads.read_agent(agent, None, 100).unwrap();
    assert_eq!(all.len(), 3, "{all:#?}");
    let other = AgentId::from_u128(2);
    let theirs = NewThreadItem::for_run(
        &ThreadKey::run(other, RunId::from_u128(9)),
        Lease::first(RunId::from_u128(9)),
        RunId::from_u128(9),
        "claude:s:text:u-1",
        Timestamp::from_millis(30),
        ItemBody::Text {
            text: "another agent".into(),
        },
    );
    assert_eq!(
        store.threads.upsert(theirs).unwrap().0,
        UpsertOutcome::Inserted(Pos(1))
    );
}
