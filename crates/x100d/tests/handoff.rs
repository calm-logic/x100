mod common;
#[allow(dead_code)]
#[path = "../../x100-orch/tests/common/mcp.rs"]
mod mcp;
#[path = "handoff/rig.rs"]
mod rig;

use std::time::Duration;

use rig::*;
use serde_json::json;
use x100_core::action::{ActionState, Request};
use x100_core::event::ProjectEvent;
use x100_core::job::ProjectJob;
use x100_core::run::{Failure, HandoffCause, InFlight, LeaseStart, LeaseState, TakeoverCause};
use x100_core::task::{Outcome, TaskState};
use x100_core::thread::{InputKind, ItemBody as Item};
use x100_core::tool::ToolCall;

fn finished_after_takeover(word: &str) -> String {
    format!(
        r#"
[[turn]]
when = {{ start_pack_contains = "You take over", input_contains = "A task for you: SCENARIO {word}" }}
repeat = true
steps = [
  {{ call = {{ load_skill = {{ name = "x100:activity" }} }} }},
  {{ call = {{ report = {{ task = "{{{{input:Task}}}}", outcome = "completed", summary = "{word} finished after the takeover.", coverage = [{{ spec = "specs/request.md#request", requirement = "Hand work between connections", met = true, how = "The work described by the task reached the reported state." }}] }} }} }},
]
"#
    )
}

const HELPED: &str = r#"
[[turn]]
when = { start_pack_contains = "You take over", input_contains = "Helped." }
repeat = true
steps = [
  { call = { load_skill = { name = "x100:activity" } } },
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "KILL finished after the takeover.", coverage = [{ spec = "specs/request.md#request", requirement = "Hand work between connections", met = true, how = "The work described by the task reached the reported state." }] } } },
]
"#;

const KILL: &str = r#"
[[turn]]
when = { input_contains = "A task for you: SCENARIO KILL" }
steps = [
  { write = "first.txt", content = "written by the first connection" },
  { call = { delegate = { name = "Helper", task = { new = { title = "Help", ask = "Help out.", attachments = [] } }, effort = "low" } } },
  { call = { ask = { text = "KILL-MESSAGE", header = "Next", options = [ { label = "Yes", description = "Go on", recommended = true }, { label = "No", description = "Hold off" } ] } } },
  { call = { schedule = { when = { once = { at = 1795000000000 } }, does = { wake = { agent = "{{pack:Your id}}", note = "KILL-JOB" } } } } },
  { call = { task = { update = { task = "{{input:Task}}", progress = { note = "KILL-NOTE: wrote first.txt, delegated, told the builder, scheduled a job.", done = 50 } } } } },
  { run = "sleep 600" },
]

[[turn]]
when = { input_contains = "A task for you: Help" }
repeat = true
steps = [
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Helped." } } },
]
"#;

