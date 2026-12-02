//! A completed report waits for the work delegated under the task. The chief that reports the
//! builder's task while its lead's task is still in progress is refused, told which task is out,
//! with whom, and what to do; once the lead reports and the chief accepts, the same report goes
//! through and the work is on main. A failed report goes through with work still out, so an agent
//! can always give up. In-process, on the fake harness and the fake clock.

mod common;

use common::*;
use x100_core::action::{ActionState, Request};
use x100_core::event::ProjectEvent;
use x100_core::id::AgentId;
use x100_core::task::{Outcome, TaskState};
use x100_core::tool::ToolCall;

const SCRIPT: &str = r#"
[harness]
name = "fake-open-below"

[[model]]
model = "fake-one"
context_window = 200000
cache_lifetime_secs = 604800
efforts = ["low", "medium", "high", "max"]
price = { input = 1.0, output = 5.0 }

# The chief hands the page to a lead and reports the builder's task at once, as if it were done.
[[turn]]
when = { start_pack_contains = "ROLE: Chief\n", input_contains = "Make the page" }
steps = [
  { call = { form_team = { leads = [{ role = "Tech", charter = "Tech.", effort = { min = "low", max = "high" }, budget = 5000000 }] } }, save = "team" },
  { call = { delegate = { to = { child = "{{team.Tech}}" }, task = { new = { title = "Build the page", ask = "One page.", attachments = [] } }, effort = "low" } }, save = "page" },
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "The page is made." } } },
  { call = { wait = { on = { report = "{{page.task}}" }, task = "{{input:Current task}}", progress = { note = "The page is with Tech.", done = 20 } } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Tech\n", input_contains = "A task for you: Build the page" }
steps = [
  { write = "page.html", content = "<h1>Page</h1>" },
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "The page is built.", no_evidence = "This test has no browser." } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Chief\n", input_contains = "The page is built." }
steps = [
  { call = { review = { task = "{{input:Report on}}", verdict = "accept" } } },
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "The page is made." } } },
]

# The chief hands the list to a lead and gives up on the builder's task with the lead's still out.
[[turn]]
when = { start_pack_contains = "ROLE: Chief\n", input_contains = "Make the list" }
steps = [
  { call = { form_team = { leads = [{ role = "Tech", charter = "Tech.", effort = { min = "low", max = "high" }, budget = 5000000 }] } }, save = "team" },
  { call = { delegate = { to = { child = "{{team.Tech}}" }, task = { new = { title = "Build the list", ask = "One list.", attachments = [] } }, effort = "low" } } },
  { call = { report = { task = "{{input:Current task}}", outcome = { failed = { reason = "The builder's list cannot be made here." } }, summary = "Gave up on the list." } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Tech\n", input_contains = "A task for you: Build the list" }
steps = [
  { call = { report = { task = "{{input:Task}}", outcome = { failed = { reason = "Nothing to build." } }, summary = "No list." } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Chief\n", input_contains = "No list." }
steps = [
  { call = { review = { task = "{{input:Report on}}", verdict = { discard = { reason = "The builder's task was given up." } } } } },
]
"#;

/// Why each of `agent`'s `report` calls was refused, in the order it made them; `None` for one
/// carried out.
fn reports(w: &World, agent: AgentId) -> Vec<Option<String>> {
    let s = w.state();
    w.log()
        .into_iter()
        .filter_map(|e| match e.event {
            ProjectEvent::ActionProposed(a)
                if a.agent == agent
                    && matches!(
                        a.request,
                        Request::Tool {
                            call: ToolCall::Report { .. },
                            ..
                        }
                    ) =>
            {
                Some(a)
            }
            _ => None,
        })
        .map(|a| s.action(a.id).unwrap().error.clone())
        .collect()
}

/// Waits until the chief's first `report` is carried out or refused.
async fn first_report_ruled(w: &World) {
    w.until("the chief's first report is ruled on", |s| {
        let Some(chief) = s.project().map(|p| p.ceo) else {
            return false;
        };
        s.actions().any(|a| {
            a.action.agent == chief
                && matches!(
                    a.action.request,
                    Request::Tool {
                        call: ToolCall::Report { .. },
                        ..
                    }
                )
                && matches!(a.state, ActionState::CarriedOut | ActionState::Failed)
        })
    })
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_completed_report_waits_for_the_work_delegated_under_it() {
    let w = World::new(Setup::new(SCRIPT)).await;
    let brief = w.send("Make the page").await;
    first_report_ruled(&w).await;
    let s = w.state();
    let chief = s.project().unwrap().ceo;
    let tech = agent(&s, "Tech");
    let page = s
        .tasks()
        .find(|t| t.task.title == "Build the page")
        .expect("the lead's task")
        .task
        .id;
    let number = s.task(page).unwrap().seq + 1;
    let refused = reports(&w, chief)[0]
        .clone()
        .expect("the report with the lead's task out is refused");
    for words in [
        "still has work delegated under it that is not in".to_owned(),
        format!("T-{number:03} {page} (Build the page), Pending with {tech} (Tech)"),
        format!("wait on its report with `wait` on `report` = {page}"),
        "If the task cannot be done, report it failed.".to_owned(),
    ] {
        assert!(refused.contains(&words), "{words:?} is not in: {refused}");
    }

    w.settle().await;
    let s = w.state();
    assert_eq!(
        reports(&w, chief),
        [Some(refused), None],
        "after the lead reports and the chief accepts, the same report goes through"
    );
    assert!(matches!(s.task(page).unwrap().state, TaskState::Done(..)));
    assert!(matches!(s.task(brief).unwrap().state, TaskState::Done(..)));
    assert_eq!(
        read(&w.project_dir().join("page.html")).as_deref(),
        Some("<h1>Page</h1>"),
        "the lead's work is on main"
    );
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_failed_report_goes_through_with_work_still_out() {
    let w = World::new(Setup::new(SCRIPT)).await;
    let brief = w.send("Make the list").await;
    first_report_ruled(&w).await;
    let s = w.state();
    let chief = s.project().unwrap().ceo;
    let list = s
        .tasks()
        .find(|t| t.task.title == "Build the list")
        .expect("the lead's task")
        .task
        .id;
    assert_eq!(
        reports(&w, chief),
        [None],
        "the failed report is carried out"
    );
    let TaskState::InReview(_, report, _) = &s.task(brief).unwrap().state else {
        panic!(
            "the builder's task is in review: {:?}",
            s.task(brief).unwrap().state
        );
    };
    assert!(matches!(report.outcome, Outcome::Failed(_)));
    assert!(
        matches!(
            s.task(list).unwrap().state,
            TaskState::Pending(..) | TaskState::InProgress(..) | TaskState::InReview(..)
        ),
        "the lead's task was still out when the chief gave up"
    );
    w.settle().await;
    w.finish().await;
}
