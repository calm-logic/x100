//! Task sizes on the fake harness. The chief gives its lead a story with a size; the lead tries to
//! change the size of the story it was given and is refused, raises a task with a size and
//! changes it as its raiser, and gives its worker a task with a size, which the worker cannot
//! change either. The chief then changes the size of the report it is about to accept. The
//! builder changes a size from outside. The two start packs the script matches on show the size
//! of the task each agent holds, so a turn that runs proves the pack said it.

mod common;

use common::*;
use x100_core::comment::Said;
use x100_core::party::Actor;
use x100_core::size::{Size, SizeChange};
use x100_core::task::TaskState;
use x100_core::transcript::Item;
use x100_orch::Refused;

const SCRIPT: &str = r#"
[harness]
name = "fake-sizes"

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
  { call = { delegate = { to = { child = "{{team.Tech}}" }, task = { new = { title = "Waitlist form", ask = "A form for the waitlist.", attachments = [] } }, effort = "low", size = 3 } }, save = "story" },
  { call = { wait = { on = { report = "{{story.task}}" }, task = "{{input:Current task}}", progress = { note = "With Tech.", done = 10 } } } },
]

# The lead's pack tells it to size what it raises and hands out, with the scale, and shows the size
# of the story it holds.
[[turn]]
when = { start_pack_contains = "Sizing. When you `raise_task` or `delegate` a task, set its `size`.", input_contains = "A task for you: Waitlist form" }
steps = [
  { call = { set_task_size = { task = "{{input:Task}}", size = 5, why = "It is bigger than it looks." } } },
  { call = { raise_task = { title = "Field list", ask = "Which fields the form has.", attachments = [], parent = "{{input:Task}}", size = 5 } }, save = "fields" },
  { call = { set_task_size = { task = "{{fields.task}}", size = 2, why = "It is a short list." } } },
  { call = { delegate = { to = { new_worker = { role = "UI", charter = "Writes pages." } }, task = { new = { title = "Write the form", ask = "Name and email.", attachments = [] } }, effort = "low", size = 1 } }, save = "form" },
  { call = { wait = { on = { report = "{{form.task}}" }, task = "{{input:Current task}}", progress = { note = "With UI.", done = 10 } } } },
]

[[turn]]
when = { start_pack_contains = "Priority: normal. Size: 1 (Very simple).", input_contains = "A task for you: Write the form" }
steps = [
  { call = { set_task_size = { task = "{{input:Task}}", size = 4, why = "Mine to change?" } } },
  { write = "index.html", content = "<form><input name=name><input name=email></form>\n" },
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "The form asks for a name and an email.", no_evidence = "This test has no browser." } } },
]

[[turn]]
when = { input_contains = "The form asks for a name and an email." }
steps = [
  { call = { review = { task = "{{input:Report on}}", verdict = "accept" } } },
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "The waitlist form is in." } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Chief\n", input_contains = "A report on Waitlist form" }
steps = [
  { call = { set_task_size = { task = "{{input:Report on}}", size = 4, why = "It took two areas." } } },
  { call = { review = { task = "{{input:Report on}}", verdict = "accept" } } },
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "The waitlist is live." } } },
]
"#;

fn size(n: u8) -> Size {
    Size::new(n).unwrap()
}

fn find(s: &x100_core::fold::ProjectState, title: &str) -> x100_core::fold::TaskRecord {
    s.tasks()
        .find(|t| t.task.title == title)
        .unwrap_or_else(|| panic!("no task {title}"))
        .clone()
}

/// What each change was, without its place in the log.
fn changes(sizes: &[SizeChange]) -> Vec<(Actor, Option<Size>, Size, String)> {
    sizes
        .iter()
        .map(|c| (c.by, c.from, c.to, c.why.clone()))
        .collect()
}

