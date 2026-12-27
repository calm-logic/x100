mod common;

use std::time::Duration;

use common::*;
use x100_core::agent::{AgentEvent, AgentState};
use x100_core::event::ProjectEvent;
use x100_core::fold::ProjectState;
use x100_core::id::{AgentId, RunId, TaskId};
use x100_core::inbox::InboxItem;
use x100_core::message::Route;
use x100_core::run::RunPurpose;
use x100_core::stuck::StuckWork;
use x100_core::task::TaskState;
use x100_core::thread::ItemBody;

const MINUTE: Duration = Duration::from_secs(60);

const SCRIPT: &str = r#"
[harness]
name = "fake-idle-child"

[[model]]
model = "fake-one"
context_window = 200000
cache_lifetime_secs = 604800
efforts = ["low", "medium", "high", "max"]
price = { input = 1.0, output = 5.0 }

[[turn]]
when = { start_pack_contains = "PURPOSE: review\n", input_contains = "First try." }
steps = [{ call = { review = { task = "{{input:Report on}}", verdict = { send_back = { note = "Add the tests." } } } } }]

[[turn]]
when = { start_pack_contains = "PURPOSE: review\n" }
repeat = true
steps = [{ call = { review = { task = "{{input:Report on}}", verdict = "accept" } } }]

[[turn]]
when = { start_pack_contains = "NAME: Lead\n", input_contains = "Fix the button" }
steps = [
  { call = { delegate = { name = "Dev", task = { new = { title = "First", ask = "Fix it.", attachments = [], parent = "{{input:Current task}}" } }, effort = "low" } } },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "With Dev.", done = 10 } } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Lead\n", input_contains = "Replace it by message" }
