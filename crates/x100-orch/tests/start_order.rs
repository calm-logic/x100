//! Agents queued behind one window start in priority order when it resets, even when the clock
//! passes the reset while the turn loop is judging them. Seen on the builder's host at load 30:
//! `route::decide` read the clock afresh for each agent of a pass, so Urgent, judged just before
//! the clock reached the window's reset, found it 96% used, and Normal, judged just after, found
//! it empty and started first.

mod common;

use std::sync::{Arc, Mutex};

use common::*;
use x100_core::agent::{AgentState, Waiting};
use x100_core::capacity::Account;
use x100_core::driver::DriverEvent;
use x100_core::event::ProjectEvent;
use x100_core::fold::ProjectState;
use x100_core::task::TaskState;

const TITLES: [&str; 3] = ["w-later", "w-urgent", "w-normal"];

/// The scenario of x100d's capacity test: one worker in flight reports the account's 5-hour
/// window at 96% for an hour, and three workers delegated after it are queued.
const SCRIPT: &str = r#"
[harness]
name = "fake-subscription"

[[model]]
model = "fake-sub"
context_window = 200000
efforts = ["low", "medium", "high"]
price = { input = 1.0, output = 5.0 }

[[turn]]
when = { start_pack_contains = "ROLE: Chief\n", input_contains = "Start: " }
steps = [
  { call = { form_team = { leads = [{ role = "Dev", charter = "Does the work.", effort = { min = "low", max = "high" }, budget = 5000000 }] } }, save = "team" },
  { call = { delegate = { to = { child = "{{team.Dev}}" }, task = { new = { title = "plan", ask = "Hand out the work.", attachments = [] } }, effort = "low" } } },
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "Handed to Dev." } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Chief\n", input_contains = "Report on: " }
repeat = true
steps = [{ call = { review = { task = "{{input:Report on}}", verdict = "accept" } } }]

[[turn]]
when = { start_pack_contains = "ROLE: Chief\n" }
repeat = true
steps = [{ text = "Noted." }]

[[turn]]
when = { start_pack_contains = "ROLE: Dev\n", input_contains = "Hand out the work." }
steps = [
  { call = { delegate = { to = { new_worker = { role = "Long", charter = "Builds." } }, task = { new = { title = "long-one", ask = "Build it.", attachments = [] } }, effort = "low" } } },
  { call = { delegate = { to = { new_worker = { role = "Later", charter = "Builds." } }, task = { new = { title = "w-later", ask = "Build it.", attachments = [] } }, effort = "low", priority = "later" } } },
  { call = { delegate = { to = { new_worker = { role = "Urgent", charter = "Builds." } }, task = { new = { title = "w-urgent", ask = "Build it.", attachments = [] } }, effort = "low", priority = "urgent" } } },
  { call = { delegate = { to = { new_worker = { role = "Normal", charter = "Builds." } }, task = { new = { title = "w-normal", ask = "Build it.", attachments = [] } }, effort = "low" } } },
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Handed out." } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Dev\n", input_contains = "Report on: " }
repeat = true
steps = [{ call = { review = { task = "{{input:Report on}}", verdict = "accept" } } }]

[[turn]]
when = { start_pack_contains = "ROLE: Dev\n" }
repeat = true
steps = [{ text = "Noted." }]

[[turn]]
when = { input_contains = "long-one" }
steps = [
  { windows = [{ name = "5-hour", used = 96, resets_in_secs = 3600 }, { name = "7-day", used = 41, resets_in_secs = 360000 }] },
  { call = { update_task = { task = "{{input:Task}}", progress = { note = "Half built.", done = 50 } } } },
]

[[turn]]
when = { input_contains = "neither reported nor waited on" }
repeat = true
steps = [{ call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Built." } } }]

[[turn]]
when = { input_contains = "w-" }
repeat = true
steps = [{ call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Built." } } }]
"#;

fn queued(s: &ProjectState) -> bool {
    TITLES.iter().all(|title| {
        let Some(t) = s.tasks().find(|t| t.task.title == *title) else {
            return false;
        };
        let Some(a) = t.state.assignment().and_then(|a| s.agent(a.assignee)) else {
            return false;
        };
        matches!(a.state, AgentState::Waiting(Waiting::ForDriver(_)))
    })
}

fn all_handled(s: &ProjectState) -> bool {
    TITLES.iter().all(|title| {
        s.tasks().any(|t| {
            t.task.title == *title
                && matches!(t.state, TaskState::InReview(..) | TaskState::Done(..))
        })
    })
}

/// The workers' titles in the order their first turns began in the log.
fn started(w: &World) -> Vec<String> {
    let s = w.state();
    let mut seen = Vec::new();
    for e in w.log() {
        let ProjectEvent::Driver {
            driver,
            event: DriverEvent::TurnStarted { .. },
        } = &e.event
        else {
            continue;
        };
        let Some(agent) = s.driver(*driver).map(|d| d.driver.agent) else {
            continue;
        };
        let title = s
            .tasks()
            .find(|t| {
                t.state
                    .assignment()
                    .is_some_and(|a| a.assignee == agent && TITLES.contains(&t.task.title.as_str()))
            })
            .map(|t| t.task.title.clone());
        if let Some(title) = title
            && !seen.contains(&title)
        {
            seen.push(title);
        }
    }
    seen
}

#[tokio::test(flavor = "multi_thread")]
async fn queued_agents_start_in_priority_order_though_the_clock_passes_the_reset_mid_pass() {
    let w = World::new(Setup::new(SCRIPT)).await;
    w.send("Start: go").await;
    w.until("the three workers are queued behind the window", queued)
        .await;
    w.settle().await;
    let account = Account::Harness(w.harnesses[0]);
    let resets = START + HOUR;
    let reported = w.daemon.with_state(|d| {
        d.windows(&account)
            .iter()
            .find(|k| k.window.name == "5-hour")
            .map(|k| (k.window.used.value(), k.window.resets_at))
    });
    assert_eq!(reported, Some((96, Some(resets))));
    assert!(started(&w).is_empty(), "nothing of theirs started yet");

    // The next pass judges Urgent first. As the router asks for the machine's room for it, the
    // clock reaches the reset, before the daemon's job for it has fired, so Normal and Later are
    // judged after the clock passed it.
    let (reached, was_reached) = tokio::sync::oneshot::channel();
    let reached = Arc::new(Mutex::new(Some(reached)));
    let clock = w.clock.clone();
    *w.on_room.lock().unwrap() = Some(Box::new(move || {
        clock.set(resets).expect("the clock moves on");
        if let Some(tx) = reached.lock().unwrap().take() {
            let _ = tx.send(());
        }
    }));
    w.orch.reconsider();
    tokio::time::timeout(WAIT, was_reached)
        .await
        .expect("a pass judged an agent")
        .unwrap();

    // The job for the reset fires as it would, and the queue drains.
    w.clock_to(resets).await;
    w.until("every queued task is reported", all_handled).await;
    w.settle().await;
    assert_eq!(started(&w), ["w-urgent", "w-normal", "w-later"]);
}
