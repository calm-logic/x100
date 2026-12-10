mod common;
use common::*;
use serde_json::json;
use x100_core::event::ProjectEvent;
use x100_core::inbox::InboxItem;
use x100_core::party::Actor;
use x100_core::task::TaskState;
use x100_core::thread::ItemBody;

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
  { sleep_ms = 1800 },
  { call = { post = { to = "lead", text = "Ready.",attachments = [] } } }
]

[[turn]]
when = { input_contains = "Dispatch these issues" }
steps = [
  { call = { delegate = { name = "Tech", task = { raised = "{{input:Person}}" }, effort = "low" } } },
  { call = { delegate = { name = "Tech", task = { raised = "{{input:Open}}" }, effort = "low" } } },
  { call = { post = { to = "lead", text = "Sent to Tech.",attachments = [] } } }
]

[[turn]]
when = { start_pack_contains = "NAME: Lead\n", input_contains = "A task was raised for you to hand out: Open issue" }
steps = [
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "Mine until I hand it on." } } } }
]

[[turn]]
when = { start_pack_contains = "NAME: Lead\n", input_contains = "neither reported nor waited on" }
steps = [
  { call = { wait = { task = "{{input:Task}}", progress = { note = "Mine until I hand it on." } } } }
]

[[turn]]
when = { start_pack_contains = "NAME: Tech\n", input_contains = "A task for you: Open issue" }
steps = [
  { call = { schedule = { when = { once = { at = 4102444800000 } }, does = { wake = { agent = "{{pack:Your id}}", note = "Later." } } } } },
  { sleep_ms = 1500 },
  { call = { task = { update = { task = "{{input:Task}}",progress = {note = "Reading instructions."} } } } },
  { call = { wait = { task = "{{input:Task}}",progress = {note = "Waiting for feedback."} } } }
]

[[turn]]
repeat = true
steps = [{text = "Noted."}]
"#;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_lead_reads_mid_turn_creations_and_delegates_only_the_unassigned_issue() {
    let w = World::new(Setup::new(SCRIPT)).await;
    w.say("Prepare for incoming issues").await;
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
    let project_lead = state.agent(w.lead).unwrap();
    for id in [person, open] {
        assert!(project_lead.inbox.waiting().any(
            |item| matches!(project_lead.items.get(&item),Some(InboxItem::Raised{task}) if *task==id)
        ));
    }
    w.until("the project lead starts the open issue and waits on it", |s| {
        !s.agent(w.lead).unwrap().waits.is_empty()
            && matches!(&s.task(open).unwrap().state, TaskState::InProgress(a) if a.assignee == w.lead)
    })
    .await;
    w.say(&format!(
        "Dispatch these issues\nPerson: {person}\nOpen: {open}"
    ))
    .await;
    w.until("a fresh Tech starts the issue", |s| {
        matches!(&s.task(open).unwrap().state, TaskState::InProgress(a)
            if s.agent(a.assignee).is_some_and(|t| t.name == "Tech"))
    })
    .await;
    let tech = w
        .state()
        .task(open)
        .unwrap()
        .state
        .assignment()
        .unwrap()
        .assignee;
    assert_eq!(w.state().parent_of(tech), Some(w.lead));
    assert!(matches!(
        w.state().task(person).unwrap().state,
        TaskState::Open
    ));
    let refused=w.store.threads.read_agent(w.lead,None,1000).unwrap().into_iter().any(|(_,e)|matches!(e.body,ItemBody::ToolResult{is_error:true,output,..} if output.contains("assigned to the builder")));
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
    let worker = state.agent(tech).unwrap();
    let edit = worker
        .items
        .iter()
        .find_map(|(item, what)| {
            matches!(what,InboxItem::Comment{on:x100_core::comment::Target::Task(t),..} if *t==open)
                .then_some(*item)
        })
        .unwrap();
    w.until("worker opens its wait despite the edit", |s| {
        !s.agent(tech).unwrap().waits.is_empty()
    })
    .await;
    w.orch
        .comment(
            w.project,
            x100_core::comment::Target::Task(open),
            "Here is your feedback.".into(),
            None,
            None,
        )
        .await
        .unwrap();
    w.until("worker takes the edit together with the feedback", |s| {
        !s.agent(tech).unwrap().inbox.waiting().any(|i| i == edit)
            && w.store.threads.read_agent(tech,None,1000).unwrap().iter().any(|(_,entry)|
                matches!(&entry.body,ItemBody::Input{text,inbox,..} if inbox.contains(&edit) && text.contains("updated requirement")))
    })
    .await;
    let forged = ProjectEvent::BuilderTaskEdited {
        task: person,
        request_id: None,
        fields: Default::default(),
    };
    let error = w
        .store
        .log
        .append(Actor::Agent(w.lead), forged)
        .expect_err("the store must refuse an agent-authored builder edit");
    assert!(error.to_string().contains("only the builder"), "{error}");
    w.finish().await;
}
