mod common;

use common::*;
use x100_core::agent::AgentEvent;
use x100_core::comment::{Target, answered};
use x100_core::event::{Envelope, ProjectEvent};
use x100_core::file::{ContentHash, FileRef};
use x100_core::fold::{ChatItem, ProjectState};
use x100_core::id::{AgentId, CommentId, FileId};
use x100_core::inbox::InboxItem;
use x100_core::message::Route;
use x100_core::party::{Actor, Party};
use x100_core::task::TaskState;
use x100_core::thread::ItemBody;

const SCRIPT: &str = r##"
[harness]
name = "fake-edges"

[[model]]
model = "fake-one"
context_window = 200000
cache_lifetime_secs = 604800
efforts = ["low", "medium", "high", "max"]
price = { input = 1.0, output = 5.0 }

[[turn]]
when = { start_pack_contains = "ROLE: Lead\n", input_contains = "Build the waitlist" }
steps = [
  { call = { form_team = { team_leads = [{ role = "Tech", charter = "Builds it.", effort = { min = "low", max = "high" }, budget = 5000000 }] } }, save = "team" },
  { call = { delegate = { to = { child = "{{team.Tech}}" }, task = { new = { title = "Waitlist form", ask = "A form for the waitlist.", attachments = [] } }, effort = "low" } }, save = "story" },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "With Tech.", done = 10 } } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Tech\n", input_contains = "A task for you: Waitlist form" }
steps = [
  { call = { delegate = { to = { new_worker = { role = "UI", charter = "Writes pages." } }, task = { new = { title = "Write the form", ask = "Name and email.", attachments = [] } }, effort = "low" } }, save = "form" },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "With UI.", done = 10 } } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: UI\n", input_contains = "A task for you: Write the form" }
steps = [
  { write = "index.html", content = "<form><input name=email></form>\n" },
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "The form asks for an email.", no_evidence = "This test has no browser." } } },
]

# UI has retired, so a comment on its task reaches Tech, the agent above it.
[[turn]]
when = { start_pack_contains = "ROLE: Tech\n", input_contains = "Why only an email?" }
steps = [
  { call = { post = { to = "{{input:On}}", text = "UI has left the team, so I answer: the BRD asks for an email only.", in_reply_to = "{{input:Comment}}" } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Tech\n", input_contains = "The form asks for an email." }
steps = [
  { call = { review = { task = "{{input:Report on}}", verdict = "accept" } } },
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "The waitlist form is in." } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Lead\n", input_contains = "The waitlist form is in." }
steps = [
  { call = { review = { task = "{{input:Report on}}", verdict = "accept" } } },
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "The waitlist is live." } } },
]

# The builder's upload is on no task, so a comment on it reaches the project lead.
[[turn]]
when = { start_pack_contains = "ROLE: Lead\n", input_contains = "Use this logo" }
steps = [
  { call = { post = { to = "{{input:On}}", text = "Noted: the logo goes in with the next change to the page.", in_reply_to = "{{input:Comment}}" } } },
]

# Woken because the builder's request has had no answer, the project lead opens it as work and takes it
# up. Listed first: the reminder quotes the request, which the next entry also matches.
[[turn]]
when = { start_pack_contains = "ROLE: Lead\n", input_contains = "- Add a dark mode" }
steps = [
  { call = { write_spec = { spec = "brd", status = "draft", body = "# Waitlist\n## Dark mode\nA dark theme." } } },
  { call = { raise_task = { title = "Dark mode", ask = "A dark theme for the page.", attachments = [], serves = { spec = "brd", section = "Dark mode" } } }, save = "dark" },
  { call = { start_task = { task = "{{dark.task}}" } } },
  { call = { delegate = { to = { child = "{{pack:Team lead Tech}}" }, task = { new = { title = "Theme the page", ask = "Dark colours.", attachments = [], parent = "{{dark.task}}" } }, effort = "low" } }, save = "theme" },
  { call = { wait = { task = "{{dark.task}}", progress = { note = "With Tech.", done = 10 } } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Tech\n", input_contains = "A task for you: Theme the page" }
steps = [
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "The page is dark." } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Lead\n", input_contains = "The page is dark." }
steps = [
  { call = { review = { task = "{{input:Report on}}", verdict = "accept" } } },
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "Dark mode is live.", coverage = [{ requirement = "A dark theme", spec = "BRD: Dark mode", met = true, how = "opened the page", ran = { command = "open index.html", result = "dark" } }] } } },
]

