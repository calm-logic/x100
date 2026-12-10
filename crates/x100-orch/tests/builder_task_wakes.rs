mod common;
use common::*;
use serde_json::json;
use x100_core::agent::AgentState;
use x100_core::event::ProjectEvent;
use x100_core::id::{InboxItemId, TaskId};
use x100_core::inbox::InboxItem;
use x100_core::run::LeaseEvent;

const SCRIPT: &str = r#"
[harness]
name = "fake-builder-task-wakes"

[[model]]
model = "fake-one"
context_window = 200000
cache_lifetime_secs = 604800
efforts = ["low", "medium", "high", "max"]
price = { input = 1.0, output = 5.0 }

[[turn]]
when = { input_contains = "Busy work" }
steps = [
  { sleep_ms = 1500 },
  { call = { post = { to = "lead", text = "Busy.", attachments = [] } } },
]

[[turn]]
when = { input_contains = "Anything new?" }
steps = [{ call = { post = { to = "lead", text = "Two tasks.", attachments = [] } } }]

[[turn]]
when = { input_contains = "A task was raised for you to hand out: Ship the login" }
steps = [
  { call = { delegate = { name = "Worker", task = { new = { title = "Do the login", ask = "Build it.", attachments = [] } }, effort = "low" } } },
  { call = { wait = { task = "{{input:Task}}", progress = { note = "With Worker.", done = 10 } } } },
]

[[turn]]
when = { input_contains = "A task was raised for you to hand out: Fix the" }
repeat = true
steps = [
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "Fixed.", no_evidence = "Nothing to show." } } },
]

[[turn]]
when = { input_contains = "A task for you: Do the login" }
steps = [
  { sleep_ms = 1500 },
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Built.", no_evidence = "Nothing to show." } } },
]

[[turn]]
repeat = true
steps = [{ text = "Noted." }]
"#;

fn lead_turns(w: &World) -> Vec<Vec<InboxItemId>> {
    let s = w.state();
    w.log()
        .into_iter()
        .filter_map(|e| match e.event {
            ProjectEvent::Lease {
                lease,
                event: LeaseEvent::TurnStarted { given },
            } if s.lease(lease).is_some_and(|d| d.run.agent == w.lead) => Some(given),
            _ => None,
        })
        .collect()
}

fn notice_of(w: &World, task: TaskId) -> InboxItemId {
    let s = w.state();
    let lead = s.agent(w.lead).unwrap();
    lead.items
        .iter()
        .find_map(|(id, what)| (*what == InboxItem::Raised { task }).then_some(*id))
        .unwrap_or_else(|| panic!("the lead was told of {task}"))
}

fn edit_of(w: &World, task: TaskId) -> InboxItemId {
    let s = w.state();
    let lead = s.agent(w.lead).unwrap();
    lead.items
        .iter()
        .find_map(|(id, what)| {
            matches!(what, InboxItem::Comment { on: x100_core::comment::Target::Task(t), .. } if *t == task)
                .then_some(*id)
        })
        .unwrap_or_else(|| panic!("the lead was told of the edit to {task}"))
}

async fn create_for(w: &World, title: &str, assignee: &str) -> TaskId {
    let issue =
        serde_json::from_value(json!({"request_id": title, "title": title, "assignee": assignee}))
            .unwrap();
    w.orch.create_issue(w.project, issue).await.unwrap().task
}

async fn create(w: &World, title: &str) -> TaskId {
    create_for(w, title, "unassigned").await
}

