//! Steering comments, on the fake harness. The builder's work is built through a lead and a
//! worker. The builder then comments on the lead's finished story: the comment wakes the lead,
//! which answers in the story's thread and raises the change it asks for under the story; that
//! reaches the chief, which takes it up for the builder and has it built, and the change is on
//! main. A comment on a file a worker added wakes that worker, whose answer joins the file's
//! thread.

mod common;

use common::*;
use x100_core::agent::AgentEvent;
use x100_core::comment::{Said, Target, answered};
use x100_core::event::{Envelope, ProjectEvent};
use x100_core::file::{ContentHash, FileRef};
use x100_core::fold::ProjectState;
use x100_core::id::{AgentId, CommentId, FileId, TaskId};
use x100_core::inbox::InboxItem;
use x100_core::party::{Actor, Party};
use x100_core::task::{Phase, TaskState};

const SCRIPT: &str = r#"
[harness]
name = "fake-threads"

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
  { write = "index.html", content = "<form><input name=name><input name=email></form>\n" },
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "The form asks for a name and an email.", no_evidence = "This test has no browser." } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Tech\n", input_contains = "The form asks for a name and an email." }
steps = [
  { call = { review = { task = "{{input:Report on}}", verdict = "accept" } } },
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "The waitlist form is in." } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Chief\n", input_contains = "A report on Waitlist form" }
steps = [
  { call = { review = { task = "{{input:Report on}}", verdict = "accept" } } },
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "The waitlist is live." } } },
]

# The builder's comment on the finished story reaches Tech, which owns it. The change it asks for
# is new work, so Tech raises it under the story and says so in the thread.
[[turn]]
when = { start_pack_contains = "ROLE: Tech\n", input_contains = "Ask for the email only" }
steps = [
  { call = { raise_task = { level = "task", produces = ["code"], title = "Email only", ask = "Drop the name field: ask for the email only.", attachments = [], parent = "{{input:On}}" } }, save = "change" },
  { call = { comment = { on = "{{input:On}}", body = "That form is finished, so this is new work: raised as {{change.task}} for the chief.", in_reply_to = "{{input:Comment}}" } } },
]

# The raised change reaches the chief, which takes it up for the builder and hands it to Tech.
[[turn]]
when = { start_pack_contains = "ROLE: Chief\n", input_contains = "A task was raised for you to hand out: Email only" }
steps = [
  { call = { start_task = { task = "{{input:Task}}" } } },
  { call = { delegate = { to = { child = "{{pack:Lead Tech}}" }, task = { new = { level = "task", produces = ["code"], title = "Make the form email-only", ask = "Drop the name field.", attachments = [], parent = "{{input:Task}}" } }, effort = "low" } }, save = "fix" },
  { call = { wait = { on = { report = "{{fix.task}}" }, task = "{{input:Task}}", progress = { note = "With Tech.", done = 10 } } } },
]

# Supervisor alert when Tech replies on the story thread: noted without ping-ponging.
[[turn]]
when = { start_pack_contains = "ROLE: Chief\n", input_contains = "That form is finished, so this is new work" }
steps = [
  { text = "Noted Tech's reply." },
]

[[turn]]
when = { start_pack_contains = "ROLE: Tech\n", input_contains = "A task for you: Make the form email-only" }
steps = [
  { call = { delegate = { to = { new_worker = { role = "Forms", charter = "Changes forms." } }, task = { new = { level = "task", produces = ["code"], title = "Drop the name field", ask = "Email only.", attachments = [] } }, effort = "low" } }, save = "drop" },
  { call = { wait = { on = { report = "{{drop.task}}" }, task = "{{input:Task}}", progress = { note = "With Forms.", done = 10 } } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Forms\n", input_contains = "A task for you: Drop the name field" }
steps = [
  { write = "index.html", content = "<form><input name=email></form>\n" },
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "The form takes the email only.", no_evidence = "This test has no browser." } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Tech\n", input_contains = "The form takes the email only." }
steps = [
  { call = { review = { task = "{{input:Report on}}", verdict = "accept" } } },
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "Email only now." } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Chief\n", input_contains = "Email only now." }
steps = [
  { call = { review = { task = "{{input:Report on}}", verdict = "accept" } } },
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "The form asks for the email only." } } },
]

# A comment on a specification reaches the chief, which answers in the spec's thread.
[[turn]]
when = { start_pack_contains = "ROLE: Chief\n", input_contains = "Is this the final copy?" }
steps = [
  { call = { comment = { on = "{{input:On}}", body = "Yes, that is the final copy.", in_reply_to = "{{input:Comment}}" } } },
]
"#;

fn task(s: &ProjectState, title: &str) -> TaskId {
    s.tasks()
        .find(|t| t.task.title == title)
        .unwrap_or_else(|| panic!("no task {title}"))
        .task
        .id
}

/// The agent each comment was delivered to.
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