# A project lead that hands new work straight to a lead, never taking it up with `start_task`, and ends
# its turn believing it did.
[[turn]]
when = { start_pack_contains = "ROLE: Lead\n", input_contains = "Add a dark mode" }
steps = [
  { call = { delegate = { to = { child = "{{pack:Team lead Tech}}" }, task = { new = { title = "Dark mode", ask = "A dark theme for the page.", attachments = [] } }, effort = "low" } } },
  { text = "Handed dark mode to Tech." },
]
"##;

fn comment_reached(log: &[Envelope<ProjectEvent>], comment: CommentId) -> Vec<AgentId> {
    log.iter()
        .filter_map(|e| match &e.event {
            ProjectEvent::Agent {
                agent,
                event:
                    AgentEvent::Delivered {
                        what: InboxItem::Comment { comment: c, .. },
                        ..
                    },
            } if *c == comment => Some(*agent),
            _ => None,
        })
        .collect()
}

async fn built() -> World {
    let w = World::new(Setup::new(SCRIPT)).await;
    w.send("Build the waitlist").await;
    w.settle().await;
    let s = w.state();
    assert!(
        s.tasks().all(|t| matches!(t.state, TaskState::Done(..))),
        "{}",
        w.summary()
    );
    w
}

#[tokio::test(flavor = "multi_thread")]
async fn a_comment_whose_owner_retired_goes_up_the_team_and_one_on_an_upload_to_the_lead() {
    let w = built().await;
    let (tech, ui) = (w.agent("Tech"), w.agent("UI"));
    let form = w
        .state()
        .tasks()
        .find(|t| t.task.title == "Write the form")
        .unwrap()
        .task
        .id;

    let ui_leases = w.state().agent(ui).unwrap().leases.len();
    w.store
        .log
        .append(
            Actor::Agent(w.lead),
            ProjectEvent::Agent {
                agent: ui,
                event: AgentEvent::Retired,
            },
        )
        .unwrap();
    let asked = w
        .orch
        .comment(
            w.project,
            Target::Task(form),
            "Why only an email?".into(),
            None,
            None,
        )
        .await
        .expect("the comment is posted");
    w.settle().await;
    let s = w.state();
    assert_eq!(
        comment_reached(&w.log(), asked),
        [tech],
        "a retired owner's comment reaches the agent above it, and nobody else"
    );
    let thread = s.thread(Target::Task(form)).unwrap();
    assert!(
        answered(thread, asked),
        "Tech answered in the form's thread"
    );
    assert_eq!(
        s.agent(ui).unwrap().leases.len(),
        ui_leases,
        "the retired worker was not woken"
    );

    let logo = FileId::from_u128(92);
    w.store
        .log
        .append(
            Actor::Builder,
            ProjectEvent::FileAdded(FileRef {
                id: logo,
                name: "logo.png".into(),
                media_type: "image/png".into(),
                size: 4,
                hash: ContentHash("sha256:logo".into()),
                added_by: Party::Builder,
                attached_to: None,
                evidence: None,
            }),
        )
        .unwrap();
    let refused = w
        .orch
        .comment(
            w.project,
            Target::File(logo),
            "Use this logo on the page.".into(),
            None,
            None,
        )
        .await
        .expect_err("standalone file comments are refused");
    assert!(
        refused.to_string().contains("tasks and specifications"),
        "{refused}"
    );

    let doc = x100_core::id::SpecDocId::from_u128(93);
    let spec = x100_core::id::SpecId::from_u128(94);
    w.store
        .log
        .append_all(vec![
            (
                Actor::Agent(w.lead),
                ProjectEvent::SpecDocumentWritten(x100_core::spec::SpecDocument {
                    id: doc,
                    title: "Branding".into(),
                    description: "Visual branding requirements.".into(),
                    author: Some(w.lead),
                    revision: 1,
                    status: x100_core::spec::SpecStatus::Draft,
                }),
            ),
            (
                Actor::Agent(w.lead),
                ProjectEvent::SpecificationWritten(x100_core::spec::Specification {
                    id: spec,
                    doc,
                    code: None,
                    title: "Page logo".into(),
                    body: "Display the Fernleaf logo in the header.".into(),
                    category: "Branding".into(),
                    subcategory: None,
                    order: 0,
                    author: Some(w.lead),
                    revision: 1,
                    status: x100_core::spec::SpecStatus::Draft,
                }),
            ),
        ])
        .unwrap();
    let on_spec = w
        .orch
        .comment(
            w.project,
            Target::Spec(spec),
            "Use this logo on the page.".into(),
            None,
            None,
        )
        .await
        .unwrap();
    w.settle().await;
    let s = w.state();
    assert_eq!(comment_reached(&w.log(), on_spec), [w.lead]);
    let thread = s.thread(Target::Spec(spec)).unwrap();
    assert!(
        answered(thread, on_spec),
        "the project lead answered on the spec"
    );
    assert_eq!(s.tasks().count(), 3, "no comment opened a task");
    w.finish().await;
}