fn takeover_of(why: &LeaseStart) -> (HandoffCause, InFlight) {
    let LeaseStart::Handoff(h) = why else {
        panic!("not a handoff: {why:?}")
    };
    (h.cause.clone(), h.in_flight.clone())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_killed_connection_is_taken_over_by_the_other_provider_which_finishes_the_task() {
    let turns = format!(
        "{}{HELPED}{}{KILL}",
        set_up("KILL"),
        finished_after_takeover("KILL")
    );
    let rig = Rig::start("kill", &turns).await;
    let task = rig.brief("KILL").await;
    let lead = rig.lead;
    let first = rig.begins(lead, "run").await;
    rig.kill(first);

    let report = rig
        .until("the project lead's task is reported", |p| {
            match &p.task(task)?.state {
                TaskState::InReview(_, r, _) | TaskState::Done(_, r) => Some(r.clone()),
                _ => None,
            }
        })
        .await;
    assert_eq!(report.outcome, Outcome::Completed);
    assert_eq!(report.summary, "KILL finished after the takeover.");

    let leases = rig.leases_since(lead, first);
    assert_eq!(leases.len(), 2, "one takeover: {leases:#?}");
    let (old, new) = (&leases[0], &leases[1]);
    assert_eq!(old.lease, first);
    assert!(
        matches!(old.state, LeaseState::Failed(Failure::ProcessExited { .. })),
        "{:?}",
        old.state
    );
    assert_eq!(rig.provider(old.lease), CHEAP);
    assert_eq!(rig.provider(new.lease), DEAR, "the other provider");
    let s = rig.state();
    let range = s.project().unwrap().settings.effort;
    let needs = s.task(task).unwrap().state.assignment().unwrap().effort;
    assert!(
        range.admits(new.grant.effort, needs),
        "{:?} in {range:?} for {needs:?}",
        new.grant.effort
    );
    let LeaseStart::Handoff(h) = &new.grant.why else {
        panic!(
            "the new connection's record names no handoff: {:?}",
            new.grant.why
        )
    };
    assert_eq!(h.replaces, first);
    assert!(matches!(
        h.cause,
        HandoffCause::Takeover(TakeoverCause::Failed(Failure::ProcessExited { .. }))
    ));
    assert_eq!(
        h.in_flight,
        InFlight::Command {
            command: "sleep 600".into()
        }
    );

    let log = rig.log().await;
    let at = |f: &dyn Fn(&ProjectEvent) -> bool| log.iter().position(|e| f(&e.event));
    let failed = at(&|e| {
        matches!(e, ProjectEvent::Lease { lease, event: x100_core::run::LeaseEvent::Failed(_) } if *lease == first)
    })
    .expect("the failure is in the log");
    let started = at(&|e| matches!(e, ProjectEvent::Run { run, event: x100_core::run::RunEvent::LeaseGranted { generation, .. } } if x100_core::run::Lease { run: *run, generation: *generation } == new.lease))
        .expect("the new connection is in the log");
    let checkpoint = log[failed..started]
        .iter()
        .find_map(|e| match &e.event {
            ProjectEvent::Run {
                run,
                event: x100_core::run::RunEvent::Checkpointed { commit },
            } if *run == first.run => Some(commit.0.clone()),
            _ => None,
        })
        .expect("the worktree is checkpointed between the failure and the new connection");
    let kept = std::process::Command::new("git")
        .arg("-C")
        .arg(rig.worktree(lead))
        .args(["show", &format!("{checkpoint}:first.txt")])
        .output()
        .unwrap();
    assert_eq!(
        String::from_utf8_lossy(&kept.stdout),
        "written by the first connection"
    );

    let pack = rig.start_pack(new.lease).await;
    assert!(!pack.contains("DAEMON TOOL CALLS IN THIS TASK"));
    assert!(pack.contains("KILL-NOTE"), "{pack}");
    assert!(
        pack.contains(&format!(
            "You take over the work of your previous connection, {first}"
        )),
        "{pack}"
    );
    assert!(pack.contains("its process was killed"), "{pack}");
    assert!(
        pack.contains("`sleep 600`") && pack.contains("outcome is unknown"),
        "{pack}"
    );

    let count = |f: &dyn Fn(&ProjectEvent) -> bool| log.iter().filter(|e| f(&e.event)).count();
    assert_eq!(
        count(&|e| matches!(e, ProjectEvent::TaskOpened { task, .. } if task.title == "Help")),
        1
    );
    assert_eq!(
        count(&|e| matches!(e, ProjectEvent::MessageSent(m) if m.body == "KILL-MESSAGE")),
        1
    );
    assert_eq!(
        count(&|e| matches!(e, ProjectEvent::JobScheduled(j)
            if matches!(&j.does, ProjectJob::Wake { note, .. } if note == "KILL-JOB"))),
        1
    );

    let transcript = rig.transcript(lead).await;
    let mut seen = vec![];
    for e in &transcript {
        if let Some(lease) = e.lease
            && seen.last() != Some(&lease)
        {
            seen.push(lease);
        }
    }
    assert!(
        seen.ends_with(&[first, new.lease]),
        "one record, the first connection's entries and then the second's: {seen:?}"
    );
    let calls = transcript
        .iter()
        .find_map(|e| match &e.body {
            Item::ToolResult {
                output,
                is_error: false,
                ..
            } if output.contains("Recent actions in this task") => Some(output),
            _ => None,
        })
        .expect("a takeover can look up the calls");
    for name in ["- delegate ", "- ask ", "- schedule ", "- task "] {
        assert!(calls.contains(name), "{name} in\n{calls}");
    }
    assert!(transcript.iter().any(|e| {
        e.lease == Some(new.lease)
            && matches!(
                e.body,
                Item::ConnectionStarted {
                    from: Some(prev),
                    ..
                } if prev == first
            )
    }));
    assert!(transcript.iter().any(|e| {
        e.lease == Some(new.lease)
            && matches!(
                &e.body,
                Item::Input {
                    kind: InputKind::StartPack | InputKind::InitialContext,
                    text,
                    ..
                } if text.contains("You take over")
            )
    }));
    rig.finish().await;
}

const INFLIGHT: &str = r#"
[[turn]]
when = { input_contains = "A task for you: SCENARIO INFLIGHT" }
steps = [
  { call = { ask = { text = "INFLIGHT-MESSAGE", header = "Next", options = [ { label = "Yes", description = "Go on", recommended = true }, { label = "No", description = "Hold off" } ] } }, crash = 9 },
]
"#;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_daemon_call_in_flight_when_its_connection_dies_takes_effect_once() {
    let turns = format!(
        "{}{}{INFLIGHT}",
        set_up("INFLIGHT"),
        finished_after_takeover("INFLIGHT")
    );
    let rig = Rig::start("inflight", &turns).await;
    let task = rig.brief("INFLIGHT").await;
    let lead = rig.lead;
    rig.until("the task is reported", |p| {
        (!matches!(
            p.task(task)?.state,
            TaskState::Pending(_) | TaskState::InProgress(_)
        ))
        .then_some(())
    })
    .await;

    let crashed = rig
        .leases_of(lead)
        .into_iter()
        .find(|d| matches!(d.state, LeaseState::Failed(_)))
        .expect("the connection that made the call is gone");
    let leases = rig.leases_since(lead, crashed.lease);
    assert_eq!(leases.len(), 2, "{leases:#?}");
    assert_eq!(
        leases[0].state,
        LeaseState::Failed(Failure::ProcessExited { code: Some(9) })
    );
    let (cause, in_flight) = takeover_of(&leases[1].grant.why);
    assert!(matches!(
        cause,
        HandoffCause::Takeover(TakeoverCause::Failed(Failure::ProcessExited {
            code: Some(9)
        }))
    ));
    let InFlight::ToolCall { action } = in_flight else {
        panic!("the call is in flight: {in_flight:?}")
    };
    let s = rig.state();
    let record = s.action(action).expect("the call's action");
    assert_eq!(record.state, ActionState::CarriedOut);
    assert!(matches!(&record.action.request,
        Request::Tool { lease, call: ToolCall::Ask { text, .. } } if *lease == leases[0].lease && text == "INFLIGHT-MESSAGE"));

    let log = rig.log().await;
    let sent: Vec<_> = log
        .iter()
        .filter_map(|e| match &e.event {
            ProjectEvent::MessageSent(m) if m.body == "INFLIGHT-MESSAGE" => Some(m.id),
            _ => None,
        })
        .collect();
    assert_eq!(sent.len(), 1, "the call took effect once");
    let pack = rig.start_pack(leases[1].lease).await;
    assert!(
        pack.contains("It was making a daemon tool call when it stopped, ask"),
        "{pack}"
    );
    assert!(
        pack.contains(&sent[0].to_string()),
        "the call's result, the message's id, is in the pack:\n{pack}"
    );
    rig.finish().await;
}

