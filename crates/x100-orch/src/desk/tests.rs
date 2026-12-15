use std::future::Future;
use std::sync::Arc;
use std::sync::mpsc;
use std::task::Poll;

use x100_core::action::{ActionState, Request};
use x100_core::event::ProjectEvent;
use x100_core::id::ProjectId;
use x100_core::money::Percent;
use x100_core::settings::DaemonSettings;
use x100_core::task::Progress;
use x100_core::testing::fernleaf;
use x100_core::time::{Clock, FakeClock};
use x100_core::tool::{TaskOp, ToolCall};
use x100_jobs::Scheduler;
use x100_store::ProjectStore;
use x100_vault::Redactor;

use super::Desk;
use crate::ctx::ProjectCtx;
use crate::tools::Tool;

fn note(call: &ToolCall) -> Option<&str> {
    match call {
        ToolCall::Task(TaskOp::Update { progress, .. }) => {
            progress.as_ref().map(|p| p.note.as_str())
        }
        _ => None,
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_close_waits_for_a_call_admitted_before_it_which_takes_effect_once() {
    let f = fernleaf();
    let dir = tempfile::tempdir().unwrap();
    let fake = FakeClock::new(f.log[0].at);
    let clock: Arc<dyn Clock> = Arc::new(fake.clone());
    let store = ProjectStore::open(dir.path(), Arc::clone(&clock)).unwrap();
    for e in &f.log {
        fake.set(e.at).unwrap();
        store.log.append(e.by, e.event.clone()).unwrap();
    }
    let jobs = Scheduler::new(store.log.clone(), Arc::clone(&clock));
    let ctx = ProjectCtx::new(
        ProjectId::from_u128(1),
        store,
        dir.path().to_path_buf(),
        clock,
        Arc::new(DaemonSettings::default),
        jobs,
    );
    let desk = Desk::new(Arc::new(DaemonSettings::default), Redactor::for_values(&[]));
    let lease = f.backend_lease;
    let token = desk.issue(lease, Arc::clone(&ctx)).token;
    let update = |text: &str| {
        ToolCall::Task(TaskOp::Update {
            task: f.api,
            progress: Some(Progress {
                note: text.into(),
                done: Some(Percent::new(90).unwrap()),
            }),
            effort: None,
            specs: None,
        })
    };

    let (locked, is_locked) = mpsc::channel();
    let (release, released) = mpsc::channel::<()>();
    let holder = std::thread::spawn({
        let ctx = Arc::clone(&ctx);
        move || {
            let _writer = ctx.writer();
            locked.send(()).unwrap();
            let _ = released.recv();
        }
    });
    is_locked.recv().unwrap();

    let reply = desk.call(lease, &token, update("IN-FLIGHT"));
    let close = desk.close(lease);
    tokio::pin!(close);
    let first = std::future::poll_fn(|cx| Poll::Ready(close.as_mut().poll(cx))).await;
    assert!(
        first.is_pending(),
        "the close returned while a call it admitted was still being carried out: {first:?}"
    );
    let late = desk.call(lease, &token, update("LATE")).await.unwrap_err();
    assert!(late.contains("stopped acting"), "{late}");

    release.send(()).unwrap();
    holder.join().unwrap();
    let (action, tool) = close
        .await
        .expect("the close names the call that reached the log");
    reply
        .await
        .expect("the call admitted before the close is carried out");
    assert_eq!(tool, Tool::Task);

    let s = ctx.store.log.state();
    let record = s.action(action).expect("the call's action");
    assert_eq!(record.state, ActionState::CarriedOut);
    assert!(
        matches!(&record.action.request, Request::Tool { call, .. } if note(call) == Some("IN-FLIGHT"))
    );
    assert_eq!(
        s.task(f.api)
            .unwrap()
            .progress
            .as_ref()
            .map(|p| p.note.as_str()),
        Some("IN-FLIGHT")
    );
    let proposed: Vec<_> = ctx
        .store
        .log
        .read_after(None, 100_000)
        .unwrap()
        .into_iter()
        .filter_map(|e| match e.event {
            ProjectEvent::ActionProposed(a) => match a.request {
                Request::Tool { call, .. } => note(&call)
                    .filter(|n| ["IN-FLIGHT", "LATE"].contains(n))
                    .map(str::to_owned),
                _ => None,
            },
            _ => None,
        })
        .collect();
    assert_eq!(
        proposed,
        ["IN-FLIGHT"],
        "once, and the late call not at all"
    );
}

fn names_specs(schema: &serde_json::Value) -> bool {
    match schema {
        serde_json::Value::Object(map) => map
            .iter()
            .any(|(key, value)| key == "specs" || key == "spec" || names_specs(value)),
        serde_json::Value::Array(items) => items.iter().any(names_specs),
        _ => false,
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn with_specs_off_no_tool_offers_a_specs_field_and_turning_them_on_offers_it_again() {
    use x100_core::party::Actor;
    use x100_core::project::SettingChange;

    let f = fernleaf();
    let dir = tempfile::tempdir().unwrap();
    let fake = FakeClock::new(f.log[0].at);
    let clock: Arc<dyn Clock> = Arc::new(fake.clone());
    let store = ProjectStore::open(dir.path(), Arc::clone(&clock)).unwrap();
    for e in &f.log {
        fake.set(e.at).unwrap();
        store.log.append(e.by, e.event.clone()).unwrap();
    }
    let jobs = Scheduler::new(store.log.clone(), Arc::clone(&clock));
    let ctx = ProjectCtx::new(
        ProjectId::from_u128(1),
        store,
        dir.path().to_path_buf(),
        clock,
        Arc::new(DaemonSettings::default),
        jobs,
    );
    let desk = Desk::new(Arc::new(DaemonSettings::default), Redactor::for_values(&[]));
    let lease = f.backend_lease;
    let token = desk.issue(lease, Arc::clone(&ctx)).token;
    let set = |on: bool| {
        ctx.store
            .log
            .append(
                Actor::Builder,
                ProjectEvent::SettingChanged(SettingChange::Specs(on)),
            )
            .unwrap();
    };

    let on = desk.listing(lease, &token).await.unwrap();
    let task = on
        .iter()
        .find(|(tool, _)| *tool == Tool::Task)
        .expect("the backend may update its task");
    assert!(
        task.1["properties"]["update"]["properties"]["specs"].is_object(),
        "{:#}",
        task.1
    );

    set(false);
    let off = desk.listing(lease, &token).await.unwrap();
    assert_eq!(
        off.iter().map(|(t, _)| *t).collect::<Vec<_>>(),
        on.iter().map(|(t, _)| *t).collect::<Vec<_>>(),
        "the same tools are offered"
    );
    for (tool, schema) in &off {
        assert!(!names_specs(schema), "{tool:?} offers specs: {schema:#}");
    }
    let refused = desk
        .call(
            lease,
            &token,
            ToolCall::Task(TaskOp::Update {
                task: f.api,
                progress: None,
                effort: None,
                specs: Some(vec![]),
            }),
        )
        .await
        .unwrap_err();
    assert!(refused.contains("specs are off"), "{refused}");

    set(true);
    let again = desk.listing(lease, &token).await.unwrap();
    assert_eq!(again, on);
}

#[test]
fn only_the_last_wait_ticket_rechecks_the_leases_inbox() {
    let f = fernleaf();
    let dir = tempfile::tempdir().unwrap();
    let ctx = ProjectCtx::holding(dir.path(), f.log);
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    assert!(ctx.ctl.set(tx.downgrade()).is_ok());
    let desk = Desk::new(Arc::new(DaemonSettings::default), Redactor::for_values(&[]));
    let lease = f.backend_lease;
    let endpoint = desk.issue(lease, ctx);
    let ticket = |tool| desk.admit(lease, &endpoint.token, tool).unwrap();
    let first = ticket(Tool::Wait);
    let last = ticket(Tool::Wait);
    drop(first);
    drop(ticket(Tool::ReadLog));
    assert!(rx.try_recv().is_err());
    drop(last);
    assert!(matches!(rx.try_recv(), Ok(crate::project::Ctl::WaitReleased(l)) if l == lease));
    assert!(rx.try_recv().is_err());
}