fn chat(s: &ProjectState) -> Vec<String> {
    s.chat()
        .iter()
        .map(|c| match &c.item {
            ChatItem::Message(m) => {
                let m = &s.message(*m).unwrap().message;
                let who = match m.route {
                    Route::BuilderToLead => "builder",
                    _ => "lead",
                };
                format!("{who}: {}", m.body)
            }
            ChatItem::Report { report, .. } => format!("report: {}", report.summary),
        })
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_lead_that_ends_its_turn_without_taking_up_a_request_is_woken_and_takes_it_up() {
    let w = built().await;
    let tasks_before = w.state().tasks().count();

    let asked = w.say("Add a dark mode, please.").await;
    w.settle().await;
    let s = w.state();

    let refusals: Vec<String> = w
        .store
        .threads
        .read_agent(w.lead, None, 1_000)
        .unwrap()
        .into_iter()
        .filter_map(|(_, e)| match e.body {
            ItemBody::ToolResult {
                output,
                is_error: true,
                ..
            } => Some(output),
            _ => None,
        })
        .collect();
    assert!(
        refusals.iter().any(|r| r.contains("You hold no task")
            && r.contains("`raise_task`")
            && r.contains("`start_task`")),
        "the delegate was refused, pointing at raise_task and start_task: {refusals:?}"
    );
    let reminders: Vec<_> = w
        .log()
        .iter()
        .filter_map(|e| match &e.event {
            ProjectEvent::Agent {
                agent,
                event:
                    AgentEvent::Delivered {
                        what: InboxItem::Unanswered { messages, turns },
                        ..
                    },
            } => Some((*agent, messages.clone(), *turns)),
            _ => None,
        })
        .collect();
    assert_eq!(
        reminders,
        [(w.lead, vec![asked], 1)],
        "the project lead was woken once because the message had no answer"
    );
    let told = x100_orch::pack::describe(
        &s,
        w.lead,
        &InboxItem::Unanswered {
            messages: vec![asked],
            turns: 1,
        },
    );
    for needed in [
        "The builder's message has had no answer",
        "Add a dark mode, please.",
        "`message`",
        "`start_task`",
    ] {
        assert!(told.contains(needed), "{needed:?} is not in:\n{told}");
    }

    let dark = s
        .tasks()
        .find(|t| t.task.title == "Dark mode")
        .expect("the request was opened as work");
    let a = dark.state.assignment().expect("and taken up");
    assert_eq!((a.delegator, a.assignee), (Party::Builder, w.lead));
    assert!(
        matches!(dark.state, TaskState::Done(..)),
        "{:?}",
        dark.state
    );
    assert_eq!(s.tasks().count(), tasks_before + 2);
    assert_eq!(
        chat(&s).last().map(String::as_str),
        Some("report: Dark mode is live."),
        "the builder sees the request answered by its report"
    );
    w.finish().await;
}