const REPLACED: &str = r#"
[[turn]]
when = { input_contains = "A task for you: SCENARIO REPLACED" }
steps = [
  { write = ".x100/endpoint", content = "{{tools:url}} {{tools:token}}" },
  { run = "sleep 600" },
]
"#;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_call_from_a_crashed_lease_is_refused_naming_the_runs_live_generation() {
    let turns = format!(
        "{}{}{REPLACED}",
        set_up("REPLACED"),
        finished_after_takeover("REPLACED")
    );
    let rig = Rig::start("replaced", &turns).await;
    let task = rig.brief("REPLACED").await;
    let lead = rig.lead;
    let first = rig.begins(lead, "run").await;
    let endpoint = std::fs::read_to_string(rig.worktree(lead).join(".x100/endpoint")).unwrap();
    let (url, token) = endpoint.split_once(' ').expect("an address and a token");

    rig.kill(first);
    rig.until("the task is reported", |p| {
        (!matches!(
            p.task(task)?.state,
            TaskState::Pending(_) | TaskState::InProgress(_)
        ))
        .then_some(())
    })
    .await;

    let stale = mcp::Client::at(url, token);
    let answer = stale
        .call(
            "ask",
            json!({ "text": "STALE-MESSAGE", "header": "Next", "options": [
                { "label": "Yes", "description": "Go on." },
                { "label": "No", "description": "Hold off." },
            ] }),
        )
        .await;
    assert!(answer.is_error, "{answer:?}");
    assert!(
        answer.text.contains(&format!(
            "the run's live lease is generation {}",
            first.generation + 1
        )),
        "{answer:?}"
    );
    assert!(
        rig.log().await.iter().all(|e| !matches!(&e.event,
            ProjectEvent::MessageSent(m) if m.body == "STALE-MESSAGE")),
        "a refused call changes nothing"
    );

    let leases = rig.leases_since(lead, first);
    assert!(
        matches!(
            leases[0].state,
            LeaseState::Failed(Failure::ProcessExited { .. })
        ),
        "{:?}",
        leases[0].state
    );
    assert_eq!(
        leases[1].lease,
        x100_core::run::Lease {
            run: first.run,
            generation: first.generation + 1
        },
        "the takeover is the run's next lease generation"
    );
    let (cause, in_flight) = takeover_of(&leases[1].grant.why);
    assert!(
        matches!(
            cause,
            HandoffCause::Takeover(TakeoverCause::Failed(Failure::ProcessExited { .. }))
        ),
        "{cause:?}"
    );
    assert_eq!(
        in_flight,
        InFlight::Command {
            command: "sleep 600".into()
        }
    );
    rig.finish().await;
}

