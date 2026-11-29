//! A lead's working directory put back as it was before a merge into its branch (T-091), on the
//! fake harness, real git and the real store. It nearly dropped keep-session's code from Tech's
//! branch without a sound: the daemon committed a worktree reset to an older commit, and that
//! commit undid the merge.
//!
//! Tech's worker writes `one.txt`, and its accept merges it into Tech's branch. Tech then deletes
//! the file, as a reset of its worktree to before the merge would, and accepts a second worker's
//! task. The second merge lands on Tech's branch as committed, `one.txt` still in it, and Tech's
//! report, whose commit would undo the first merge, is refused, naming the file and the merge.

mod common;

use std::process::Command;

use common::*;
use x100_core::event::ProjectEvent;
use x100_core::fold::ProjectState;
use x100_core::id::TaskId;
use x100_core::party::Actor;
use x100_core::project::SettingChange;
use x100_core::review::MergeReview;
use x100_core::task::{Outcome, TaskState};
use x100_core::transcript::Item;

const SCRIPT: &str = r#"
[harness]
name = "fake-undone-merge"

[[model]]
model = "fake-one"
context_window = 200000
cache_lifetime_secs = 604800
efforts = ["low", "medium", "high", "max"]
price = { input = 1.0, output = 5.0 }

[[turn]]
when = { start_pack_contains = "ROLE: Chief\n", input_contains = "Ship it" }
steps = [
  { call = { form_team = { leads = [{ role = "Tech", charter = "Runs the code.", effort = { min = "low", max = "high" }, budget = 10000000 }] } }, save = "team" },
  { call = { delegate = { to = { child = "{{team.Tech}}" }, task = { new = { title = "Ship both", ask = "Ship both files.", attachments = [] } }, effort = "medium" } }, save = "both" },
  { call = { wait = { on = { report = "{{both.task}}" }, task = "{{input:Current task}}", progress = { note = "Tech ships both.", done = 10 } } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Tech\n", input_contains = "A task for you: Ship both" }
steps = [
  { call = { create_worker = { role = "Coder", charter = "Writes files.", manager = false } }, save = "c" },
  { call = { delegate = { to = { child = "{{c.agent}}" }, task = { new = { title = "First", ask = "Write one.txt.", attachments = [] } }, effort = "low" } }, save = "first" },
  { call = { wait = { on = { report = "{{first.task}}" }, task = "{{input:Task}}", progress = { note = "Coder writes the first.", done = 20 } } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Tech\n", input_contains = "A report on First" }
steps = [
  { call = { review = { task = "{{input:Report on}}", verdict = "accept" } } },
  { call = { wait = { on = { merge = "{{input:Report on}}" }, task = "{{input:Current task}}", progress = { note = "Merging the first.", done = 40 } } } },
]

# The first merge is done: one.txt is in Tech's branch. The second task goes out. Each entry is
# used once, in order, so the two waits on a merge are told apart by which came first.
[[turn]]
when = { start_pack_contains = "ROLE: Tech\n", input_contains = "Your wait is over" }
steps = [
  { call = { delegate = { to = { new_worker = { role = "Second coder", charter = "Writes files." } }, task = { new = { title = "Second", ask = "Write two.txt.", attachments = [] } }, effort = "low" } }, save = "second" },
  { call = { wait = { on = { report = "{{second.task}}" }, task = "{{input:Current task}}", progress = { note = "Coder writes the second.", done = 50 } } } },
]

# Tech's files go back to before the first merge, uncommitted, and it accepts the second.
[[turn]]
when = { start_pack_contains = "ROLE: Tech\n", input_contains = "A report on Second" }
steps = [
  { run = "rm one.txt" },
  { call = { review = { task = "{{input:Report on}}", verdict = "accept" } } },
  { call = { wait = { on = { merge = "{{input:Report on}}" }, task = "{{input:Current task}}", progress = { note = "Merging the second.", done = 70 } } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Tech\n", input_contains = "Your wait is over" }
steps = [
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "Tech ships both." } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Coder\n", input_contains = "A task for you: First" }
steps = [
  { write = "one.txt", content = "one\n" },
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Wrote one." } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Second coder\n", input_contains = "A task for you: Second" }
steps = [
  { write = "two.txt", content = "two\n" },
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Wrote two." } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Chief\n", input_contains = "A report on Ship both" }
steps = [
  { call = { review = { task = "{{input:Report on}}", verdict = "accept" } } },
  { call = { wait = { on = { merge = "{{input:Report on}}" }, task = "{{input:Current task}}", progress = { note = "Merging.", done = 90 } } } },
]

# Anything else: wait on a wake far off, so nothing else moves.
[[turn]]
repeat = true
steps = [
  { call = { schedule = { when = { once = { at = 1894387600000 } }, does = { wake = { agent = "{{pack:Your id}}", note = "Later." } } } }, save = "later" },
  { call = { wait = { on = { job = "{{later.job}}" }, task = "{{input:Current task}}", progress = { note = "Waiting.", done = 95 } } } },
]
"#;

fn git(dir: &std::path::Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
        .expect("git runs");
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_owned()
}

fn task_titled(s: &ProjectState, title: &str) -> Option<TaskId> {
    s.tasks().find(|t| t.task.title == title).map(|t| t.task.id)
}

#[tokio::test(flavor = "multi_thread")]
async fn a_lead_put_back_before_a_merge_keeps_the_merged_work_on_its_branch() {
    let mut setup = Setup::new(SCRIPT);
    setup.serial = false;
    let w = World::new(setup).await;
    w.store
        .log
        .append(
            Actor::Builder,
            ProjectEvent::SettingChanged(SettingChange::MergeReview(Some(MergeReview::None))),
        )
        .unwrap();
    w.send("Ship it").await;

    w.until("the second merge is done", |s| {
        task_titled(s, "Second")
            .is_some_and(|t| matches!(s.task(t).unwrap().state, TaskState::Done(..)))
    })
    .await;
    let s = w.state();
    let tech = agent(&s, "Tech");
    let dir = w.project_dir();
    let branch = format!("x100/{tech}");
    let files = git(&dir, &["ls-tree", "--name-only", &branch]);
    assert!(
        files.lines().any(|f| f == "two.txt"),
        "the second merge landed on Tech's branch: {files}"
    );
    assert!(
        files.lines().any(|f| f == "one.txt"),
        "the first merge's work is still in Tech's branch: {files}\n{}",
        git(&dir, &["log", "--format=%h %s", "-5", &branch])
    );

    // Tech's report would commit the deletion: it is refused, naming the file and the merge.
    let refused = |s: &ProjectState| {
        let _ = s;
        w.store
            .transcripts
            .read(tech, None, 10_000)
            .unwrap()
            .into_iter()
            .find_map(|(_, e)| match e.item {
                Item::ToolResult {
                    output,
                    is_error: true,
                    ..
                } if output.contains("committing it would undo") => Some(output),
                _ => None,
            })
    };
    w.until("Tech's report is refused", |s| refused(s).is_some())
        .await;
    let said = refused(&w.state()).unwrap();
    assert!(
        said.contains("one.txt as before")
            && said.contains("x100: merge x100/")
            && said.contains("git checkout HEAD -- one.txt"),
        "the refusal names the file, the merge and how to keep the work: {said}"
    );
    let both = task_titled(&w.state(), "Ship both").unwrap();
    assert!(
        matches!(
            w.state().task(both).unwrap().state,
            TaskState::InProgress(..)
        ),
        "Tech's task is not reported"
    );
    assert!(
        git(&dir, &["ls-tree", "--name-only", &branch])
            .lines()
            .any(|f| f == "one.txt"),
        "nothing committed the deletion"
    );
    w.finish().await;
}

/// The scenario with the second worker deleting `one.txt`, a file the first merge brought into its
/// branch, and committing that deletion itself. An uncommitted deletion is an undo the guard
/// refuses, as it should, so the worker's own commit is the honest path. The accepted merge
/// removes the file from Tech's branch, Tech's worktree follows it, and Tech's report goes through
/// (T-184).
fn deleting_script() -> String {
    fn replaced(script: &str, from: &str, to: &str) -> String {
        assert_eq!(
            script.matches(from).count(),
            1,
            "the scenario changed under this test: {from:?}"
        );
        script.replace(from, to)
    }
    let tech = replaced(
        SCRIPT,
        r#"  { run = "rm one.txt" },
  { call = { review"#,
        r#"  { call = { review"#,
    );
    replaced(
        &tech,
        r#"  { write = "two.txt", content = "two\n" },
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Wrote two." } } },"#,
        r#"  { run = "git rm -q one.txt && git -c user.name=coder -c user.email=coder@x100 commit -q -m 'Remove one.txt: its work is done'" },
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Removed one." } } },"#,
    )
}

#[tokio::test(flavor = "multi_thread")]
async fn a_lead_that_follows_a_merge_which_deleted_a_file_reports_without_a_refusal() {
    let script = deleting_script();
    let mut setup = Setup::new(&script);
    setup.serial = false;
    let w = World::new(setup).await;
    w.store
        .log
        .append(
            Actor::Builder,
            ProjectEvent::SettingChanged(SettingChange::MergeReview(Some(MergeReview::None))),
        )
        .unwrap();
    w.send("Ship it").await;

    // Completed, with the scripted summary: a failed report, or another one, keeps the wait open.
    w.until("Tech's task is reported completed", |s| {
        task_titled(s, "Ship both").is_some_and(|t| {
            matches!(
                &s.task(t).unwrap().state,
                TaskState::InReview(_, r) | TaskState::Done(_, r)
                    if r.outcome == Outcome::Completed && r.summary == "Tech ships both."
            )
        })
    })
    .await;
    let s = w.state();
    let tech = agent(&s, "Tech");
    let dir = w.project_dir();
    let branch = format!("x100/{tech}");
    let files = git(&dir, &["ls-tree", "--name-only", &branch]);
    assert!(
        !files.lines().any(|f| f == "one.txt"),
        "the merge's deletion is on Tech's branch: {files}"
    );
    let refusals: Vec<String> = w
        .store
        .transcripts
        .read(tech, None, 10_000)
        .unwrap()
        .into_iter()
        .filter_map(|(_, e)| match e.item {
            Item::ToolResult {
                output,
                is_error: true,
                ..
            } if output.contains("committing it would undo") => Some(output),
            _ => None,
        })
        .collect();
    assert!(
        refusals.is_empty(),
        "a worktree that follows its branch is not refused: {refusals:?}"
    );
    w.finish().await;
}