/// The comments in a thread as (author, answers, text).
fn comments(s: &ProjectState, on: Target) -> Vec<(Party, Option<CommentId>, String)> {
    s.thread(on)
        .unwrap()
        .iter()
        .filter_map(|e| e.comment())
        .map(|c| (c.by, c.in_reply_to, c.body.clone()))
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_comment_on_a_story_and_one_on_a_file_each_wake_the_owner_who_answers_in_the_thread() {
    let w = World::new(Setup::new(SCRIPT)).await;
    w.send("Build the waitlist").await;
    w.settle().await;
    let s = w.state();
    let epic = task(&s, "Build the waitlist");
    let story = task(&s, "Waitlist form");
    assert!(matches!(s.task(story).unwrap().state, TaskState::Done(..)));
    let tech = w.agent("Tech");
    let ui = w.agent("UI");

    // The builder's steering comment on the finished story reaches Tech, which owns it.
    let asked = w
        .orch
        .comment(
            w.project,
            Target::Task(story),
            "Ask for the email only, please.".into(),
            None,
            None,
        )
        .await
        .expect("the comment is posted");
    w.settle().await;
    let s = w.state();
    let log = w.log();
    assert_eq!(comment_reached(&log, asked), [tech]);
    let thread = s.thread(Target::Task(story)).unwrap();
    assert!(answered(thread, asked), "Tech answered in the thread");
    assert_eq!(
        comments(&s, Target::Task(story)),
        [
            (
                Party::Builder,
                None,
                "Ask for the email only, please.".to_owned()
            ),
            (
                Party::Agent(tech),
                Some(asked),
                format!(
                    "That form is finished, so this is new work: raised as {} for the chief.",
                    task(&s, "Email only")
                ),
            ),
        ]
    );
    assert!(
        matches!(thread.first().map(|e| &e.said), Some(Said::Report { by, .. }) if *by == tech),
        "the thread opens with the story's report, before the comments"
    );

    // What Tech was told: the comment, the thread before it, and to act and answer there.
    let told = x100_orch::pack::describe(
        &s,
        tech,
        &InboxItem::Comment {
            on: Target::Task(story),
            comment: asked,
        },
    );
    for needed in [
        "A comment from the builder on the task \"Waitlist form\".",
        "Ask for the email only, please.",
        "Earlier in its thread:",
        "Report by Tech",
        "That work is finished.",
    ] {
        assert!(told.contains(needed), "{needed:?} is not in:\n{told}");
    }

    // The change Tech raised under the story reached the chief, which took it up for the builder,
    // and it is built and on main.
    let change = task(&s, "Email only");
    let rec = s.task(change).unwrap();
    assert_eq!(rec.task.parent, Some(story));
    let a = rec.state.assignment().expect("taken up");
    assert_eq!((a.delegator, a.assignee), (Party::Builder, w.ceo));
    assert!(matches!(rec.state, TaskState::Done(..)), "{:?}", rec.state);
    assert_eq!(
        read(&w.project_dir().join("index.html")).as_deref(),
        Some("<form><input name=email></form>\n"),
        "the change is on main"
    );
    assert_eq!(s.rollup(epic).unwrap().phase, Phase::Done);

    // Standalone file comments are refused under Rule 1, while specification comments reach the
    // chief and are answered in the spec's thread.
    let file = FileId::from_u128(91);
    w.store
        .log
        .append(
            Actor::Agent(ui),
            ProjectEvent::FileAdded(FileRef {
                id: file,
                name: "copy.md".into(),
                media_type: "text/markdown".into(),
                size: 5,
                hash: ContentHash("sha256:copy".into()),
                added_by: Party::Agent(ui),
                attached_to: None,
                evidence: None,
            }),
        )
        .unwrap();
    let refused = w
        .orch
        .comment(
            w.project,
            Target::File(file),
            "Is this the final copy?".into(),
            None,
            None,
        )
        .await
        .expect_err("standalone file comments are refused");
    assert!(
        refused.to_string().contains("tasks and specifications"),
        "{refused}"
    );

    let doc = x100_core::id::SpecDocId::from_u128(92);
    let spec = x100_core::id::SpecId::from_u128(93);
    w.store
        .log
        .append_all(vec![
            (
                Actor::Agent(w.ceo),
                ProjectEvent::SpecDocumentWritten(x100_core::spec::SpecDocument {
                    id: doc,
                    title: "Copy".into(),
                    description: "Launch copy.".into(),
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
                    title: "Hero copy".into(),
                    body: "Grow something.".into(),
                    category: "Copy".into(),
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
            "Is this the final copy?".into(),
            None,
            None,
        )
        .await
        .unwrap();
    w.settle().await;
    let s = w.state();
    assert_eq!(comment_reached(&w.log(), on_spec), [w.ceo]);
    assert_eq!(
        comments(&s, Target::Spec(spec)),
        [
            (Party::Builder, None, "Is this the final copy?".to_owned()),
            (
                Party::Agent(w.ceo),
                Some(on_spec),
                "Yes, that is the final copy.".to_owned()
            ),
        ]
    );
    let builder_items = s.tasks().filter(|t| t.task.raised_by == Party::Builder);
    assert_eq!(
        builder_items.count(),
        0,
        "no comment opened a task by itself"
    );
    w.assert_log_folds();
    w.finish().await;
}