/// Every refusal an agent was given, as the text its harness showed it.
fn refusals(w: &World, agent: x100_core::id::AgentId) -> Vec<String> {
    w.store
        .transcripts
        .read(agent, None, 1_000)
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
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_size_is_set_at_raise_and_delegate_and_changed_only_by_the_delegator_or_the_builder() {
    let w = World::new(Setup::new(SCRIPT)).await;
    w.send("Build the waitlist").await;
    w.settle().await;
    let s = w.state();
    let (chief, tech) = (w.ceo, w.agent("Tech"));

    // Set with `delegate`, then changed by the chief that delegated it, while it was in review.
    let story = find(&s, "Waitlist form");
    assert_eq!(story.size, Some(size(4)));
    assert_eq!(
        changes(&story.sizes),
        [
            (
                Actor::Agent(chief),
                None,
                size(3),
                "set when delegated".to_owned()
            ),
            (
                Actor::Agent(chief),
                Some(size(3)),
                size(4),
                "It took two areas.".to_owned()
            ),
        ]
    );
    // Both changes are entries of the story's thread, in order, with who and why.
    let said: Vec<String> = story
        .thread
        .iter()
        .filter_map(|e| match &e.said {
            Said::Size(c) => Some(c.words()),
            _ => None,
        })
        .collect();
    assert_eq!(
        said,
        [
            "set the size to 3 (Medium): set when delegated",
            "changed the size from 3 (Medium) to 4 (Complex): It took two areas.",
        ]
    );
    assert!(matches!(story.state, TaskState::Done(..)));

    // Set with `raise_task` by the lead, which then changed it as the task's raiser.
    let fields = find(&s, "Field list");
    assert!(matches!(fields.state, TaskState::NewIdea));
    assert_eq!(fields.size, Some(size(2)));
    assert_eq!(
        changes(&fields.sizes),
        [
            (
                Actor::Agent(tech),
                None,
                size(5),
                "set when raised".to_owned()
            ),
            (
                Actor::Agent(tech),
                Some(size(5)),
                size(2),
                "It is a short list.".to_owned()
            ),
        ]
    );

    // Set with `delegate` by the lead, and refused to the worker that holds it.
    let form = find(&s, "Write the form");
    assert_eq!(form.size, Some(size(1)));
    assert_eq!(
        changes(&form.sizes),
        [(
            Actor::Agent(tech),
            None,
            size(1),
            "set when delegated".to_owned()
        )]
    );

    // The lead was refused for the story it was given, and the worker for any task: only
    // managers size, and only for what they delegated.
    assert_eq!(
        refusals(&w, tech),
        [format!(
            "you did not delegate task {}: only its delegator or the builder changes its size. \
             Say in a comment on the task what you think its size should be",
            story.task.id
        )]
    );
    let ui = w.agent("UI");
    let worker = refusals(&w, ui);
    assert_eq!(worker.len(), 1, "{worker:?}");
    assert_eq!(
        worker[0],
        "only managers (chief, leads, and manager workers) call `set_task_size`: non-manager \
         workers cannot create workers, raise tasks, delegate, or review reports (though your \
         driving agent may still use its own internal subagents inside your sandbox)"
    );

    // The builder changes a task nobody holds yet, and is told why when it cannot.
    w.orch
        .set_task_size(
            w.project,
            fields.task.id,
            size(3),
            "It needs the legal wording too.".into(),
        )
        .await
        .expect("the builder may change the size of an open task");
    let after = find(&w.state(), "Field list");
    assert_eq!(after.size, Some(size(3)));
    assert_eq!(
        changes(&after.sizes)[2],
        (
            Actor::Builder,
            Some(size(2)),
            size(3),
            "It needs the legal wording too.".to_owned()
        )
    );
    let refused = |r: Result<(), Refused>| match r {
        Err(Refused::Rejected(m) | Refused::WrongState(m) | Refused::NotFound(m)) => m,
        other => panic!("expected a refusal: {other:?}"),
    };
    assert_eq!(
        refused(
            w.orch
                .set_task_size(w.project, fields.task.id, size(3), "Again.".into())
                .await
        ),
        format!(
            "task {} already has size 3 (Medium): nothing to change",
            fields.task.id
        )
    );
    assert_eq!(
        refused(
            w.orch
                .set_task_size(w.project, fields.task.id, size(4), "  ".into())
                .await
        ),
        "say why the size changes: it shows in the task's timeline"
    );
    assert_eq!(
        refused(
            w.orch
                .set_task_size(w.project, story.task.id, size(1), "Too late.".into())
                .await
        ),
        format!(
            "task {} is Done: its size is the estimate it was worked to",
            story.task.id
        )
    );
    w.assert_log_folds();
    w.finish().await;
}