const STALL: &str = r#"
[[turn]]
when = { input_contains = "A task for you: SCENARIO STALL" }
steps = [{ text = "going quiet" }, { stall = true }]
"#;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stalled_connection_is_replaced_once_the_stall_timeout_passes() {
    let turns = format!(
        "{}{}{STALL}",
        set_up("STALL"),
        finished_after_takeover("STALL")
    );
    let rig = Rig::start("stall", &turns).await;
    let task = rig.brief("STALL").await;
    let lead = rig.lead;
    let quiet = Item::Text {
        text: "going quiet".into(),
    };
    let first = rig.wrote(lead, &quiet).await;
    let timeout = rig.client.with_state(|s| s.daemon.settings().stall_timeout);

    rig.clock_to(START + timeout - Duration::from_secs(1)).await;
    tokio::time::sleep(Duration::from_millis(2500)).await;
    assert_eq!(
        rig.state().lease(first).unwrap().state,
        LeaseState::Running,
        "not replaced before the timeout"
    );

    rig.clock_to(START + timeout + Duration::from_secs(1)).await;
    rig.until("the task is reported", |p| {
        (!matches!(
            p.task(task)?.state,
            TaskState::Pending(_) | TaskState::InProgress(_)
        ))
        .then_some(())
    })
    .await;
    let leases = rig.leases_since(lead, first);
    assert!(
        matches!(leases[0].state, LeaseState::Failed(Failure::Stalled { .. })),
        "{:?}",
        leases[0].state
    );
    let (cause, _) = takeover_of(&leases[1].grant.why);
    assert!(matches!(
        cause,
        HandoffCause::Takeover(TakeoverCause::Failed(Failure::Stalled { .. }))
    ));
    assert_eq!(rig.provider(leases[1].lease), DEAR);
    rig.finish().await;
}
