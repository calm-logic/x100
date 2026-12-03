//! Direct issue edits reach the next turn and keep person assignments out of delegation.

mod common;
use common::*;
use serde_json::json;
use x100_core::event::{Envelope, ProjectEvent, Seq};
use x100_core::inbox::InboxItem;
use x100_core::party::Actor;
use x100_core::task::TaskState;
use x100_core::transcript::Item;

const SCRIPT: &str = r#"
[harness]
name = "fake-issues"

[[model]]
model = "fake-one"
context_window = 200000
cache_lifetime_secs = 604800
efforts = ["low", "medium", "high", "max"]
price = { input = 1.0, output = 5.0 }

[[turn]]
when = { input_contains = "Prepare for incoming issues" }
steps = [
  { call = { form_team = { leads = [{ role = "Tech", charter = "Builds it.", effort = { min = "low", max = "high" }, budget = 5000000 }] } } },
  { sleep_ms = 1800 },
  { call = { message = { to = "builder",body = "Ready.",attachments = [] } } }
]

[[turn]]
when = { input_contains = "Dispatch these issues" }
steps = [
  { call = { delegate = { to = { child = "{{input:Lead}}" }, task = { raised = "{{input:Person}}" }, effort = "low" } } },
  { call = { delegate = { to = { child = "{{input:Lead}}" }, task = { raised = "{{input:Open}}" }, effort = "low" } } },
  { call = { message = { to = "builder",body = "Sent to Tech.",attachments = [] } } }
]

[[turn]]
when = { input_contains = "A task for you: Open issue" }
steps = [
  { call = { start_task = { task = "{{input:Task}}" } } },
  { sleep_ms = 1500 },
  { call = { update_task = { task = "{{input:Task}}",progress = {note = "Reading instructions."} } } },
  { call = { wait = { task = "{{input:Task}}",progress = {note = "Waiting for feedback."} } } }
]

[[turn]]
repeat = true
steps = [{text = "Noted."}]
"#;

#[tokio::test(flavor = "multi_thread")]
async fn a_chief_reads_mid_turn_creations_and_delegates_only_the_unassigned_issue() {
    let w = World::new(Setup::new(SCRIPT)).await;
    w.say("Prepare for incoming issues").await;
    w.until("chief forms the team", |s| {
        s.agents().any(|a| a.role == "Tech")
    })
    .await;
    let tech = w.agent("Tech");
    let new = |title: &str, assigned: &str| {
        serde_json::from_value(json!({"request_id":title,"title":title,"assignee":assigned}))
            .unwrap()
    };
    let person = w
        .orch
        .create_issue(w.project, new("Manual issue", "builder"))
        .await
        .unwrap()
        .task;
    let open = w
        .orch
        .create_issue(w.project, new("Open issue", "unassigned"))
        .await
        .unwrap()
        .task;
    let state = w.state();
    let chief = state.agent(w.ceo).unwrap();
    for id in [person, open] {
        assert!(chief.inbox.waiting().any(
            |item| matches!(chief.items.get(&item),Some(InboxItem::Raised{task}) if *task==id)
        ));
    }
    w.say(&format!(
        "Dispatch these issues\nLead: {tech}\nPerson: {person}\nOpen: {open}"
    ))
    .await;
    w.until(
        "Tech starts the issue",
        |s| matches!(&s.task(open).unwrap().state,TaskState::InProgress(a) if a.assignee==tech),
    )
    .await;
    assert!(matches!(
        w.state().task(person).unwrap().state,
        TaskState::Open
    ));
    let refused=w.store.transcripts.read(w.ceo,None,1000).unwrap().into_iter().any(|(_,e)|matches!(e.item,Item::ToolResult{is_error:true,output,..} if output.contains("assigned to the builder")));
    assert!(refused);
    let patch =
        serde_json::from_value(json!({"task":open,"ask":"Review the updated requirement."}))
            .unwrap();
    w.orch.update_issue(w.project, patch).await.unwrap();
    let state = w.state();

    assert!(state.task(open).unwrap().thread.iter().any(|e| {
        e.comment()
            .is_some_and(|c| c.body.contains("updated requirement"))
    }));
    assert!(w.log().iter().any(|e|matches!(e.event,ProjectEvent::BuilderNotice{agent,what:InboxItem::Comment{on:x100_core::comment::Target::Task(t),..},..} if agent==tech && t==open)));
    let forged = Envelope {
        seq: Seq(state.seq().unwrap().0 + 1),
        at: w.log().last().unwrap().at,
        by: Actor::Agent(w.ceo),
        event: ProjectEvent::BuilderTaskEdited {
            task: person,
            request_id: None,
            fields: Default::default(),
        },
    };
    assert!(
        state
            .clone()
            .admit(&forged)
            .unwrap_err()
            .to_string()
            .contains("only the builder")
    );
    w.finish().await;
}
