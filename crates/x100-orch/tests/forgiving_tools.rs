//! Brief F through the desk, on the fake harness and the real store: a retry of a report repeats
//! nothing and a different one is refused, and a `wait` that observes what has happened already
//! is answered at once by a harness that holds calls, not held for the inbox.

mod common;

use common::*;
use x100_core::agent::AgentEvent;
use x100_core::event::ProjectEvent;
use x100_core::inbox::InboxItem;
use x100_core::party::Party;
use x100_core::task::TaskEvent;

const SCRIPT: &str = r#"
[harness]
name = "fake-forgiving"
supports = { holds_calls = true }

[[model]]
model = "fake-one"
context_window = 200000
cache_lifetime_secs = 604800
efforts = ["low", "medium", "high", "max"]
price = { input = 1.0, output = 5.0 }

# The chief gives Tech a task and waits.
[[turn]]
when = { start_pack_contains = "ROLE: Chief\n", input_contains = "Retry it" }
steps = [
  { call = { form_team = { leads = [{ role = "Tech", charter = "Runs the code.", effort = { min = "low", max = "high" }, budget = 10000000 }] } }, save = "team" },
  { call = { delegate = { to = { child = "{{team.Tech}}" }, task = { new = { title = "Report twice", ask = "Report.", attachments = [] } }, effort = "medium" } } },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "Tech reports.", done = 10 } } } },
]

# Tech reports with evidence, and then says it again as a retry and three different ways.
[[turn]]
when = { start_pack_contains = "ROLE: Tech\n", input_contains = "A task for you: Report twice" }
steps = [
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Built.", evidence = [{ kind = { command_log = { command = "cargo test", exit_code = 0 } }, summary = "Tests pass." }] } } },
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Built.", evidence = [{ kind = { command_log = { command = "cargo test", exit_code = 0 } }, summary = "Tests pass." }] } } },
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Built.", evidence = [{ kind = { command_log = { command = "cargo test", exit_code = 0 } }, summary = "Tests pass, corrected." }] } } },
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Built.", no_evidence = "A new reason.", evidence = [{ kind = { command_log = { command = "cargo test", exit_code = 0 } }, summary = "Tests pass." }] } } },
  { call = { comment = { on = "{{input:Task}}", body = "Built.", request_review = true, evidence = [{ kind = { command_log = { command = "cargo test", exit_code = 0 } }, summary = "Tests pass." }] } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Chief\n", input_contains = "Observe now" }
steps = [
  { call = { schedule = { when = { once = { at = 1794391200000 } }, does = { wake = { agent = "{{pack:Your id}}", note = "Far." } } } }, save = "j" },
  { call = { cancel_job = { job = "{{j.job}}" } } },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "Looking.", done = 10 }, observe = { job = "{{j.job}}" } } } },
  { call = { message = { to = "builder", body = "AFTER OBSERVE", attachments = [] } } },
]

[[turn]]
repeat = true
steps = [{ text = "Noted." }]
"#;

#[tokio::test(flavor = "multi_thread")]
async fn a_retry_of_a_report_repeats_nothing_and_a_different_one_is_refused() {
    let w = World::new(Setup::new(SCRIPT)).await;
    w.send("Retry it").await;
    w.until("the report is in", |s| {
        s.tasks()
            .any(|t| t.task.title == "Report twice" && t.state.review().is_some())
    })
    .await;
    w.settle().await;
    let log = w.log();
    let tech = agent(&w.state(), "Tech");
    let task = w
        .state()
        .tasks()
        .find(|t| t.task.title == "Report twice")
        .unwrap()
        .task
        .id;
    let of = |f: &dyn Fn(&ProjectEvent) -> bool| log.iter().filter(|e| f(&e.event)).count();
    assert_eq!(
        of(&|e| matches!(
            e,
            ProjectEvent::Task { task: t, event: TaskEvent::Reported(_) } if *t == task
        )),
        1,
        "reported once"
    );
    assert_eq!(
        of(&|e| matches!(e, ProjectEvent::EvidenceRecorded(_))),
        1,
        "the evidence was attached once, and the corrected evidence did not replace it"
    );
    assert_eq!(
        of(&|e| matches!(e, ProjectEvent::Commented(c) if c.by == Party::Agent(tech))),
        1,
        "one comment: the report's"
    );
    assert_eq!(
        of(&|e| matches!(
            e,
            ProjectEvent::Agent {
                event: AgentEvent::Delivered {
                    what: InboxItem::Report { task: t },
                    ..
                },
                ..
            } if *t == task
        )),
        1,
        "the delegator is told once"
    );
    // Of Tech's five calls, the first and the identical retry went through, and the three that
    // differ were refused: none is recorded as carried out beyond the first two.
    let state = w.state();
    let mut states: Vec<String> = state
        .actions()
        .filter(|r| r.action.agent == tech)
        .filter(|r| {
            matches!(&r.action.request, x100_core::action::Request::Tool { call, .. }
                if matches!(call, x100_core::tool::ToolCall::Report { .. } | x100_core::tool::ToolCall::Comment { .. }))
        })
        .map(|r| format!("{:?}", r.state))
        .collect();
    states.sort();
    assert_eq!(states.len(), 5, "{states:?}");
    assert_eq!(
        states.iter().filter(|s| *s == "CarriedOut").count(),
        2,
        "the report and its identical retry: {states:?}"
    );
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_wait_that_observes_what_has_happened_is_answered_at_once_by_a_harness_that_holds_calls()
{
    let mut setup = Setup::new(SCRIPT);
    setup.serial = false;
    let w = World::new(setup).await;
    w.send("Observe now").await;
    // The clock does not move: held for the inbox, the call would sit until it did.
    w.until("the turn went on past its wait", |s| {
        s.messages().any(|m| m.message.body == "AFTER OBSERVE")
    })
    .await;
    w.finish().await;
}