steps = [
  { call = { task = { cancel = { task = "{{input:First}}", reason = "By mistake." } } } },
  { call = { task = { raise = { title = "Second", ask = "Fix it again.", attachments = [], parent = "{{input:Parent}}" } } } },
  { call = { message = { to = { agent = "{{input:Dev}}" }, body = "Do the second part.", attachments = [] } } },
  { call = { wait = { task = "{{input:Parent}}", progress = { note = "Dev does it.", done = 20 } } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Lead\n", input_contains = "Replace it quietly" }
steps = [
  { call = { task = { cancel = { task = "{{input:First}}", reason = "By mistake." } } } },
  { call = { task = { raise = { title = "Second", ask = "Fix it again.", attachments = [], parent = "{{input:Parent}}" } } } },
  { call = { message = { to = { agent = "{{input:Dev}}" }, body = "Do the second part. No reply needed.", attachments = [] } } },
  { call = { wait = { task = "{{input:Parent}}", progress = { note = "Dev does it.", done = 20 } } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Lead\n", input_contains = "Reuse Dev" }
steps = [
  { call = { delegate = { reuse = "{{input:Run}}", task = { new = { title = "Third", ask = "Fix it.", attachments = [], parent = "{{input:Parent}}" } }, effort = "low" } } },
  { call = { wait = { task = "{{input:Parent}}", progress = { note = "Dev again.", done = 30 } } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Lead\n", input_contains = "Plan alone" }
steps = [
  { call = { task = { raise = { title = "Planned", ask = "For later.", attachments = [], parent = "{{input:Current task}}" } } } },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "Waiting.", done = 10 } } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Lead\n", input_contains = "Plan with help" }
steps = [
  { call = { task = { raise = { title = "Planned", ask = "For later.", attachments = [], parent = "{{input:Current task}}" } } } },
  { call = { delegate = { name = "Dev", task = { new = { title = "Held", ask = "Hold.", attachments = [], parent = "{{input:Current task}}" } }, effort = "low" } } },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "Waiting.", done = 10 } } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Lead\n" }
repeat = true
steps = [{ call = { wait = { task = "{{input:Current task}}", progress = { note = "Heard.", done = 40 } } } }]

[[turn]]
when = { start_pack_contains = "NAME: Dev\n", input_contains = "Do the second part" }
steps = [{ text = "The button is blue now." }]

[[turn]]
when = { start_pack_contains = "NAME: Dev\n", input_contains = "A task for you: First" }
steps = [{ call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "First try." } } }]

[[turn]]
when = { start_pack_contains = "NAME: Dev\n", input_contains = "Add the tests." }
steps = [{ call = { wait = { task = "{{input:Task}}", progress = { note = "Adding them.", done = 50 } } } }]

[[turn]]
when = { start_pack_contains = "NAME: Dev\n", input_contains = "A task for you: Held" }
steps = [{ call = { wait = { task = "{{input:Task}}", progress = { note = "Holding.", done = 50 } } } }]

[[turn]]
when = { start_pack_contains = "NAME: Dev\n", input_contains = "A task for you: Third" }
steps = [{ call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Third is in." } } }]

[[turn]]
when = { start_pack_contains = "NAME: Dev\n" }
repeat = true
steps = [{ text = "Noted." }]
"#;

fn titled(s: &ProjectState, title: &str) -> Option<TaskId> {
    s.tasks().find(|t| t.task.title == title).map(|t| t.task.id)
}

fn run_of(s: &ProjectState, title: &str) -> RunId {
    let task = titled(s, title);
    s.runs()
        .find(|r| r.run.task == task && r.run.purpose == RunPurpose::Work)
        .expect(title)
        .run
        .id
}

fn from_dev(s: &ProjectState, dev: AgentId) -> Vec<String> {
    s.messages()
        .filter(|m| matches!(m.message.route, Route::Between { from, .. } if from == dev))
        .map(|m| m.message.body.clone())
        .collect()
}

fn told_of_open_work(w: &World) -> Vec<Vec<TaskId>> {
    w.log()
        .iter()
        .filter_map(|e| match &e.event {
            ProjectEvent::Agent {
                agent,
                event:
                    AgentEvent::Delivered {
                        what: InboxItem::Stuck { work, .. },
                        ..
                    },
            } if *agent == w.lead => Some(work.clone()),
            _ => None,
        })
        .flatten()
        .filter_map(|work| match work {
            StuckWork::Open { tasks, .. } => Some(tasks),
            _ => None,
        })
        .collect()
}

async fn waiting(w: &World, title: &str) {
    w.until("the lead waits", |s| {
        titled(s, title).is_some() && !s.agent(w.lead).unwrap().waits.is_empty()
    })
    .await;
    w.settle().await;
}

async fn told_by_message(ask: &str) -> (World, TaskId, AgentId) {
    let w = World::new(Setup::new(SCRIPT)).await;
    let parent = w.send("Fix the button").await;
    w.until("Dev has the task again and waits on it", |s| {
        s.agents()
            .any(|a| a.name == "Dev" && !a.waits.is_empty() && !a.open_tasks.is_empty())
    })
    .await;
    w.settle().await;
    let s = w.state();
    let first = titled(&s, "First").unwrap();
    let dev = agent(&s, "Dev");
    assert!(s.run(run_of(&s, "First")).unwrap().is_open());
    w.say(&format!(
        "{ask}\nFirst: {first}\nParent: {parent}\nDev: {dev}"
    ))
    .await;
    w.until("Dev is idle with its task cancelled", |s| {
        matches!(s.task(first).unwrap().state, TaskState::Cancelled(..))
            && titled(s, "Second").is_some()
            && s.agent(dev).unwrap().state == AgentState::Idle
            && !s.agent(dev).unwrap().inbox.has_waking_item()
    })
    .await;
    w.settle().await;
    (w, parent, dev)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_lead_hears_from_an_agent_that_did_what_its_message_asked_and_had_no_task_to_report() {
    let (w, _, dev) = told_by_message("Replace it by message").await;
    assert_eq!(from_dev(&w.state(), dev), ["The button is blue now."]);
    let read = w.store.threads.read_agent(w.lead, None, 1000).unwrap();
    assert!(
        read.iter().any(|(_, e)| matches!(
            &e.body, ItemBody::Input { text, .. } if text.contains("The button is blue now.")
        )),
        "the lead was woken with it\n{}",
        w.summary()
    );
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_message_that_needs_no_reply_gets_none() {
    let (w, _, dev) = told_by_message("Replace it quietly").await;
    assert_eq!(from_dev(&w.state(), dev), Vec::<String>::new());
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_agent_whose_task_was_cancelled_is_reused_once_it_is_idle() {
    let (w, parent, dev) = told_by_message("Replace it by message").await;
    let first = run_of(&w.state(), "First");
    assert!(
        w.state()
            .runs()
            .any(|r| r.run.agent == dev && r.run.task.is_none() && r.is_open()),
        "Dev read the message in a run on no task"
    );
    w.say(&format!("Reuse Dev\nRun: {first}\nParent: {parent}"))
        .await;
    w.until("Dev's third task is done", |s| {
        titled(s, "Third").is_some_and(|t| matches!(s.task(t).unwrap().state, TaskState::Done(..)))
    })
    .await;
    let s = w.state();
    let third = s.run(run_of(&s, "Third")).unwrap();
    assert_eq!(third.run.agent, dev);
    assert_eq!(third.run.continues, Some(first));
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_lead_that_waits_with_only_planned_work_below_it_is_told_in_minutes() {
    let w = World::new(Setup::new(SCRIPT)).await;
    w.send("Plan alone").await;
    waiting(&w, "Planned").await;
    w.clock_to(START + 9 * MINUTE).await;
    w.settle().await;
    assert_eq!(told_of_open_work(&w), Vec::<Vec<TaskId>>::new());
    w.clock_to(START + 11 * MINUTE).await;
    w.settle().await;
    let planned = titled(&w.state(), "Planned").unwrap();
    assert_eq!(told_of_open_work(&w), [vec![planned]]);
    w.clock_to(START + 60 * MINUTE).await;
    w.settle().await;
    assert_eq!(told_of_open_work(&w).len(), 1, "it is not told each time");
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_lead_that_waits_for_a_working_child_is_not_told_of_planned_work() {
    let w = World::new(Setup::new(SCRIPT)).await;
    w.send("Plan with help").await;
    waiting(&w, "Held").await;
    w.clock_to(START + 60 * MINUTE).await;
    w.settle().await;
    assert_eq!(told_of_open_work(&w), Vec::<Vec<TaskId>>::new());
    w.finish().await;
}
