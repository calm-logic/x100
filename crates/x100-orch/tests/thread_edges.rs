//! Comments and requests at the edges of the tree, on the fake harness. A comment on a task whose
//! owner has retired goes up the team to the agent above it, which answers. A comment on a file
//! the builder uploaded, which no task holds, goes to the chief. And a chief that hands a
//! builder's request to a lead without taking it up with `start_task` has its `delegate` refused;
//! when it ends its turn so, it is woken again because the builder's message has no answer, and
//! takes the request up.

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
use x100_core::transcript::Item;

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
when = { start_pack_contains = "ROLE: Chief\n", input_contains = "Build the waitlist" }
steps = [
  { call = { form_team = { leads = [{ role = "Tech", charter = "Builds it.", effort = { min = "low", max = "high" }, budget = 5000000 }] } }, save = "team" },
  { call = { delegate = { to = { child = "{{team.Tech}}" }, task = { new = { level = "task", produces = ["code"], title = "Waitlist form", ask = "A form for the waitlist.", attachments = [] } }, effort = "low" } }, save = "story" },
  { call = { wait = { on = { report = "{{story.task}}" }, task = "{{input:Current task}}", progress = { note = "With Tech.", done = 10 } } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Tech\n", input_contains = "A task for you: Waitlist form" }
steps = [
  { call = { delegate = { to = { new_worker = { role = "UI", charter = "Writes pages." } }, task = { new = { level = "task", produces = ["code"], title = "Write the form", ask = "Name and email.", attachments = [] } }, effort = "low" } }, save = "form" },
  { call = { wait = { on = { report = "{{form.task}}" }, task = "{{input:Current task}}", progress = { note = "With UI.", done = 10 } } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: UI\n", input_contains = "A task for you: Write the form" }
steps = [
  { write = "index.html", content = "<form><input name=email></form>\n" },
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "The form asks for an email.", no_evidence = "This test has no browser." } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Tech\n", input_contains = "The form asks for an email." }
steps = [
  { call = { review = { task = "{{input:Report on}}", verdict = "accept" } } },
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "The waitlist form is in." } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Chief\n", input_contains = "The waitlist form is in." }
steps = [
  { call = { review = { task = "{{input:Report on}}", verdict = "accept" } } },
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "The waitlist is live." } } },
]

# UI has retired, so a comment on its task reaches Tech, the agent above it.
[[turn]]
when = { start_pack_contains = "ROLE: Tech\n", input_contains = "Why only an email?" }
steps = [
  { call = { comment = { on = "{{input:On}}", body = "UI has left the team, so I answer: the BRD asks for an email only.", in_reply_to = "{{input:Comment}}" } } },
]

# The builder's upload is on no task, so a comment on it reaches the chief.
[[turn]]
when = { start_pack_contains = "ROLE: Chief\n", input_contains = "Use this logo" }
steps = [
  { call = { comment = { on = "{{input:On}}", body = "Noted: the logo goes in with the next change to the page.", in_reply_to = "{{input:Comment}}" } } },
]

# Woken because the builder's request has had no answer, the chief opens it as work and takes it
# up. Listed first: the reminder quotes the request, which the next entry also matches.
[[turn]]
when = { start_pack_contains = "ROLE: Chief\n", input_contains = "- Add a dark mode" }
steps = [
  { call = { write_spec = { spec = "brd", status = "draft", body = "# Waitlist\n## Dark mode\nA dark theme." } } },
  { call = { raise_task = { level = "task", produces = ["code"], title = "Dark mode", ask = "A dark theme for the page.", attachments = [], serves = { spec = "brd", section = "Dark mode" } } }, save = "dark" },
  { call = { start_task = { task = "{{dark.task}}" } } },
  { call = { delegate = { to = { child = "{{pack:Lead Tech}}" }, task = { new = { level = "task", produces = ["code"], title = "Theme the page", ask = "Dark colours.", attachments = [], parent = "{{dark.task}}" } }, effort = "low" } }, save = "theme" },
  { call = { wait = { on = { report = "{{theme.task}}" }, task = "{{dark.task}}", progress = { note = "With Tech.", done = 10 } } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Tech\n", input_contains = "A task for you: Theme the page" }
steps = [
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "The page is dark." } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Chief\n", input_contains = "The page is dark." }
steps = [
  { call = { review = { task = "{{input:Report on}}", verdict = "accept" } } },
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "Dark mode is live." } } },
]

# A chief that hands new work straight to a lead, never taking it up with `start_task`, and ends
# its turn believing it did.
[[turn]]
when = { start_pack_contains = "ROLE: Chief\n", input_contains = "Add a dark mode" }
steps = [
  { call = { delegate = { to = { child = "{{pack:Lead Tech}}" }, task = { new = { level = "task", produces = ["code"], title = "Dark mode", ask = "A dark theme for the page.", attachments = [] } }, effort = "low" } } },
  { text = "Handed dark mode to Tech." },
]
"##;

/// The agents each comment was delivered to.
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
async fn a_comment_whose_owner_retired_goes_up_the_team_and_one_on_an_upload_to_the_chief() {
    let w = built().await;
    let (tech, ui) = (w.agent("Tech"), w.agent("UI"));
    let form = w
        .state()
        .tasks()
        .find(|t| t.task.title == "Write the form")
        .unwrap()
        .task
        .id;

    let ui_drivers = w.state().agent(ui).unwrap().drivers.len();
    // Retired as reflection retires an idle agent.
    w.store
        .log
        .append(
            Actor::Agent(w.ceo),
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
        s.agent(ui).unwrap().drivers.len(),
        ui_drivers,
        "the retired worker was not woken"
    );

    // Standalone file comments are refused under Rule 1, while specification comments reach the
    // chief and are answered in the spec's thread.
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
                Actor::Agent(w.ceo),
                ProjectEvent::SpecDocumentWritten(x100_core::spec::SpecDocument {
                    id: doc,
                    title: "Branding".into(),
                    description: "Visual branding requirements.".into(),
                    author: w.ceo,
                    revision: 1,
                    status: x100_core::spec::SpecStatus::Draft,
                }),
            ),
            (
                Actor::Agent(w.ceo),
                ProjectEvent::SpecificationWritten(x100_core::spec::Specification {
                    id: spec,
                    doc,
                    code: None,
                    title: "Page logo".into(),
                    body: "Display the Fernleaf logo in the header.".into(),
                    category: "Branding".into(),
                    subcategory: None,
                    order: 0,
                    author: w.ceo,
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
    assert_eq!(comment_reached(&w.log(), on_spec), [w.ceo]);
    let thread = s.thread(Target::Spec(spec)).unwrap();
    assert!(answered(thread, on_spec), "the chief answered on the spec");
    assert_eq!(s.tasks().count(), 3, "no comment opened a task");
    w.finish().await;
}

/// What the builder sees in the chat, oldest first.
fn chat(s: &ProjectState) -> Vec<String> {
    s.chat()
        .iter()
        .map(|c| match &c.item {
            ChatItem::Message(m) => {
                let m = &s.message(*m).unwrap().message;
                let who = match m.route {
                    Route::BuilderToCeo => "builder",
                    _ => "chief",
                };
                format!("{who}: {}", m.body)
            }
            ChatItem::Report { report, .. } => format!("report: {}", report.summary),
        })
        .collect()
}

/// A builder's request the chief leaves unanswered and unopened brings the chief back.
#[tokio::test(flavor = "multi_thread")]
async fn a_chief_that_ends_its_turn_without_taking_up_a_request_is_woken_and_takes_it_up() {
    let w = built().await;
    let tasks_before = w.state().tasks().count();

    let asked = w.say("Add a dark mode, please.").await;
    w.settle().await;
    let s = w.state();

    let refusals: Vec<String> = w
        .store
        .transcripts
        .read(w.ceo, None, 1_000)
        .unwrap()
        .into_iter()
        .filter_map(|(_, e)| match e.item {
            Item::ToolResult {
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
        [(w.ceo, vec![asked], 1)],
        "the chief was woken once because the message had no answer"
    );
    let told = x100_orch::pack::describe(
        &s,
        w.ceo,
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
    assert_eq!((a.delegator, a.assignee), (Party::Builder, w.ceo));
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