fn taken(
    s: &x100_core::fold::ProjectState,
    lead: x100_core::id::AgentId,
    item: InboxItemId,
) -> bool {
    let lead = s.agent(lead).unwrap();
    !lead.inbox.waiting().any(|i| i == item)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_builders_task_wakes_an_idle_lead_an_edit_starts_no_turn_and_one_raised_mid_turn_is_taken_up_next()
 {
    let w = World::new(Setup::new(SCRIPT)).await;
    assert_eq!(w.state().agent(w.lead).unwrap().state, AgentState::Planned);

    let login = create(&w, "Fix the login").await;
    let told = notice_of(&w, login);
    w.until("the idle lead takes up the builder's task", |s| {
        taken(s, w.lead, told) && s.agent(w.lead).unwrap().state == AgentState::Idle
    })
    .await;
    assert_eq!(lead_turns(&w), vec![vec![told]], "one turn, for the task");

    let patch = serde_json::from_value(json!({"task": login, "ask": "Both browsers."})).unwrap();
    w.orch.update_issue(w.project, patch).await.unwrap();
    let edit = edit_of(&w, login);

    w.say("Busy work").await;
    w.until("the lead is at work on the message and the edit", |s| {
        taken(s, w.lead, edit) && s.agent(w.lead).unwrap().state == AgentState::Working
    })
    .await;
    let turns = lead_turns(&w);
    assert_eq!(
        turns.len(),
        2,
        "the edit started no turn of its own: {turns:?}"
    );
    assert!(
        turns[1].contains(&edit),
        "the edit joins the next turn: {turns:?}"
    );

    let signup = create(&w, "Fix the signup").await;
    let mid_turn = notice_of(&w, signup);
    w.until("the next turn takes up the task raised mid-turn", |s| {
        taken(s, w.lead, mid_turn) && s.agent(w.lead).unwrap().state == AgentState::Idle
    })
    .await;
    let turns = lead_turns(&w);
    assert_eq!(turns.len(), 3, "no second turn at once: {turns:?}");
    assert!(
        !turns[1].contains(&mid_turn),
        "raised after the turn began: {turns:?}"
    );
    assert_eq!(
        turns[2],
        vec![mid_turn],
        "the next turn takes it up: {turns:?}"
    );
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_task_the_builder_assigns_to_themself_starts_no_turn() {
    let w = World::new(Setup::new(SCRIPT)).await;
    let manual = create_for(&w, "Fix it by hand", "builder").await;
    let manual = notice_of(&w, manual);
    let login = create(&w, "Fix the login").await;
    let login = notice_of(&w, login);
    w.until("the lead takes up the builder's tasks", |s| {
        taken(s, w.lead, manual) && taken(s, w.lead, login)
    })
    .await;
    let turns = lead_turns(&w);
    assert_eq!(
        turns.len(),
        1,
        "only the unassigned task woke the lead: {turns:?}"
    );
    assert!(
        turns[0].contains(&manual) && turns[0].contains(&login),
        "{turns:?}"
    );
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_task_created_while_the_lead_waits_is_taken_up_when_the_wait_ends() {
    let w = World::new(Setup::new(SCRIPT)).await;
    let ship = create(&w, "Ship the login").await;
    w.until("the lead waits on its worker", |s| {
        matches!(s.agent(w.lead).unwrap().state, AgentState::Waiting(_))
    })
    .await;
    let signup = create(&w, "Fix the signup").await;
    let during = notice_of(&w, signup);
    assert!(
        !w.state().agent(w.lead).unwrap().inbox.wakes(during),
        "a waiting lead is not woken: its wait still ends on the worker's report"
    );
    w.until("the wait's end takes up the task", |s| {
        taken(s, w.lead, during)
    })
    .await;
    let s = w.state();
    let report = s
        .agent(w.lead)
        .unwrap()
        .items
        .iter()
        .find_map(|(id, what)| matches!(what, InboxItem::Reviewed { .. }).then_some(*id))
        .expect("the verdict on the worker's report reached the lead");
    let given_with_report = w.log().into_iter().any(|e| match e.event {
        ProjectEvent::Lease {
            event: LeaseEvent::ItemsGiven { given, .. } | LeaseEvent::TurnStarted { given },
            ..
        } => given.contains(&during) && given.contains(&report),
        _ => false,
    });
    assert!(
        given_with_report,
        "the task comes with the verdict that ended the wait"
    );
    assert!(s.task(ship).is_some());
    w.finish().await;
}
