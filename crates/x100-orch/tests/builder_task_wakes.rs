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

async fn create(w: &World, title: &str) -> TaskId {
    let issue = serde_json::from_value(
        json!({"request_id": title, "title": title, "assignee": "unassigned"}),
    )
    .unwrap();
    w.orch.create_issue(w.project, issue).await.unwrap().task
}

async fn idle(w: &World, what: &str) {
    w.until(what, |s| s.agent(w.lead).unwrap().state == AgentState::Idle)
        .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_builders_task_wakes_an_idle_lead_and_an_edit_or_a_task_raised_mid_turn_starts_none() {
    let w = World::new(Setup::new(SCRIPT)).await;
    assert_eq!(w.state().agent(w.lead).unwrap().state, AgentState::Planned);

    let login = create(&w, "Fix the login").await;
    let told = notice_of(&w, login);
    w.until("the idle lead takes up the builder's task", |s| {
        let lead = s.agent(w.lead).unwrap();
        !lead.inbox.waiting().any(|i| i == told) && lead.state == AgentState::Idle
    })
    .await;
    assert_eq!(lead_turns(&w), vec![vec![told]], "one turn, for the task");

    let patch = serde_json::from_value(json!({"task": login, "ask": "Both browsers."})).unwrap();
    w.orch.update_issue(w.project, patch).await.unwrap();
    let edit = edit_of(&w, login);

    w.say("Busy work").await;
    w.until("the lead is at work", |s| {
        s.agent(w.lead).unwrap().state == AgentState::Working
    })
    .await;
    let signup = create(&w, "Fix the signup").await;
    let mid_turn = notice_of(&w, signup);
    idle(&w, "the lead is idle after its busy turn").await;
    let turns = lead_turns(&w);
    assert_eq!(
        turns.len(),
        2,
        "the edit and the task raised mid-turn start no turn: {turns:?}"
    );
    assert!(
        turns[1].contains(&edit),
        "the edit joins the next turn: {turns:?}"
    );
    assert!(
        !turns[1].contains(&mid_turn),
        "raised after the turn began: {turns:?}"
    );

    w.say("Anything new?").await;
    w.until("the lead reads what waited", |s| {
        !s.agent(w.lead)
            .unwrap()
            .inbox
            .waiting()
            .any(|i| i == mid_turn)
    })
    .await;
    idle(&w, "the lead is idle again").await;
    let turns = lead_turns(&w);
    assert_eq!(turns.len(), 3, "{turns:?}");
    assert!(turns[2].contains(&mid_turn), "{turns:?}");
    w.finish().await;
}
