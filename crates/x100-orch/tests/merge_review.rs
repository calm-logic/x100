//! R7, review before merge, in-process on the fake harness and the fake clock. A worker writes a
//! page, its lead accepts it, and the chief reports the builder's task, whose merge into main is
//! the one under review:
//!
//! - held by the project's setting, its diff is the real difference between main and the merge
//!   made ready, main is untouched until Approve, and Approve lands exactly that commit;
//! - a comment on a line reaches the worker that wrote it and wakes it; Send back reopens the
//!   worker's and its lead's tasks, and the worker's next report carries the change up to a new
//!   held merge whose diff has the line changed;
//! - a check command that fails stops the merge and the chief is told why with the end of its
//!   output; one that passes lets it through; one that times out or cannot start is the builder's,
//!   in the list of what needs them, and Check again runs it once more; the check runs on the
//!   tree the merge would make, so a branch that passes alone and fails merged is stopped;
//! - a check, each run of it, waits for the daemon's disk floor and the project's build room;
//! - a worker's ignored build output goes when its merge lands with no other work open, and stays
//!   while it holds another task or runs a process; the repository's `AGENTS.md` is in every
//!   role's start pack;
//! - a merge is not started in a pause, and a check running when the pause lands is let end;
//! - a daemon stopped between Approve and the landing lands the merge once, and one that landed
//!   it without recording it records it once.

mod common;

use std::process::Command;
use std::time::Duration;

use common::*;
use x100_core::action::{ActionEvent, ActionState, Decision, Request};
use x100_core::agent::AgentEvent;
use x100_core::capacity::{ByteCount, Room};
use x100_core::comment::{LineRef, Said, Target};
use x100_core::event::ProjectEvent;
use x100_core::fold::{MergeStage, ProjectState, WaitingKind};
use x100_core::git::CommitId;
use x100_core::id::{ActionId, AgentId, TaskId};
use x100_core::inbox::InboxItem;
use x100_core::party::Actor;
use x100_core::process::{Process, ProcessName};
use x100_core::project::SettingChange;
use x100_core::review::{
    Approval, Carries, CheckCommand, CheckGates, CheckOutcome, FileBody, LineKind, MergeReview,
};
use x100_core::sandbox::SandboxSetup;
use x100_core::settings::DaemonSettings;
use x100_core::task::{TaskEvent, TaskState};

/// The page as the worker first writes it, and as it rewrites it when its task comes back.
const FIRST: &str = "<html>\n<h1>Welcome</h1>\n<p>Fernleaf</p>\n</html>\n";
const SECOND: &str = "<html>\n<h1>Welcome</h1>\n<p>Fernleaf Farms</p>\n</html>\n";

fn script(first: &str) -> String {
    script_with(first, SECOND, "")
}

/// `script` with the page the worker writes when its task comes back, and any steps the worker
/// takes first when it first writes the page.
fn script_with(first: &str, second: &str, before: &str) -> String {
    let toml = |s: &str| s.replace('\n', "\\n");
    format!(
        r#"
[harness]
name = "fake-review"

[[model]]
model = "fake-long"
context_window = 200000
cache_lifetime_secs = 604800
efforts = ["low", "medium", "high", "max"]
price = {{ input = 1.0, output = 5.0 }}

# The worker answers a comment on a line it wrote.
[[turn]]
when = {{ input_contains = "A comment from the builder on line" }}
repeat = true
steps = [
  {{ call = {{ comment = {{ on = "{{{{input:On}}}}", body = "I will name the farm in full.", in_reply_to = "{{{{input:Comment}}}}" }} }} }},
]

# Its task comes back with the builder's comments: it makes the change and reports again.
[[turn]]
when = {{ input_contains = "comments on lines your work wrote" }}
repeat = true
steps = [
  {{ write = "site.html", content = "{second}" }},
  {{ call = {{ report = {{ task = "{{{{input:Task}}}}", outcome = "completed", summary = "Site renamed.", no_evidence = "This test has no browser." }} }} }},
]

[[turn]]
when = {{ input_contains = "A task for you: Write the site" }}
repeat = true
steps = [{before}
  {{ write = "site.html", content = "{first}" }},
  {{ call = {{ report = {{ task = "{{{{input:Task}}}}", outcome = "completed", summary = "Site written.", no_evidence = "This test has no browser." }} }} }},
]

# The chief's task back from the builder: it waits for the work to come up again.
[[turn]]
when = {{ start_pack_contains = "ROLE: Chief\n", input_contains = "Reopened: " }}
repeat = true
steps = [
  {{ call = {{ wait = {{ on = {{ report = "{{{{input:Reopened}}}}" }}, task = "{{{{input:Task}}}}", progress = {{ note = "The change is with the team.", done = 80 }} }} }} }},
]

[[turn]]
when = {{ start_pack_contains = "ROLE: Chief\n", input_contains = "Ship it" }}
steps = [
  {{ call = {{ form_team = {{ leads = [{{ role = "Tech", charter = "Builds the site.", effort = {{ min = "low", max = "high" }}, budget = 5000000 }}] }} }}, save = "team" }},
  {{ call = {{ delegate = {{ to = {{ child = "{{{{team.Tech}}}}" }}, task = {{ new = {{ title = "Build the site", ask = "One page.", attachments = [] }} }}, effort = "low" }} }}, save = "site" }},
  {{ call = {{ wait = {{ on = {{ report = "{{{{site.task}}}}" }}, task = "{{{{input:Current task}}}}", progress = {{ note = "The site is with Tech.", done = 10 }} }} }} }},
]

[[turn]]
when = {{ start_pack_contains = "ROLE: Tech\n", input_contains = "A task for you: Build the site" }}
steps = [
  {{ call = {{ delegate = {{ to = {{ new_worker = {{ role = "Site", charter = "Writes the site." }} }}, task = {{ new = {{ title = "Write the site", ask = "One page.", attachments = [] }} }}, effort = "low" }} }}, save = "site" }},
  {{ call = {{ wait = {{ on = {{ report = "{{{{site.task}}}}" }}, task = "{{{{input:Current task}}}}", progress = {{ note = "The site is delegated.", done = 10 }} }} }} }},
]

# The lead accepts the site, which lands it on main, and reports its own task once it has landed.
[[turn]]
when = {{ start_pack_contains = "ROLE: Tech\n", input_contains = "Site re" }}
repeat = true
steps = [
  {{ call = {{ review = {{ task = "{{{{input:Report on}}}}", verdict = "accept" }} }} }},
  {{ call = {{ wait = {{ on = {{ merge = "{{{{input:Report on}}}}" }}, task = "{{{{input:Current task}}}}", progress = {{ note = "The site lands.", done = 80 }} }} }} }},
]

[[turn]]
when = {{ start_pack_contains = "ROLE: Tech\n", input_contains = "Site written." }}
repeat = true
steps = [
  {{ call = {{ review = {{ task = "{{{{input:Report on}}}}", verdict = "accept" }} }} }},
  {{ call = {{ wait = {{ on = {{ merge = "{{{{input:Report on}}}}" }}, task = "{{{{input:Current task}}}}", progress = {{ note = "The site lands.", done = 80 }} }} }} }},
]

[[turn]]
when = {{ start_pack_contains = "ROLE: Tech\n", input_contains = "Your wait is over" }}
repeat = true
steps = [
  {{ call = {{ report = {{ task = "{{{{input:Current task}}}}", outcome = "completed", summary = "The site is built." }} }} }},
]

[[turn]]
when = {{ start_pack_contains = "ROLE: Chief\n", input_contains = "The site is built." }}
repeat = true
steps = [
  {{ call = {{ review = {{ task = "{{{{input:Report on}}}}", verdict = "accept" }} }} }},
  {{ call = {{ report = {{ task = "{{{{input:Current task}}}}", outcome = "completed", summary = "Shipped." }} }} }},
]

[[turn]]
repeat = true
steps = [{{ text = "noted: {{{{input}}}}" }}]
"#,
        first = toml(first),
        second = toml(second),
    )
}

fn set(w: &World, change: SettingChange) {
    w.store
        .log
        .append(Actor::Builder, ProjectEvent::SettingChanged(change))
        .unwrap();
}

fn check(command: &str, limit: Duration, gates: CheckGates) -> SettingChange {
    SettingChange::Check(Some(CheckCommand {
        command: command.into(),
        dir: "".into(),
        limit,
        network: false,
        gates,
    }))
}

/// A check before the merge into main alone: the merges between agents' branches go through.
fn check_main(command: &str, limit: Duration) -> SettingChange {
    check(command, limit, CheckGates::Main)
}

fn git(dir: &std::path::Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
        .expect("git runs");
    assert!(out.status.success(), "git {args:?}: {out:?}");
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn head(w: &World) -> String {
    git(&w.project_dir(), &["rev-parse", "HEAD"])
        .trim()
        .to_owned()
}

fn stage(s: &ProjectState, task: TaskId) -> Option<MergeStage> {
    s.merge_of(task).map(|v| v.stage())
}

fn held_action(s: &ProjectState, task: TaskId) -> Option<ActionId> {
    s.held_actions()
        .find(|a| a.action.request == Request::Merge { task })
        .map(|a| a.action.id)
}

fn candidate(s: &ProjectState, task: TaskId) -> String {
    s.merge_of(task)
        .and_then(|v| v.candidate.cloned())
        .expect("a merge made ready")
        .0
}

/// The task whose title is `title`.
fn task(s: &ProjectState, title: &str) -> TaskId {
    s.tasks()
        .find(|t| t.task.title == title)
        .unwrap_or_else(|| panic!("no task {title}"))
        .task
        .id
}

fn delivered(w: &World, to: AgentId, what: impl Fn(&InboxItem) -> bool) -> bool {
    w.log().iter().any(|e| {
        matches!(&e.event, ProjectEvent::Agent { agent, event: AgentEvent::Delivered { what: item, .. } }
            if *agent == to && what(item))
    })
}

fn merged_count(w: &World, task: TaskId) -> usize {
    w.log()
        .iter()
        .filter(|e| {
            matches!(&e.event, ProjectEvent::Task { task: t, event: TaskEvent::Merged { .. } } if *t == task)
        })
        .count()
}

/// What Approve appends for `action`, the held merge of `task`: the approval, and the change it
/// is of, the merge made ready now.
fn approval_events(w: &World, task: TaskId, action: ActionId) -> Vec<(Actor, ProjectEvent)> {
    let commit = CommitId(candidate(&w.state(), task));
    let git = x100_store::Git::new(w.project_dir());
    let onto = git.first_parent(&commit).unwrap().unwrap();
    let change = git.change_id(&onto, &commit).unwrap();
    vec![
        (
            Actor::Builder,
            ProjectEvent::Action {
                action,
                event: ActionEvent::Approved,
            },
        ),
        (
            Actor::Builder,
            ProjectEvent::MergeApproved {
                task,
                approval: Approval {
                    commit,
                    onto,
                    change,
                },
            },
        ),
    ]
}

/// Commits `body` as `file` on main, as the builder by hand or another session might while a
/// merge waits, and returns main's new head.
fn commit_on_main(w: &World, file: &str, body: &str, message: &str) -> String {
    let dir = w.project_dir();
    std::fs::write(dir.join(file), body).unwrap();
    git(&dir, &["add", file]);
    git(
        &dir,
        &[
            "-c",
            "user.name=b",
            "-c",
            "user.email=b@x",
            "commit",
            "-qm",
            message,
        ],
    );
    head(w)
}

/// Sends the builder's task and waits until the worker's landing on main is held for review:
/// every task's work lands on main as it is accepted, so that is the one under review.
async fn held(w: &World) -> TaskId {
    set(w, SettingChange::MergeReview(Some(MergeReview::Main)));
    w.send("Ship it").await;
    w.until("the site's landing on main is held", |s| {
        s.tasks()
            .any(|t| t.task.title == "Write the site" && held_action(s, t.task.id).is_some())
    })
    .await;
    task(&w.state(), "Write the site")
}

#[tokio::test(flavor = "multi_thread")]
async fn a_held_merge_shows_its_diff_and_lands_on_approve_and_not_before() {
    let script = script(FIRST);
    let w = World::new(Setup::new(&script)).await;
    let before = head(&w);
    let task = held(&w).await;
    let s = w.state();
    assert_eq!(stage(&s, task), Some(MergeStage::Held));
    assert_eq!(
        head(&w),
        before,
        "main is untouched while the merge is held"
    );
    assert!(read(&w.project_dir().join("site.html")).is_none());

    let diff = w.orch.merge_diff(w.project, task, 0).await.unwrap();
    assert_eq!(diff.base.0, before, "the diff is against main as it is");
    assert_eq!(diff.commit.0, candidate(&s, task));
    // The same difference git itself reads between the two trees.
    let git_files = git(
        &w.project_dir(),
        &["diff", "--name-only", &diff.base.0, &diff.commit.0],
    );
    let ours: Vec<&str> = diff.changed.iter().map(|c| c.path.as_str()).collect();
    assert_eq!(ours, git_files.lines().collect::<Vec<_>>());
    let git_patch = git(
        &w.project_dir(),
        &[
            "diff",
            "-U0",
            &diff.base.0,
            &diff.commit.0,
            "--",
            "site.html",
        ],
    );
    let added: Vec<String> = git_patch
        .lines()
        .filter(|l| l.starts_with('+') && !l.starts_with("+++"))
        .map(|l| l[1..].to_owned())
        .collect();
    let FileBody::Hunks(hunks) = &diff
        .files
        .iter()
        .find(|f| f.path == "site.html")
        .unwrap()
        .body
    else {
        panic!("site.html's lines are shown");
    };
    let shown: Vec<String> = hunks
        .iter()
        .flat_map(|h| &h.lines)
        .filter(|l| l.kind == LineKind::Added)
        .map(|l| l.text.clone())
        .collect();
    assert_eq!(shown, added);
    assert_eq!(shown[2], "<p>Fernleaf</p>");

    let action = held_action(&s, task).unwrap();
    w.orch
        .decide(w.project, action, Decision::Approved)
        .await
        .unwrap();
    let s = w.state();
    assert!(matches!(s.task(task).unwrap().state, TaskState::Done(..)));
    assert_eq!(s.action(action).unwrap().state, ActionState::CarriedOut);
    assert_eq!(
        head(&w),
        diff.commit.0,
        "Approve lands exactly the commit that was reviewed"
    );
    assert_eq!(
        read(&w.project_dir().join("site.html")).as_deref(),
        Some(FIRST)
    );
    w.settle().await;
    w.finish().await;
}

/// A client folds the daemon's log an event at a time, so it sees the states between the events
/// of one append. The merge's proposal and the gate's ruling on it are one append: between them
/// the merge is still being ruled on, and must never read as landing, which told the builder
/// "Merging into main" just before it was held for their review, and let an approve find nothing
/// held.
#[tokio::test(flavor = "multi_thread")]
async fn a_merge_the_gate_has_not_ruled_on_never_reads_as_landing_event_by_event() {
    let script = script(FIRST);
    let w = World::new(Setup::new(&script)).await;
    let task = held(&w).await;
    let mut folded = ProjectState::default();
    let mut ruling = 0;
    for envelope in w.log() {
        folded.apply(&envelope).expect("the log folds");
        let Some(view) = folded.merge_of(task) else {
            continue;
        };
        let action = view.action.map(|a| a.state);
        if matches!(
            action,
            Some(ActionState::Proposed | ActionState::Classified)
        ) {
            ruling += 1;
            assert_eq!(
                view.stage(),
                MergeStage::Ruling,
                "at #{}, the merge's action is {action:?}",
                envelope.seq.0
            );
        }
    }
    assert!(
        ruling >= 2,
        "the proposal and the classification were folded"
    );
    assert_eq!(stage(&w.state(), task), Some(MergeStage::Held));
    w.settle().await;
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_line_comment_reaches_the_worker_and_its_next_report_carries_the_change() {
    let script = script(FIRST);
    let w = World::new(Setup::new(&script)).await;
    let task = held(&w).await;
    w.settle().await;
    let s = w.state();
    let worker = agent(&s, "Site");
    let written = self::task(&s, "Write the site");
    let built = self::task(&s, "Build the site");
    let commit = candidate(&s, task);
    let at = LineRef {
        file: "site.html".into(),
        line: 3,
        commit: x100_core::git::CommitId(commit.clone()),
        removed: false,
    };
    let comment = w
        .orch
        .comment(
            w.project,
            Target::Task(task),
            "Name the farm in full.".into(),
            None,
            Some(at),
        )
        .await
        .unwrap();
    let s = w.state();
    let posted = s
        .thread(Target::Task(task))
        .unwrap()
        .iter()
        .find_map(|e| e.comment().filter(|c| c.id == comment))
        .cloned()
        .unwrap();
    let line = posted.at.expect("on a line");
    assert_eq!(line.text, "<p>Fernleaf</p>");
    let wrote = line.writer.expect("the history names its writer");
    assert_eq!(
        (wrote.agent, wrote.task),
        (worker, written),
        "the line goes to the worker that wrote it, three levels down"
    );
    assert!(
        line.around.contains(">    3 <p>Fernleaf</p>"),
        "{}",
        line.around
    );
    assert!(delivered(
        &w,
        worker,
        |i| matches!(i, InboxItem::Comment { comment: c, .. } if *c == comment)
    ));
    w.until("the worker answers on the line", |s| {
        s.thread(Target::Task(task)).unwrap().iter().any(|e| {
            e.comment().is_some_and(|c| {
                c.in_reply_to == Some(comment) && c.by == x100_core::party::Party::Agent(worker)
            })
        })
    })
    .await;
    assert_eq!(
        stage(&w.state(), task),
        Some(MergeStage::Held),
        "it stays held"
    );

    w.orch
        .send_back(w.project, task, "One change before it ships.".into())
        .await
        .unwrap();
    let s = w.state();
    assert!(matches!(
        s.task(task).unwrap().state,
        TaskState::InProgress(_)
    ));
    for t in [written, built] {
        assert!(
            matches!(s.task(t).unwrap().state, TaskState::InProgress(_)),
            "{t} is open again"
        );
    }
    assert!(delivered(
        &w,
        worker,
        |i| matches!(i, InboxItem::Task { task: t } if *t == written)
    ));

    w.until("the work comes back up to a new held merge", |s| {
        held_action(s, task).is_some()
    })
    .await;
    let s = w.state();
    assert_ne!(candidate(&s, task), commit, "a new merge");
    let reports: Vec<&str> = s
        .thread(Target::Task(written))
        .unwrap()
        .iter()
        .filter_map(|e| match &e.said {
            Said::Report { report, .. } => Some(report.summary.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(reports, ["Site written.", "Site renamed."]);
    let diff = w.orch.merge_diff(w.project, task, 0).await.unwrap();
    let FileBody::Hunks(hunks) = &diff.files[0].body else {
        panic!("its lines are shown");
    };
    let line3 = hunks
        .iter()
        .flat_map(|h| &h.lines)
        .find(|l| l.new == Some(3))
        .unwrap();
    assert_eq!(line3.text, "<p>Fernleaf Farms</p>", "the line is changed");
    w.settle().await;
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_failing_check_stops_the_merge_and_the_chief_is_told_why() {
    let script = script(FIRST);
    let w = World::new(Setup::new(&script)).await;
    let before = head(&w);
    set(&w, SettingChange::MergeReview(Some(MergeReview::None)));
    set(
        &w,
        check_main(
            // The failing test's name is made as it runs, so the words told are its output's,
            // not the command's.
            "echo running the suite; for t in site; do echo \"test $t ... FAILED\" >&2; done; exit 3",
            Duration::from_secs(60),
        ),
    );
    let task = w.send("Ship it").await;
    w.until("the check ran and sent the task back", |s| {
        matches!(
            s.task(task).map(|t| &t.state),
            Some(TaskState::InProgress(_))
        ) && s.task(task).is_some_and(|t| t.conflict.is_some())
    })
    .await;
    let s = w.state();
    let back = s.task(task).unwrap().conflict.clone().unwrap();
    assert!(back.contains("failed (exit 3)"), "{back}");
    assert!(
        back.contains("test site ... FAILED"),
        "the end of its output: {back}"
    );
    assert_eq!(head(&w), before, "nothing merged");
    let run = s
        .thread(Target::Task(task))
        .unwrap()
        .iter()
        .find_map(|e| match &e.said {
            Said::Check(r) => Some(r.clone()),
            _ => None,
        })
        .expect("the run is in the thread");
    assert_eq!(run.outcome, CheckOutcome::Failed { exit: Some(3) });
    assert!(run.output.contains("running the suite"));
    assert!(delivered(
        &w,
        w.ceo,
        |i| matches!(i, InboxItem::Task { task: t } if *t == task)
    ));
    w.settle().await;
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_checks_whole_output_is_kept_as_a_file_of_the_project_its_end_alone_in_the_log() {
    let script = script(FIRST);
    let w = World::new(Setup::new(&script)).await;
    set(&w, SettingChange::MergeReview(Some(MergeReview::None)));
    // A suite that names its failure first and then prints more than the log keeps of it, as a
    // workspace's tests do when an early test binary fails.
    set(
        &w,
        check_main(
            "echo 'test early::one ... FAILED'; i=0; while [ $i -lt 600 ]; do \
             echo \"test later::number_$i ... ok, with a line long enough to fill the log\"; \
             i=$((i+1)); done; echo 'the last line'; exit 101",
            Duration::from_secs(60),
        ),
    );
    let task = w.send("Ship it").await;
    w.until("the check ran and sent the task back", |s| {
        s.thread(Target::Task(task))
            .is_some_and(|t| t.iter().any(|e| matches!(&e.said, Said::Check(_))))
            && s.task(task).is_some_and(|t| t.conflict.is_some())
    })
    .await;
    let s = w.state();
    let run = s
        .thread(Target::Task(task))
        .unwrap()
        .iter()
        .find_map(|e| match &e.said {
            Said::Check(r) => Some(r.clone()),
            _ => None,
        })
        .expect("the run is in the thread");
    assert!(
        !run.output.contains("early::one") && run.output.ends_with("the last line"),
        "the log keeps the end alone"
    );
    let file = s
        .file(run.log.expect("the run names its whole output"))
        .expect("a file of the project")
        .file
        .clone();
    assert_eq!(file.media_type, "text/plain");
    assert_eq!(
        file.added_by,
        x100_core::party::Party::Agent(s.task_owner(task).unwrap()),
        "credited to the agent whose work it checked"
    );
    let whole = String::from_utf8(w.store.files.read(&file.hash).unwrap()).unwrap();
    assert_eq!(whole.len() as u64, file.size);
    assert!(
        whole.starts_with("test early::one ... FAILED\n"),
        "{}",
        &whole[..80]
    );
    assert!(whole.contains("number_599 ... ok"));
    assert!(whole.ends_with("the last line\n"));
    w.assert_log_folds();
    w.settle().await;
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_passing_check_lets_the_merge_through() {
    let script = script(FIRST);
    let w = World::new(Setup::new(&script)).await;
    set(&w, SettingChange::MergeReview(Some(MergeReview::None)));
    // Set as a client that does not say which merges it gates: the merge into main alone.
    set(
        &w,
        SettingChange::Check(Some(
            serde_json::from_value(serde_json::json!({
                "command": "grep -q Fernleaf site.html && echo ok",
                "limit": { "secs": 60, "nanos": 0 },
            }))
            .unwrap(),
        )),
    );
    let task = w.send("Ship it").await;
    w.until("the merge lands", |s| {
        matches!(s.task(task).map(|t| &t.state), Some(TaskState::Done(..)))
    })
    .await;
    let s = w.state();
    // The worker's merge into its lead's branch and the lead's into the chief's went unchecked.
    for title in ["Write the site", "Build the site"] {
        let t = self::task(&s, title);
        assert!(
            matches!(s.task(t).unwrap().state, TaskState::Done(..)),
            "{title} merged"
        );
        assert!(runs(&s, t).is_empty(), "{title}'s merge is not checked");
    }
    let r = runs(&s, task);
    assert_eq!(r.len(), 1, "checked once, at main");
    let run = r[0].clone();
    assert_eq!(run.outcome, CheckOutcome::Passed);
    assert_eq!(head(&w), run.commit.0, "the checked commit is what landed");
    // The chief carried on after its report, so it hears of the landing in its inbox.
    assert!(delivered(
        &w,
        w.ceo,
        |i| matches!(i, InboxItem::Finished { result, .. } if result.contains("merge is done"))
    ));
    w.settle().await;
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_check_that_times_out_or_cannot_start_is_the_builders_and_runs_again_on_request() {
    let script = script(FIRST);
    let w = World::new(Setup::new(&script)).await;
    set(&w, SettingChange::MergeReview(Some(MergeReview::None)));
    set(
        &w,
        check_main(
            "echo compiling 3 crates; echo running the slow suite; sleep 30",
            Duration::from_secs(1),
        ),
    );
    let task = w.send("Ship it").await;
    w.until("the check ran past its limit", |s| {
        stage(s, task) == Some(MergeStage::CheckStuck)
    })
    .await;
    let s = w.state();
    // What it printed before its limit is kept, as a failing run's is.
    let run = s.merge_of(task).and_then(|v| v.checked).unwrap();
    assert_eq!(run.outcome, CheckOutcome::TimedOut);
    assert_eq!(
        run.output, "compiling 3 crates\nrunning the slow suite",
        "the output so far"
    );
    let item = s
        .waiting()
        .into_iter()
        .find(|i| matches!(i.kind, WaitingKind::Check { task: t, .. } if t == task))
        .expect("the builder hears of it in the list");
    assert!(matches!(
        item.kind,
        WaitingKind::Check {
            outcome: CheckOutcome::TimedOut,
            ..
        }
    ));
    assert!(matches!(
        s.task(task).unwrap().state,
        TaskState::Promoting(..)
    ));
    assert!(
        !delivered(
            &w,
            w.ceo,
            |i| matches!(i, InboxItem::Task { task: t } if *t == task)
        ),
        "the chief is not told it as a fault of the work"
    );

    // Check again runs the same command once more.
    w.orch.check_again(w.project, task).await.unwrap();
    w.until("the second run ran past its limit too", |s| {
        let runs = s
            .thread(Target::Task(task))
            .unwrap()
            .iter()
            .filter(|e| matches!(e.said, Said::Check(_)))
            .count();
        runs == 2 && stage(s, task) == Some(MergeStage::CheckStuck)
    })
    .await;

    // A program that is not there is the builder's too. A new command runs by itself.
    set(
        &w,
        check_main("no-such-program-x100 --all", Duration::from_secs(60)),
    );
    w.until("the new command could not start", |s| {
        s.merge_of(task)
            .and_then(|v| v.checked)
            .is_some_and(|r| matches!(&r.outcome, CheckOutcome::CouldNotRun { .. }))
    })
    .await;
    let s = w.state();
    assert_eq!(stage(&s, task), Some(MergeStage::CheckStuck));
    // A suite can exit 127 itself, so what is known is said, and the builder decides.
    let outcome = s
        .merge_of(task)
        .and_then(|v| v.checked)
        .unwrap()
        .outcome
        .words();
    assert!(
        outcome.starts_with(
            "could not run: exited 127: the command was not found, or the command itself exited \
             127; its last line: "
        ),
        "{outcome}"
    );
    assert!(
        s.waiting().iter().any(
            |i| matches!(&i.kind, WaitingKind::Check { task: t, outcome: o, .. } if *t == task && o.words() == outcome)
        ),
        "the item in the list says the same"
    );

    set(&w, check_main("true", Duration::from_secs(60)));
    w.until("a command that passes lets the merge land", |s| {
        matches!(s.task(task).map(|t| &t.state), Some(TaskState::Done(..)))
    })
    .await;
    assert!(
        w.state()
            .waiting()
            .iter()
            .all(|i| !matches!(i.kind, WaitingKind::Check { .. })),
        "the item left the list"
    );
    w.settle().await;
    w.finish().await;
}

/// The worker's steps before it writes the page: an ignore file and build output it names.
const BUILDS: &str = r##"
  { write = ".gitignore", content = "target/\n" },
  { write = "target/site.o", content = "built" },"##;

/// R12: a worktree holds build output only while its task is open. A worker whose task merges has
/// its ignored files removed from the task's worktree; its branch keeps the work.
#[tokio::test(flavor = "multi_thread")]
async fn an_idle_workers_build_output_goes_once_its_work_merges() {
    let script = script_with(FIRST, SECOND, BUILDS);
    let w = World::new(Setup::new(&script)).await;
    set(&w, SettingChange::MergeReview(Some(MergeReview::None)));
    let task = w.send("Ship it").await;
    w.until("the merge lands", |s| {
        matches!(s.task(task).map(|t| &t.state), Some(TaskState::Done(..)))
    })
    .await;
    let s = w.state();
    let worker = w.agent("Site");
    let written = self::task(&s, "Write the site");
    let worktree = task_worktree(&w.project_dir(), worker, written);
    assert!(
        !worktree.join("target").exists(),
        "the build output is gone"
    );
    let files = git(
        &w.project_dir(),
        &["ls-tree", "--name-only", &branch_of(&s, worker)],
    );
    assert!(files.contains("site.html"), "the work stays: {files}");
    assert!(files.contains(".gitignore"), "{files}");
    w.settle().await;
    w.finish().await;
}

/// The merge review script, but Tech hands the worker a second task before it accepts the first,
/// and the worker is still on the second when the first merges. The first turn that matches is
/// played, so these go before the script's own.
fn second_task_script() -> String {
    let busy = r#"[[turn]]
when = { start_pack_contains = "ROLE: Tech\n", input_contains = "Site written." }
steps = [
  { call = { delegate = { to = { child = "{{site.agent}}" }, task = { new = { title = "Write the notes", ask = "Notes.", attachments = [] } }, effort = "low" } }, save = "notes" },
  { call = { review = { task = "{{input:Report on}}", verdict = "accept" } } },
  { call = { wait = { on = { report = "{{notes.task}}" }, task = "{{input:Current task}}", progress = { note = "Notes next.", done = 50 } } } },
]

[[turn]]
when = { input_contains = "A task for you: Write the notes" }
steps = [{ stall = true }]

[[turn]]"#;
    script_with(FIRST, SECOND, BUILDS).replacen("[[turn]]", busy, 1)
}

/// Each task has a worktree of its own, so a task that merges while the worker holds another
/// frees its own build output, and the other task's worktree is left as it is.
#[tokio::test(flavor = "multi_thread")]
async fn a_workers_merged_task_frees_its_build_output_while_it_holds_another_task() {
    let script = second_task_script();
    let w = World::new(Setup::new(&script)).await;
    set(&w, SettingChange::MergeReview(Some(MergeReview::None)));
    w.send("Ship it").await;
    w.until("the worker's first task merges", |s| {
        s.tasks()
            .any(|t| t.task.title == "Write the site" && matches!(t.state, TaskState::Done(..)))
    })
    .await;
    let worker = w.agent("Site");
    w.until("the worker's branch for its second task is made", |s| {
        s.branches().any(|b| {
            b.worker == worker
                && s.task(b.task)
                    .is_some_and(|t| t.task.title == "Write the notes")
        })
    })
    .await;
    let s = w.state();
    let (written, notes) = (task(&s, "Write the site"), task(&s, "Write the notes"));
    assert_eq!(s.agent(worker).unwrap().open_tasks, vec![notes]);
    assert!(
        !task_worktree(&w.project_dir(), worker, written)
            .join("target/site.o")
            .exists(),
        "the merged task's build output is gone"
    );
    assert!(
        task_worktree(&w.project_dir(), worker, notes).exists(),
        "the open task's worktree stays"
    );
    w.finish().await;
}

/// A process the worker runs, a server it started say, may read its build output, so the output
/// stays while one runs. The worker's merge into its lead's branch is held so the process is
/// recorded, as the daemon records one, before the merge lands.
#[tokio::test(flavor = "multi_thread")]
async fn a_workers_build_output_stays_while_it_runs_a_process() {
    let script = script_with(FIRST, SECOND, BUILDS);
    let w = World::new(Setup::new(&script)).await;
    set(&w, SettingChange::MergeReview(Some(MergeReview::All)));
    w.send("Ship it").await;
    w.until("the worker's merge is held", |s| {
        s.tasks()
            .any(|t| t.task.title == "Write the site" && held_action(s, t.task.id).is_some())
    })
    .await;
    w.settle().await;
    let s = w.state();
    let (written, worker) = (task(&s, "Write the site"), agent(&s, "Site"));
    assert!(
        s.agent(worker)
            .unwrap()
            .open_tasks
            .iter()
            .all(|t| *t == written),
        "the worker has no other work open"
    );
    w.store
        .log
        .append(
            Actor::Agent(worker),
            ProjectEvent::ProcessStarted(Process {
                agent: worker,
                name: ProcessName("serve".into()),
                command: "python3 -m http.server".into(),
            }),
        )
        .unwrap();
    let action = held_action(&w.state(), written).unwrap();
    w.orch
        .decide(w.project, action, Decision::Approved)
        .await
        .unwrap();
    assert!(matches!(
        w.state().task(written).unwrap().state,
        TaskState::Done(..)
    ));
    let worktree = task_worktree(&w.project_dir(), worker, written);
    assert!(worktree.join("site.html").exists());
    assert!(
        worktree.join("target/site.o").exists(),
        "the build output stays while the worker runs a process"
    );
    w.finish().await;
}

/// R12: the repository's `AGENTS.md` on main is in the start pack of every role: the chief's, a
/// lead's and a worker's.
#[tokio::test(flavor = "multi_thread")]
async fn the_repositorys_rules_reach_every_roles_start_pack() {
    let script = script(FIRST);
    let w = World::new(Setup::new(&script)).await;
    commit_on_main(
        &w,
        "AGENTS.md",
        "# Rules\nRun the four checks before you report.\n",
        "The rules",
    );
    set(&w, SettingChange::MergeReview(Some(MergeReview::None)));
    let task = w.send("Ship it").await;
    w.until("the merge lands", |s| {
        matches!(s.task(task).map(|t| &t.state), Some(TaskState::Done(..)))
    })
    .await;
    let s = w.state();
    for role in ["Chief", "Tech", "Site"] {
        let driver = s.agent(agent(&s, role)).unwrap().drivers[0];
        let pack = w.orch.start_pack(w.project, driver).unwrap();
        assert!(
            pack.contains(
                "\nTHE REPOSITORY'S RULES (AGENTS.md on main; follow them in all your work \
                 here):\n# Rules\nRun the four checks before you report.\n"
            ),
            "{role}: {pack}"
        );
    }
    w.settle().await;
    w.finish().await;
}

/// A check is a build: it starts only while the disk has the daemon's floor free and the
/// project's build room above it, and starts once it has.
#[tokio::test(flavor = "multi_thread")]
async fn a_check_waits_for_the_disk_floor_and_the_build_room_and_starts_once_there_is_room() {
    let script = script(FIRST);
    let mut setup = Setup::new(&script);
    setup.settings = DaemonSettings {
        disk_floor: ByteCount::gib(20),
        ..setup.settings
    };
    let w = World::new(setup).await;
    let disk_free = |gib| {
        Some(Room {
            memory_free: ByteCount::gib(16),
            memory_total: ByteCount::gib(32),
            disk_free: ByteCount::gib(gib),
            disk_total: ByteCount::gib(1000),
        })
    };
    *w.room.lock().unwrap() = disk_free(500);
    set(&w, SettingChange::MergeReview(Some(MergeReview::None)));
    set(
        &w,
        check_main("no-such-program-x100", Duration::from_secs(60)),
    );
    let task = w.send("Ship it").await;
    w.until("the first command could not start", |s| {
        stage(s, task) == Some(MergeStage::CheckStuck)
    })
    .await;

    // Above the floor, below the floor and the build room: a new command does not start,
    // whether the lane's loop or a new spawn takes it up.
    *w.room.lock().unwrap() = disk_free(25);
    set(
        &w,
        SettingChange::Sandbox(SandboxSetup {
            build_room: Some(ByteCount::gib(10)),
            ..SandboxSetup::default()
        }),
    );
    set(&w, check_main("true", Duration::from_secs(60)));
    tokio::time::sleep(Duration::from_secs(2)).await;
    let s = w.state();
    assert_eq!(runs(&s, task).len(), 1, "the new command waits for room");
    assert_eq!(stage(&s, task), Some(MergeStage::Checking));

    *w.room.lock().unwrap() = disk_free(30);
    w.until(
        "the check runs once there is room and the merge lands",
        |s| matches!(s.task(task).map(|t| &t.state), Some(TaskState::Done(..))),
    )
    .await;
    let r = runs(&w.state(), task);
    assert_eq!(r.len(), 2);
    assert_eq!(r[1].outcome, CheckOutcome::Passed);
    w.settle().await;
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_check_runs_on_the_tree_the_merge_would_make() {
    let script = script(FIRST);
    let w = World::new(Setup::new(&script)).await;
    // It fails only where the page and the guard meet.
    let command = "if [ -f guard.txt ] && [ -f site.html ]; then echo 'the guard forbids the page'; exit 4; fi";
    set(&w, check_main(command, Duration::from_secs(60)));
    let task = held(&w).await;
    w.until("the check passed on the merge with main as it was", |s| {
        s.merge_of(task)
            .and_then(|v| v.checked)
            .is_some_and(|r| r.outcome.passed())
    })
    .await;
    // The builder puts the guard on main while the merge waits for review.
    let dir = w.project_dir();
    std::fs::write(dir.join("guard.txt"), "no pages\n").unwrap();
    git(&dir, &["add", "guard.txt"]);
    git(
        &dir,
        &[
            "-c",
            "user.name=b",
            "-c",
            "user.email=b@x",
            "commit",
            "-qm",
            "The builder's guard",
        ],
    );
    let guarded = head(&w);
    let action = held_action(&w.state(), task).unwrap();
    w.orch
        .decide(w.project, action, Decision::Approved)
        .await
        .unwrap();
    w.until("the merge made again on main fails its check", |s| {
        s.task(task).is_some_and(|t| t.conflict.is_some())
    })
    .await;
    let s = w.state();
    let runs: Vec<_> = s
        .thread(Target::Task(task))
        .unwrap()
        .iter()
        .filter_map(|e| match &e.said {
            Said::Check(r) => Some(r.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(runs.len(), 2);
    assert_eq!(
        runs[0].outcome,
        CheckOutcome::Passed,
        "the branch on old main"
    );
    assert_eq!(runs[1].outcome, CheckOutcome::Failed { exit: Some(4) });
    let files = git(&dir, &["ls-tree", "--name-only", &runs[1].commit.0]);
    assert!(
        files.contains("guard.txt") && files.contains("site.html"),
        "{files}"
    );
    assert_eq!(head(&w), guarded, "nothing landed");
    assert_eq!(s.action(action).unwrap().state, ActionState::Failed);
    // The guard is a file the merge does not touch, so the approval carried over; the pass on the
    // tree reviewed did not, and the check ran again on the tree the merge made again would make.
    assert_eq!(
        remade(&s, task)
            .iter()
            .map(|r| r.carries)
            .collect::<Vec<_>>(),
        vec![Carries::Same]
    );
    assert_ne!(runs[0].tree, runs[1].tree);
    w.settle().await;
    w.finish().await;
}

/// The check as the builder sets it, in `dir`, with the network or not, run under `limit`.
type CheckAs = (&'static str, bool, Duration);

/// The merge into main passes a check set `before` that adds a line to a file each time it really
/// runs, and is held for review; the builder changes the check to `after` and approves. How many
/// times it really ran by the time the merge landed.
async fn runs_when_the_check_changed_under_review(before: CheckAs, after: CheckAs) -> usize {
    let script = script(FIRST);
    let w = World::new(Setup::new(&script)).await;
    std::fs::create_dir(w.project_dir().join("web")).unwrap();
    commit_on_main(&w, "web/index.txt", "web\n", "A folder for the check");
    let count = w.dir.path().join("runs.txt");
    let counting = |(dir, network, limit): CheckAs| {
        SettingChange::Check(Some(CheckCommand {
            command: format!("echo ran >> {}", count.display()),
            dir: dir.into(),
            limit,
            network,
            gates: CheckGates::Main,
        }))
    };
    let ran = || {
        std::fs::read_to_string(&count)
            .unwrap_or_default()
            .lines()
            .count()
    };
    set(&w, counting(before));
    let task = held(&w).await;
    w.until("the check passed before the review", |s| {
        s.merge_of(task)
            .and_then(|v| v.checked)
            .is_some_and(|r| r.outcome.passed())
    })
    .await;
    assert_eq!(ran(), 1);
    set(&w, counting(after));
    let action = held_action(&w.state(), task).unwrap();
    w.orch
        .decide(w.project, action, Decision::Approved)
        .await
        .unwrap();
    w.until("the merge landed", |s| {
        s.task(task)
            .is_some_and(|t| matches!(t.state, TaskState::Done(..)))
    })
    .await;
    assert_eq!(merged_count(&w, task), 1);
    let runs = ran();
    w.settle().await;
    w.finish().await;
    runs
}

#[tokio::test(flavor = "multi_thread")]
async fn a_pass_without_the_network_does_not_count_for_the_check_with_it() {
    let limit = Duration::from_secs(60);
    assert_eq!(
        runs_when_the_check_changed_under_review(("", false, limit), ("", true, limit)).await,
        2
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_pass_with_the_network_does_not_count_for_the_check_without_it() {
    let limit = Duration::from_secs(60);
    assert_eq!(
        runs_when_the_check_changed_under_review(("", true, limit), ("", false, limit)).await,
        2
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_pass_in_another_directory_does_not_count() {
    let limit = Duration::from_secs(60);
    assert_eq!(
        runs_when_the_check_changed_under_review(("", false, limit), ("web", false, limit)).await,
        2
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_pass_counts_under_another_time_limit() {
    assert_eq!(
        runs_when_the_check_changed_under_review(
            ("", false, Duration::from_secs(60)),
            ("", false, Duration::from_secs(120)),
        )
        .await,
        1
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_merge_is_not_started_in_a_pause_and_a_running_check_is_let_end() {
    let script = script(FIRST);
    let w = World::new(Setup::new(&script)).await;
    set(&w, SettingChange::MergeReview(Some(MergeReview::None)));
    set(
        &w,
        check_main("sleep 2; echo done", Duration::from_secs(60)),
    );
    let before = head(&w);
    let task = w.send("Ship it").await;
    w.until("the check is running", |s| {
        stage(s, task) == Some(MergeStage::Checking)
    })
    .await;
    w.orch.pause(w.project).await.unwrap();
    w.until("the check ends in the pause and its result is kept", |s| {
        s.merge_of(task)
            .and_then(|v| v.checked)
            .is_some_and(|r| r.outcome.passed())
    })
    .await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    let s = w.state();
    assert!(matches!(
        s.task(task).unwrap().state,
        TaskState::Promoting(..)
    ));
    assert_eq!(head(&w), before, "nothing lands in the pause");
    w.orch.resume(w.project).await.unwrap();
    w.until("it lands on the resume", |s| {
        matches!(s.task(task).map(|t| &t.state), Some(TaskState::Done(..)))
    })
    .await;
    let checks = w
        .state()
        .thread(Target::Task(task))
        .unwrap()
        .iter()
        .filter(|e| matches!(e.said, Said::Check(_)))
        .count();
    assert_eq!(checks, 1, "the kept result counts: it is not run again");
    w.settle().await;
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_daemon_stopped_after_approve_lands_the_merge_once() {
    let script = script(FIRST);
    let mut w = World::new(Setup::new(&script)).await;
    let task = held(&w).await;
    w.settle().await;
    let action = held_action(&w.state(), task).unwrap();
    // The approval is in the log, as Approve writes it, and the daemon stops before the merge.
    w.store
        .log
        .append_all(approval_events(&w, task, action))
        .unwrap();
    let commit = candidate(&w.state(), task);
    w.restart().await;
    w.until("the merge lands after the restart", |s| {
        matches!(s.task(task).map(|t| &t.state), Some(TaskState::Done(..)))
    })
    .await;
    assert_eq!(head(&w), commit);
    assert_eq!(merged_count(&w, task), 1);
    assert_eq!(
        w.state().action(action).unwrap().state,
        ActionState::CarriedOut
    );
    w.settle().await;
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_merge_that_landed_before_its_record_is_recorded_once_and_not_merged_again() {
    let script = script(FIRST);
    let mut w = World::new(Setup::new(&script)).await;
    let task = held(&w).await;
    w.settle().await;
    let action = held_action(&w.state(), task).unwrap();
    w.store
        .log
        .append_all(approval_events(&w, task, action))
        .unwrap();
    // The daemon moved main to the merge and stopped before writing it down.
    let commit = candidate(&w.state(), task);
    git(&w.project_dir(), &["merge", "--ff-only", "-q", &commit]);
    w.restart().await;
    w.until("the landing is recorded", |s| {
        matches!(s.task(task).map(|t| &t.state), Some(TaskState::Done(..)))
    })
    .await;
    assert_eq!(head(&w), commit, "main was not merged twice");
    assert_eq!(merged_count(&w, task), 1);
    w.settle().await;
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_held_merge_whose_worker_is_retired_still_lands_on_approve() {
    let script = script(FIRST);
    let w = World::new(Setup::new(&script)).await;
    // Every merge waits: the worker's into its lead's branch is the first held.
    set(&w, SettingChange::MergeReview(Some(MergeReview::All)));
    w.send("Ship it").await;
    w.until("the worker's merge is held", |s| {
        s.tasks()
            .any(|t| t.task.title == "Write the site" && held_action(s, t.task.id).is_some())
    })
    .await;
    w.settle().await;
    let s = w.state();
    let written = self::task(&s, "Write the site");
    let (worker, tech) = (agent(&s, "Site"), agent(&s, "Tech"));
    assert!(
        s.holds_work(tech),
        "a lead with a merge on its way into its branch is at work, so no change retires it"
    );
    w.store
        .log
        .append(
            Actor::Daemon,
            ProjectEvent::Agent {
                agent: worker,
                event: AgentEvent::Retired,
            },
        )
        .unwrap();
    let action = held_action(&w.state(), written).unwrap();
    w.orch
        .decide(w.project, action, Decision::Approved)
        .await
        .unwrap();
    let s = w.state();
    assert!(matches!(
        s.task(written).unwrap().state,
        TaskState::Done(..)
    ));
    let lead = branch_of(&s, tech);
    assert!(git(&w.project_dir(), &["ls-tree", "--name-only", &lead]).contains("site.html"));
    w.finish().await;
}

/// A team where the check gates every merge: the lead accepts a report, waits on its merge into
/// its branch, and reports once it has landed; a merge that does not land sends the lead back to
/// waiting for the next report. The worker makes the page pass when its check sends it back.
fn every_merge_script() -> String {
    let toml = |s: &str| s.replace('\n', "\\n");
    format!(
        r#"
[harness]
name = "fake-review"

[[model]]
model = "fake-long"
context_window = 200000
cache_lifetime_secs = 604800
efforts = ["low", "medium", "high", "max"]
price = {{ input = 1.0, output = 5.0 }}

# The worker's task comes back with the end of its check's output: it fixes the page.
[[turn]]
when = {{ input_contains = "Its merge failed" }}
repeat = true
steps = [
  {{ sleep_ms = 300 }},
  {{ write = "site.html", content = "{second}" }},
  {{ call = {{ report = {{ task = "{{{{input:Task}}}}", outcome = "completed", summary = "Site fixed.", no_evidence = "This test has no browser." }} }} }},
]

[[turn]]
when = {{ input_contains = "A task for you: Write the site" }}
steps = [
  {{ write = "site.html", content = "{first}" }},
  {{ call = {{ report = {{ task = "{{{{input:Task}}}}", outcome = "completed", summary = "Site written.", no_evidence = "This test has no browser." }} }} }},
]

# The lead accepts a report and waits for its merge before it reports its own task.
[[turn]]
when = {{ start_pack_contains = "ROLE: Tech\n", input_contains = "Report on: " }}
repeat = true
steps = [
  {{ call = {{ review = {{ task = "{{{{input:Report on}}}}", verdict = "accept" }} }} }},
  {{ call = {{ wait = {{ on = {{ merge = "{{{{input:Report on}}}}" }}, task = "{{{{input:Current task}}}}", progress = {{ note = "The site's merge is checked.", done = 80 }} }} }} }},
]

[[turn]]
when = {{ start_pack_contains = "ROLE: Tech\n", input_contains = "It landed on main." }}
repeat = true
steps = [
  {{ call = {{ report = {{ task = "{{{{input:Current task}}}}", outcome = "completed", summary = "The site is built." }} }} }},
]

[[turn]]
when = {{ start_pack_contains = "ROLE: Tech\n", input_contains = "did not land on main" }}
repeat = true
steps = [
  {{ call = {{ wait = {{ on = {{ report = "{{{{input:Task}}}}" }}, task = "{{{{input:Current task}}}}", progress = {{ note = "The site went back to Site.", done = 50 }} }} }} }},
]

[[turn]]
when = {{ start_pack_contains = "ROLE: Chief\n", input_contains = "Ship it" }}
steps = [
  {{ call = {{ form_team = {{ leads = [{{ role = "Tech", charter = "Builds the site.", effort = {{ min = "low", max = "high" }}, budget = 5000000 }}] }} }}, save = "team" }},
  {{ call = {{ delegate = {{ to = {{ child = "{{{{team.Tech}}}}" }}, task = {{ new = {{ title = "Build the site", ask = "One page.", attachments = [] }} }}, effort = "low" }} }}, save = "site" }},
  {{ call = {{ wait = {{ on = {{ report = "{{{{site.task}}}}" }}, task = "{{{{input:Current task}}}}", progress = {{ note = "The site is with Tech.", done = 10 }} }} }} }},
]

[[turn]]
when = {{ start_pack_contains = "ROLE: Tech\n", input_contains = "A task for you: Build the site" }}
steps = [
  {{ call = {{ delegate = {{ to = {{ new_worker = {{ role = "Site", charter = "Writes the site." }} }}, task = {{ new = {{ title = "Write the site", ask = "One page.", attachments = [] }} }}, effort = "low" }} }}, save = "site" }},
  {{ call = {{ wait = {{ on = {{ report = "{{{{site.task}}}}" }}, task = "{{{{input:Current task}}}}", progress = {{ note = "The site is delegated.", done = 10 }} }} }} }},
]

[[turn]]
when = {{ start_pack_contains = "ROLE: Chief\n", input_contains = "The site is built." }}
repeat = true
steps = [
  {{ call = {{ review = {{ task = "{{{{input:Report on}}}}", verdict = "accept" }} }} }},
  {{ call = {{ report = {{ task = "{{{{input:Current task}}}}", outcome = "completed", summary = "Shipped." }} }} }},
]

[[turn]]
repeat = true
steps = [{{ text = "noted: {{{{input}}}}" }}]
"#,
        first = toml(FIRST),
        second = toml(SECOND),
    )
}

/// The check runs of `task`, oldest first.
fn runs(s: &ProjectState, task: TaskId) -> Vec<x100_core::review::CheckRun> {
    s.thread(Target::Task(task))
        .unwrap()
        .iter()
        .filter_map(|e| match &e.said {
            Said::Check(r) => Some(r.clone()),
            _ => None,
        })
        .collect()
}

/// The seq of the first event of `task` that `is` matches.
fn seq_of(w: &World, task: TaskId, is: impl Fn(&TaskEvent) -> bool) -> u64 {
    w.log()
        .iter()
        .find(|e| matches!(&e.event, ProjectEvent::Task { task: t, event } if *t == task && is(event)))
        .map(|e| e.seq.0)
        .expect("the event is in the log")
}

#[tokio::test(flavor = "multi_thread")]
async fn a_check_on_every_merge_tells_the_worker_why_and_its_lead_waits_for_the_work() {
    let script = every_merge_script();
    let w = World::new(Setup::new(&script)).await;
    set(&w, SettingChange::MergeReview(Some(MergeReview::None)));
    // The builder chose every merge.
    set(
        &w,
        check(
            "sleep 0.3; grep -q 'Fernleaf Farms' site.html || { echo 'test site::names_the_farm ... FAILED'; echo 'expected the farm in full'; exit 3; }",
            Duration::from_secs(60),
            CheckGates::Every,
        ),
    );
    let task = w.send("Ship it").await;
    w.until("the builder's task is merged into main", |s| {
        matches!(s.task(task).map(|t| &t.state), Some(TaskState::Done(..)))
    })
    .await;
    let s = w.state();
    let (written, built) = (
        self::task(&s, "Write the site"),
        self::task(&s, "Build the site"),
    );
    let (worker, tech) = (agent(&s, "Site"), agent(&s, "Tech"));

    // The worker's merge into its lead's branch failed its check, and the worker was told why.
    let first = &runs(&s, written)[0];
    assert_eq!(first.outcome, CheckOutcome::Failed { exit: Some(3) });
    let back = log_conflict(&w, written);
    assert!(
        back.contains("test site::names_the_farm ... FAILED"),
        "the worker is told the end of the output: {back}"
    );
    assert!(
        back.contains("merged into the branch of the agent that accepted it"),
        "{back}"
    );
    assert!(delivered(
        &w,
        worker,
        |i| matches!(i, InboxItem::Task { task: t } if *t == written)
    ));
    // Its lead was told the work did not reach its branch, and was never nudged for waiting.
    assert!(delivered(
        &w,
        tech,
        |i| matches!(i, InboxItem::NotMerged { task: t, why } if *t == written && why.contains("FAILED"))
    ));
    assert!(
        !delivered(&w, tech, |i| matches!(i, InboxItem::Nudge { .. })),
        "a lead that waits on a merge is not nudged"
    );
    // The lead reported only once its branch had the worker's fixed work.
    let landed = seq_of(&w, written, |e| matches!(e, TaskEvent::Merged { .. }));
    let reported = seq_of(&w, built, |e| matches!(e, TaskEvent::Reported(_)));
    assert!(
        landed < reported,
        "merged at {landed}, the lead reported at {reported}"
    );
    assert_eq!(
        read(&w.project_dir().join("site.html")).as_deref(),
        Some(SECOND)
    );

    // The pass on the worker's merge counts for the lead's and the chief's: the same tree.
    let fixed = &runs(&s, written)[1];
    assert_eq!(
        (fixed.outcome.clone(), fixed.reused.clone()),
        (CheckOutcome::Passed, None)
    );
    for t in [built, task] {
        let r = runs(&s, t);
        assert_eq!(r.len(), 1, "{t} is checked once");
        assert!(
            r[0].reused.is_some(),
            "{t} reuses a pass rather than running"
        );
        assert_eq!(
            r[0].tree, fixed.tree,
            "{t}'s merge makes the tree that passed"
        );
    }
    w.settle().await;
    w.finish().await;
}

/// What the latest `MergeFailed` of `task` said, from the log.
fn log_conflict(w: &World, task: TaskId) -> String {
    w.log()
        .iter()
        .find_map(|e| match &e.event {
            ProjectEvent::Task {
                task: t,
                event: TaskEvent::MergeFailed { conflict },
            } if *t == task => Some(conflict.clone()),
            _ => None,
        })
        .expect("its merge failed")
}

/// The page as the worker rewrites it after a send back: its third line changed and a line added.
const THIRD: &str = "<html>\n<h1>Welcome</h1>\n<p>Fernleaf Farms</p>\n<p>Open daily</p>\n</html>\n";

/// Comments `body` on line `line` of `task`'s merge made ready now, and returns where it landed.
async fn comment_on(
    w: &World,
    task: TaskId,
    file: &str,
    line: u32,
    removed: bool,
    body: &str,
) -> x100_core::comment::Line {
    let commit = candidate(&w.state(), task);
    let id = w
        .orch
        .comment(
            w.project,
            Target::Task(task),
            body.into(),
            None,
            Some(LineRef {
                file: file.into(),
                line,
                commit: x100_core::git::CommitId(commit),
                removed,
            }),
        )
        .await
        .unwrap();
    let s = w.state();
    let c = s
        .thread(Target::Task(task))
        .unwrap()
        .iter()
        .find_map(|e| e.comment().filter(|c| c.id == id))
        .cloned()
        .unwrap();
    *c.at.expect("on a line")
}

#[tokio::test(flavor = "multi_thread")]
async fn a_line_reaches_its_writer_through_any_of_its_tasks_merges() {
    let script = script_with(FIRST, THIRD, "");
    let w = World::new(Setup::new(&script)).await;
    let task = held(&w).await;
    w.settle().await;
    let s = w.state();
    let (worker, written) = (agent(&s, "Site"), self::task(&s, "Write the site"));
    let first = candidate(&s, task);
    comment_on(&w, task, "site.html", 3, false, "Name the farm in full.").await;
    // The worker answers on the line first, so its task comes back to it on a turn of its own.
    w.until("the worker answers on the line", |s| {
        s.thread(Target::Task(task)).unwrap().iter().any(|e| {
            e.comment()
                .is_some_and(|c| c.by == x100_core::party::Party::Agent(worker))
        })
    })
    .await;
    w.orch
        .send_back(w.project, task, "One change.".into())
        .await
        .unwrap();
    w.until("the change comes back up to a new held merge", |s| {
        held_action(s, task).is_some() && candidate(s, task) != first
    })
    .await;
    w.settle().await;
    let s = w.state();
    for t in [written, self::task(&s, "Build the site")] {
        assert_eq!(s.task(t).unwrap().merges.len(), 2, "{t} merged twice");
    }
    // Line 2 was written in the worker's first pass, line 4 in its second: both are its.
    for (line, text) in [(2, "<h1>Welcome</h1>"), (4, "<p>Open daily</p>")] {
        let at = comment_on(&w, task, "site.html", line, false, "Why this?").await;
        assert_eq!(at.text, text);
        let wrote = at.writer.expect("the history names its writer");
        assert_eq!(
            (wrote.agent, wrote.task),
            (worker, written),
            "line {line} goes to the worker that wrote it"
        );
    }
    w.settle().await;
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_comment_on_a_removed_line_reaches_the_agent_whose_task_removed_it() {
    // The worker rewrites the README the project began with, without its second line.
    let before = r##"
  { write = "README.md", content = "# Fernleaf\n" },"##;
    let script = script_with(FIRST, SECOND, before);
    let w = World::new(Setup::new(&script)).await;
    let dir = w.project_dir();
    std::fs::write(
        dir.join("README.md"),
        "# Fernleaf\nA plant shop.\nOpen daily.\n",
    )
    .unwrap();
    git(&dir, &["add", "README.md"]);
    git(
        &dir,
        &[
            "-c",
            "user.name=b",
            "-c",
            "user.email=b@x",
            "commit",
            "-qm",
            "The builder's README",
        ],
    );
    let task = held(&w).await;
    w.settle().await;
    let s = w.state();
    let (worker, written) = (agent(&s, "Site"), self::task(&s, "Write the site"));
    let diff = w.orch.merge_diff(w.project, task, 0).await.unwrap();
    let readme = diff.files.iter().find(|f| f.path == "README.md").unwrap();
    let FileBody::Hunks(hunks) = &readme.body else {
        panic!("its lines are shown");
    };
    let gone = hunks
        .iter()
        .flat_map(|h| &h.lines)
        .find(|l| l.kind == LineKind::Removed && l.text == "A plant shop.")
        .expect("the removed line is in the diff");
    assert_eq!(gone.old, Some(2));

    let at = comment_on(&w, task, "README.md", 2, true, "Why did this go?").await;
    assert_eq!(at.text, "A plant shop.");
    assert!(at.around.contains(">    2 A plant shop."), "{}", at.around);
    let removed = at
        .removed
        .clone()
        .expect("a removed line names what removed it");
    let wrote = at.writer.expect("the history names who removed it");
    assert_eq!((wrote.agent, wrote.task), (worker, written));
    let files = git(&dir, &["show", "--name-only", "--format=", &removed.0]);
    assert!(files.contains("README.md"), "{files}");
    assert!(delivered(&w, worker, |i| matches!(
        i,
        InboxItem::Comment { .. }
    )));
    // A line the merge keeps is not one it removes.
    let commit = candidate(&w.state(), task);
    let refused = w
        .orch
        .comment(
            w.project,
            Target::Task(task),
            "x".into(),
            None,
            Some(LineRef {
                file: "README.md".into(),
                line: 1,
                commit: x100_core::git::CommitId(commit),
                removed: true,
            }),
        )
        .await;
    assert!(refused.is_err(), "{refused:?}");
    // Send back reopens the task that removed it, as for a line it wrote.
    w.orch
        .send_back(w.project, task, String::new())
        .await
        .unwrap();
    assert!(matches!(
        w.state().task(written).unwrap().state,
        TaskState::InProgress(_)
    ));
    w.finish().await;
}

/// Two leads, each with a worker that writes a file of its own, and whose merges into the leads'
/// branches are checked.
fn two_leads_script() -> String {
    let lead = |role: &str, task: &str, part: &str| {
        format!(
            r#"
[[turn]]
when = {{ start_pack_contains = "ROLE: {role}\n", input_contains = "A task for you: {task}" }}
steps = [
  {{ call = {{ delegate = {{ to = {{ new_worker = {{ role = "{role} worker", charter = "Writes." }} }}, task = {{ new = {{ title = "Write the {part}", ask = "One file.", attachments = [] }} }}, effort = "low" }} }}, save = "part" }},
  {{ call = {{ wait = {{ on = {{ report = "{{{{part.task}}}}" }}, task = "{{{{input:Current task}}}}", progress = {{ note = "Delegated.", done = 10 }} }} }} }},
]

[[turn]]
when = {{ start_pack_contains = "ROLE: {role}\n", input_contains = "Report on: " }}
steps = [
  {{ call = {{ review = {{ task = "{{{{input:Report on}}}}", verdict = "accept" }} }} }},
  {{ call = {{ wait = {{ on = {{ merge = "{{{{input:Report on}}}}" }}, task = "{{{{input:Current task}}}}", progress = {{ note = "Merging.", done = 80 }} }} }} }},
]

[[turn]]
when = {{ input_contains = "A task for you: Write the {part}" }}
steps = [
  {{ write = "{part}.txt", content = "The {part}." }},
  {{ call = {{ report = {{ task = "{{{{input:Task}}}}", outcome = "completed", summary = "The {part} is written.", no_evidence = "This test has no browser." }} }} }},
]
"#
        )
    };
    format!(
        r#"
[harness]
name = "fake-review"

[[model]]
model = "fake-long"
context_window = 200000
cache_lifetime_secs = 604800
efforts = ["low", "medium", "high", "max"]
price = {{ input = 1.0, output = 5.0 }}

[[turn]]
when = {{ start_pack_contains = "ROLE: Chief\n", input_contains = "Ship it" }}
steps = [
  {{ call = {{ form_team = {{ leads = [{{ role = "Tech", charter = "Builds the site.", effort = {{ min = "low", max = "high" }}, budget = 5000000 }}, {{ role = "Copy", charter = "Writes the words.", effort = {{ min = "low", max = "high" }}, budget = 5000000 }}] }} }}, save = "team" }},
  {{ call = {{ delegate = {{ to = {{ child = "{{{{team.Tech}}}}" }}, task = {{ new = {{ title = "Build the site", ask = "One page.", attachments = [] }} }}, effort = "low" }} }}, save = "site" }},
  {{ call = {{ delegate = {{ to = {{ child = "{{{{team.Copy}}}}" }}, task = {{ new = {{ title = "Write the words", ask = "The copy.", attachments = [] }} }}, effort = "low" }} }} }},
  {{ call = {{ wait = {{ on = {{ report = "{{{{site.task}}}}" }}, task = "{{{{input:Current task}}}}", progress = {{ note = "With the leads.", done = 10 }} }} }} }},
]
{tech}
{copy}
[[turn]]
repeat = true
steps = [{{ text = "noted: {{{{input}}}}" }}]
"#,
        tech = lead("Tech", "Build the site", "site"),
        copy = lead("Copy", "Write the words", "copy"),
    )
}

#[tokio::test(flavor = "multi_thread")]
async fn checks_of_merges_into_different_branches_run_side_by_side() {
    let script = two_leads_script();
    let w = World::new(Setup::new(&script)).await;
    set(&w, SettingChange::MergeReview(Some(MergeReview::None)));
    // Each run writes when it starts and ends where the test reads it: the in-process daemon
    // runs checks without a sandbox.
    let times = w.dir.path().join("times");
    std::fs::create_dir_all(&times).unwrap();
    let command = format!(
        "f={}/$(ls *.txt); date +%s%N > $f.start; sleep 1.5; date +%s%N > $f.end",
        times.display()
    );
    set(
        &w,
        check(&command, Duration::from_secs(60), CheckGates::Every),
    );
    w.send("Ship it").await;
    w.until("both workers' merges have landed", |s| {
        ["Write the site", "Write the copy"].iter().all(|t| {
            s.tasks()
                .any(|r| r.task.title == *t && matches!(r.state, TaskState::Done(..)))
        })
    })
    .await;
    let read_ns = |name: &str| -> u128 {
        std::fs::read_to_string(times.join(name))
            .unwrap_or_else(|e| panic!("{name}: {e}"))
            .trim()
            .parse()
            .unwrap()
    };
    let (site, copy) = (
        (read_ns("site.txt.start"), read_ns("site.txt.end")),
        (read_ns("copy.txt.start"), read_ns("copy.txt.end")),
    );
    assert!(
        site.0 < copy.1 && copy.0 < site.1,
        "the two checks overlap in time: site {site:?}, copy {copy:?}"
    );
    w.finish().await;
}

/// One lead with two workers, whose reports it accepts together once both have come, so their
/// merges into its branch are underway at once.
fn one_lead_two_workers_script() -> String {
    let worker = |part: &str| {
        format!(
            r#"
[[turn]]
when = {{ input_contains = "A task for you: Write the {part}" }}
steps = [
  {{ write = "{part}.txt", content = "The {part}." }},
  {{ call = {{ report = {{ task = "{{{{input:Task}}}}", outcome = "completed", summary = "The {part} is written.", no_evidence = "This test has no browser." }} }} }},
]
"#
        )
    };
    format!(
        r#"
[harness]
name = "fake-review"

[[model]]
model = "fake-long"
context_window = 200000
cache_lifetime_secs = 604800
efforts = ["low", "medium", "high", "max"]
price = {{ input = 1.0, output = 5.0 }}

[[turn]]
when = {{ start_pack_contains = "ROLE: Chief\n", input_contains = "Ship it" }}
steps = [
  {{ call = {{ form_team = {{ leads = [{{ role = "Tech", charter = "Builds the site.", effort = {{ min = "low", max = "high" }}, budget = 5000000 }}] }} }}, save = "team" }},
  {{ call = {{ delegate = {{ to = {{ child = "{{{{team.Tech}}}}" }}, task = {{ new = {{ title = "Build the site", ask = "One page.", attachments = [] }} }}, effort = "low" }} }}, save = "site" }},
  {{ call = {{ wait = {{ on = {{ report = "{{{{site.task}}}}" }}, task = "{{{{input:Current task}}}}", progress = {{ note = "With Tech.", done = 10 }} }} }} }},
]

[[turn]]
when = {{ start_pack_contains = "ROLE: Tech\n", input_contains = "A task for you: Build the site" }}
steps = [
  {{ call = {{ delegate = {{ to = {{ new_worker = {{ role = "Site", charter = "Writes." }} }}, task = {{ new = {{ title = "Write the site", ask = "One file.", attachments = [] }} }}, effort = "low" }} }}, save = "site" }},
  {{ call = {{ delegate = {{ to = {{ new_worker = {{ role = "Copy", charter = "Writes." }} }}, task = {{ new = {{ title = "Write the copy", ask = "One file.", attachments = [] }} }}, effort = "low" }} }}, save = "copy" }},
  {{ call = {{ wait = {{ on = {{ report = "{{{{site.task}}}}" }}, task = "{{{{input:Current task}}}}", progress = {{ note = "Delegated.", done = 10 }} }} }} }},
]

# Both reports are in: accept both, so both merges are underway into this branch at once.
[[turn]]
when = {{ start_pack_contains = "ROLE: Tech\n", input_contains = "The copy is written." }}
steps = [
  {{ call = {{ review = {{ task = "{{{{site.task}}}}", verdict = "accept" }} }} }},
  {{ call = {{ review = {{ task = "{{{{copy.task}}}}", verdict = "accept" }} }} }},
  {{ call = {{ wait = {{ on = {{ merge = "{{{{copy.task}}}}" }}, task = "{{{{input:Current task}}}}", progress = {{ note = "Merging.", done = 80 }} }} }} }},
]

[[turn]]
when = {{ start_pack_contains = "ROLE: Tech\n", input_contains = "The site is written." }}
steps = [
  {{ call = {{ wait = {{ on = {{ report = "{{{{copy.task}}}}" }}, task = "{{{{input:Current task}}}}", progress = {{ note = "The copy is still coming.", done = 40 }} }} }} }},
]
{site}
{copy}
[[turn]]
repeat = true
steps = [{{ text = "noted: {{{{input}}}}" }}]
"#,
        site = worker("site"),
        copy = worker("copy"),
    )
}

#[tokio::test(flavor = "multi_thread")]
async fn checks_of_merges_into_the_same_branch_run_one_after_another_on_what_landed() {
    let script = one_lead_two_workers_script();
    let w = World::new(Setup::new(&script)).await;
    set(&w, SettingChange::MergeReview(Some(MergeReview::None)));
    let times = w.dir.path().join("times");
    std::fs::create_dir_all(&times).unwrap();
    // Named for the files the merge holds: one, then both.
    let command = format!(
        "f={}/$(ls *.txt | tr -d '\\n'); date +%s%N > $f.start; sleep 1; date +%s%N > $f.end",
        times.display()
    );
    set(
        &w,
        check(&command, Duration::from_secs(60), CheckGates::Every),
    );
    w.send("Ship it").await;
    w.until("both workers' merges have landed", |s| {
        ["Write the site", "Write the copy"].iter().all(|t| {
            s.tasks()
                .any(|r| r.task.title == *t && matches!(r.state, TaskState::Done(..)))
        })
    })
    .await;
    let s = w.state();
    for t in ["Write the site", "Write the copy"] {
        let r = runs(&s, self::task(&s, t));
        assert_eq!(
            r.len(),
            1,
            "{t} is checked once, never on a merge the other made stale: {r:?}"
        );
    }
    let read = |n: &str| -> u128 {
        std::fs::read_to_string(times.join(n))
            .unwrap_or_else(|e| panic!("{n}: {e}"))
            .trim()
            .parse()
            .unwrap()
    };
    let mut ran: Vec<(String, u128, u128)> = std::fs::read_dir(&times)
        .unwrap()
        .filter_map(|e| {
            let name = e.unwrap().file_name().into_string().unwrap();
            let stem = name.strip_suffix(".start")?.to_owned();
            Some((stem.clone(), read(&name), read(&format!("{stem}.end"))))
        })
        .collect();
    ran.sort_by_key(|r| r.1);
    assert_eq!(ran.len(), 2, "{ran:?}");
    assert!(ran[0].2 <= ran[1].1, "one after another: {ran:?}");
    // The later check ran on the merge made on what the earlier one landed: both files.
    assert_eq!(ran[1].0, "copy.txtsite.txt", "{ran:?}");
    w.finish().await;
}

/// The README the builder puts on main before the work, the worker's rewrite of its second line,
/// and main's edit of its fourth while the merge waits: a line among the three read around the
/// worker's change, two lines off, so the merge made again on it still merges cleanly.
const README: &str = "# Fernleaf\nA plant shop.\nOpen daily.\nIn the valley.\n";
const README_ON_MAIN: &str = "# Fernleaf\nA plant shop.\nOpen daily.\nBy the river.\n";
const README_REWRITE: &str = r##"
  { write = "README.md", content = "# Fernleaf\nA farm shop.\nOpen daily.\nIn the valley.\n" },"##;

/// The worker's README rewrite and page, held for review into main, with the README on main
/// first.
async fn held_with_readme() -> (World, TaskId) {
    let script = script_with(FIRST, SECOND, README_REWRITE);
    let w = World::new(Setup::new(&script)).await;
    commit_on_main(&w, "README.md", README, "The builder's README");
    let task = held(&w).await;
    w.settle().await;
    (w, task)
}

/// The merge actions ever proposed for `task`.
fn merge_actions(s: &ProjectState, task: TaskId) -> Vec<ActionId> {
    s.actions()
        .filter(|a| a.action.request == Request::Merge { task })
        .map(|a| a.action.id)
        .collect()
}

fn remade(s: &ProjectState, task: TaskId) -> Vec<x100_core::review::Remade> {
    s.thread(Target::Task(task))
        .unwrap()
        .iter()
        .filter_map(|e| match &e.said {
            Said::Remade(r) => Some(r.clone()),
            _ => None,
        })
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn an_approved_merge_made_again_with_another_change_is_held_again_and_lands_once_approved() {
    let (w, task) = held_with_readme().await;
    let reviewed = candidate(&w.state(), task);
    let first = held_action(&w.state(), task).unwrap();
    // Main moves while the merge waits: a line the builder read around the change is edited.
    let moved = commit_on_main(&w, "README.md", README_ON_MAIN, "Main moves");
    w.orch
        .decide(w.project, first, Decision::Approved)
        .await
        .unwrap();
    w.until("the merge made again is held for review again", |s| {
        held_action(s, task).is_some_and(|a| a != first)
    })
    .await;
    let s = w.state();
    assert_eq!(head(&w), moved, "nothing landed on the approval");
    assert!(matches!(
        s.task(task).unwrap().state,
        TaskState::Promoting(..)
    ));
    assert_eq!(s.action(first).unwrap().state, ActionState::Failed);
    let again = candidate(&s, task);
    assert_ne!(again, reviewed);
    let r = remade(&s, task);
    assert_eq!(r.len(), 1);
    assert_eq!(
        (&r[0].commit.0, r[0].carries, r[0].moved),
        (&again, Carries::Different, Some(1))
    );
    // It is in the list again, and the builder reads the new diff, against main as it moved.
    let second = held_action(&s, task).unwrap();
    assert!(
        s.waiting()
            .iter()
            .any(|i| matches!(i.kind, WaitingKind::Merge { action, .. } if action == second)),
        "the merge held again is in the list"
    );
    let diff = w.orch.merge_diff(w.project, task, 0).await.unwrap();
    assert_eq!(
        (diff.base.0.as_str(), diff.commit.0.as_str()),
        (moved.as_str(), again.as_str())
    );
    // The spent approval cannot be given twice.
    assert!(
        w.orch
            .decide(w.project, first, Decision::Approved)
            .await
            .is_err()
    );
    assert_eq!(head(&w), moved);
    w.orch
        .decide(w.project, second, Decision::Approved)
        .await
        .unwrap();
    let s = w.state();
    assert!(matches!(s.task(task).unwrap().state, TaskState::Done(..)));
    assert_eq!(
        head(&w),
        again,
        "the change approved the second time is what landed"
    );
    assert_eq!(merged_count(&w, task), 1);
    let mut proposed = merge_actions(&s, task);
    proposed.sort();
    let mut expected = vec![first, second];
    expected.sort();
    assert_eq!(proposed, expected, "held twice, once per candidate");
    w.settle().await;
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_approved_merge_made_again_with_the_same_change_lands_once_and_says_main_moved() {
    let (w, task) = held_with_readme().await;
    let reviewed = candidate(&w.state(), task);
    let action = held_action(&w.state(), task).unwrap();
    let moved = commit_on_main(&w, "other.txt", "beside the work\n", "Main moves elsewhere");
    w.orch
        .decide(w.project, action, Decision::Approved)
        .await
        .unwrap();
    w.until("the merge lands", |s| {
        matches!(s.task(task).map(|t| &t.state), Some(TaskState::Done(..)))
    })
    .await;
    let s = w.state();
    let landed = head(&w);
    assert_ne!(landed, reviewed, "made again on main as it moved");
    assert_eq!(
        git(&w.project_dir(), &["rev-parse", &format!("{landed}^1")]).trim(),
        moved
    );
    assert_eq!(merged_count(&w, task), 1);
    assert_eq!(merge_actions(&s, task), vec![action], "never held again");
    assert_eq!(s.action(action).unwrap().state, ActionState::CarriedOut);
    let r = remade(&s, task);
    assert_eq!(
        (&r[0].commit.0, r[0].carries, r[0].moved),
        (&landed, Carries::Same, Some(1))
    );
    assert_eq!(
        r[0].words("main"),
        "made again on main, which had moved 1 commit since the review: it carries the change \
         approved, so the approval holds"
    );
    w.settle().await;
    w.finish().await;
}

/// Two workers' merges into their lead's branch, both held under every merge, approved one after
/// the other in `order`: the second was made on the branch before the first landed, so it is made
/// again on it, and lands on the approval given because it carries the change approved.
async fn two_held_merges_approved_in_turn(order: [&str; 2]) {
    let script = one_lead_two_workers_script();
    let w = World::new(Setup::new(&script)).await;
    set(&w, SettingChange::MergeReview(Some(MergeReview::All)));
    w.send("Ship it").await;
    w.until("both workers' merges are held", |s| {
        ["Write the site", "Write the copy"].iter().all(|t| {
            s.tasks()
                .any(|r| r.task.title == *t && held_action(s, r.task.id).is_some())
        })
    })
    .await;
    w.settle().await;
    let s = w.state();
    let [a, b] = order.map(|t| self::task(&s, t));
    let reviewed_b = candidate(&s, b);
    let tech = agent(&s, "Tech");
    let branch = branch_of(&s, tech);
    for t in [a, b] {
        let action = held_action(&w.state(), t).unwrap();
        w.orch
            .decide(w.project, action, Decision::Approved)
            .await
            .unwrap();
        w.until("it lands", |s| {
            matches!(s.task(t).map(|r| &r.state), Some(TaskState::Done(..)))
        })
        .await;
    }
    let s = w.state();
    let dir = w.project_dir();
    let landed_a = s.task(a).unwrap().merged.clone().unwrap();
    let landed_b = s.task(b).unwrap().merged.clone().unwrap();
    assert_ne!(landed_b.0, reviewed_b);
    assert_eq!(
        git(&dir, &["rev-parse", &format!("{}^1", landed_b.0)]).trim(),
        landed_a.0,
        "{order:?}: the second landed on the first"
    );
    let files = git(&dir, &["ls-tree", "--name-only", &branch]);
    assert!(
        files.contains("site.txt") && files.contains("copy.txt"),
        "{files}"
    );
    assert_eq!(merge_actions(&s, b).len(), 1, "{order:?}: never held again");
    let r = remade(&s, b);
    assert_eq!(
        r.iter().map(|r| (r.carries, r.moved)).collect::<Vec<_>>(),
        vec![(Carries::Same, Some(1))],
        "{order:?}"
    );
    assert!(
        remade(&s, a).is_empty(),
        "{order:?}: the first was not made again"
    );
    w.settle().await;
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn two_held_merges_into_one_branch_approved_site_first_land_one_on_the_other() {
    two_held_merges_approved_in_turn(["Write the site", "Write the copy"]).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn two_held_merges_into_one_branch_approved_copy_first_land_one_on_the_other() {
    two_held_merges_approved_in_turn(["Write the copy", "Write the site"]).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_daemon_stopped_between_the_merge_made_again_and_its_new_hold_holds_it_on_the_next_start()
{
    let (mut w, task) = held_with_readme().await;
    let first = held_action(&w.state(), task).unwrap();
    let reviewed = candidate(&w.state(), task);
    let moved = commit_on_main(&w, "README.md", README_ON_MAIN, "Main moves");
    // Approve is in the log, the merge was made again on main as it moved, and the daemon
    // stopped before comparing it with what was approved.
    w.store
        .log
        .append_all(approval_events(&w, task, first))
        .unwrap();
    let dir = w.project_dir();
    let scratch = w.dir.path().join("remade");
    let at = scratch.display().to_string();
    git(&dir, &["worktree", "add", "-q", "--detach", &at, &moved]);
    let work = format!("{reviewed}^2");
    git(
        &scratch,
        &[
            "-c",
            "user.name=x100",
            "-c",
            "user.email=x100@localhost",
            "merge",
            "--no-ff",
            "-q",
            "-m",
            "x100: merge",
            &work,
        ],
    );
    let again = git(&scratch, &["rev-parse", "HEAD"]).trim().to_owned();
    git(&dir, &["worktree", "remove", "--force", &at]);
    w.store
        .log
        .append(
            Actor::Daemon,
            ProjectEvent::MergePrepared {
                task,
                commit: CommitId(again.clone()),
            },
        )
        .unwrap();
    w.restart().await;
    w.until("the merge made again is held for review again", |s| {
        held_action(s, task).is_some_and(|a| a != first)
    })
    .await;
    let s = w.state();
    assert_eq!(head(&w), moved, "nothing landed");
    assert_eq!(
        candidate(&s, task),
        again,
        "held on the merge made before the stop"
    );
    assert_eq!(s.action(first).unwrap().state, ActionState::Failed);
    assert_eq!(
        remade(&s, task)
            .iter()
            .map(|r| r.carries)
            .collect::<Vec<_>>(),
        vec![Carries::Different]
    );
    w.settle().await;
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_approval_an_earlier_build_recorded_without_its_change_is_asked_for_again() {
    let script = script(FIRST);
    let mut w = World::new(Setup::new(&script)).await;
    let before = head(&w);
    let task = held(&w).await;
    w.settle().await;
    let first = held_action(&w.state(), task).unwrap();
    let reviewed = candidate(&w.state(), task);
    // As R7's first two rounds wrote Approve: the decision alone, with no change it is of.
    w.store
        .log
        .append(
            Actor::Builder,
            ProjectEvent::Action {
                action: first,
                event: ActionEvent::Approved,
            },
        )
        .unwrap();
    w.restart().await;
    w.until("the merge is held for review again", |s| {
        held_action(s, task).is_some_and(|a| a != first)
    })
    .await;
    let s = w.state();
    assert_eq!(
        head(&w),
        before,
        "nothing landed on an approval of no known change"
    );
    assert_eq!(s.action(first).unwrap().state, ActionState::Failed);
    assert_eq!(
        remade(&s, task)
            .iter()
            .map(|r| r.carries)
            .collect::<Vec<_>>(),
        vec![Carries::Unrecorded]
    );
    let second = held_action(&s, task).unwrap();
    w.orch
        .decide(w.project, second, Decision::Approved)
        .await
        .unwrap();
    assert_eq!(
        head(&w),
        reviewed,
        "approved again, it lands as it was shown"
    );
    assert_eq!(merged_count(&w, task), 1);
    w.settle().await;
    w.finish().await;
}

/// What the lead's accept of the worker's report answered, from its transcript.
fn accept_reply(w: &World) -> String {
    let lead = w.agent("Tech");
    let items: Vec<_> = w
        .store
        .transcripts
        .read(lead, None, 1_000)
        .unwrap()
        .into_iter()
        .map(|(_, e)| e.item)
        .collect();
    let call = items
        .iter()
        .find_map(|i| match i {
            x100_core::transcript::Item::ToolCall { call, name, .. } if name == "review" => {
                Some(call.clone())
            }
            _ => None,
        })
        .expect("the lead reviewed");
    items
        .into_iter()
        .find_map(|i| match i {
            x100_core::transcript::Item::ToolResult {
                call: c, output, ..
            } if c == call => Some(output),
            _ => None,
        })
        .expect("its reply")
}

#[tokio::test(flavor = "multi_thread")]
async fn an_accept_whose_merge_landed_says_so_and_does_not_say_to_wait() {
    for check in [None, Some(CheckGates::Main)] {
        let script = script(FIRST);
        let w = World::new(Setup::new(&script)).await;
        set(&w, SettingChange::MergeReview(Some(MergeReview::None)));
        if let Some(gates) = check {
            set(&w, self::check("true", Duration::from_secs(60), gates));
        }
        let task = w.send("Ship it").await;
        w.until("the work reached main", |s| {
            s.task(task)
                .is_some_and(|t| matches!(t.state, TaskState::Done(..)))
        })
        .await;
        let written = self::task(&w.state(), "Write the site");
        let merged = w.state().task(written).unwrap().merged.clone().unwrap();
        let reply = accept_reply(&w);
        assert!(
            reply.contains(&format!("\"merged\":\"{}\"", merged.0)),
            "{check:?}: {reply}"
        );
        assert!(!reply.contains("`wait`"), "{check:?}: {reply}");
        w.settle().await;
        w.finish().await;
    }
    // A merge whose check runs after the accept has not landed when it answers: then it says to
    // wait.
    let script = every_merge_script();
    let w = World::new(Setup::new(&script)).await;
    set(&w, SettingChange::MergeReview(Some(MergeReview::None)));
    set(
        &w,
        check("true", Duration::from_secs(60), CheckGates::Every),
    );
    let task = w.send("Ship it").await;
    w.until("the work reached main", |s| {
        s.task(task)
            .is_some_and(|t| matches!(t.state, TaskState::Done(..)))
    })
    .await;
    let reply = accept_reply(&w);
    assert!(!reply.contains("\"merged\""), "{reply}");
    assert!(reply.contains("first `wait` on `merge`"), "{reply}");
    w.settle().await;
    w.finish().await;
}

/// What `found` gives, looked for every 50 milliseconds for up to thirty seconds.
async fn eventually<T>(what: &str, found: impl Fn() -> Option<T>) -> T {
    for _ in 0..600 {
        if let Some(t) = found() {
            return t;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("timed out waiting until {what}");
}

/// The merge into main is checked by a command that writes its process id and would sleep for a
/// minute; while it runs, the builder changes the check to `then`. What the check's file then
/// holds, once the merge landed, and whether the first command's process is gone.
async fn a_running_check_changed_to(then: Option<&str>) -> (World, TaskId, String) {
    let script = script(FIRST);
    let w = World::new(Setup::new(&script)).await;
    let marks = w.dir.path().join("marks.txt");
    let pid = w.dir.path().join("old.pid");
    set(&w, SettingChange::MergeReview(Some(MergeReview::None)));
    set(
        &w,
        check_main(
            &format!(
                "echo $$ > {}; sleep 60; echo old >> {}",
                pid.display(),
                marks.display()
            ),
            Duration::from_secs(120),
        ),
    );
    let task = w.send("Ship it").await;
    let old = eventually("the first command runs", || {
        std::fs::read_to_string(&pid)
            .ok()?
            .trim()
            .parse::<u32>()
            .ok()
    })
    .await;
    let started = std::time::Instant::now();
    set(
        &w,
        match then {
            Some(command) => check_main(
                &format!("{command} >> {}", marks.display()),
                Duration::from_secs(120),
            ),
            None => SettingChange::Check(None),
        },
    );
    w.until("the merge landed", |s| {
        s.task(task)
            .is_some_and(|t| matches!(t.state, TaskState::Done(..)))
    })
    .await;
    eventually("the first command's process is gone", || {
        (!std::path::Path::new(&format!("/proc/{old}")).exists()).then_some(())
    })
    .await;
    assert!(
        started.elapsed() < Duration::from_secs(30),
        "nothing waited for the first command's minute: {:?}",
        started.elapsed()
    );
    let marks = std::fs::read_to_string(&marks).unwrap_or_default();
    (w, task, marks)
}

#[tokio::test(flavor = "multi_thread")]
async fn a_running_check_whose_command_changed_is_stopped_and_the_new_one_decides() {
    let (w, task, marks) = a_running_check_changed_to(Some("echo new")).await;
    assert_eq!(marks, "new\n", "the first command never finished");
    let s = w.state();
    let runs = runs(&s, task);
    assert_eq!(runs.len(), 1, "the stopped run is not recorded: {runs:?}");
    assert!(runs[0].of.command.starts_with("echo new") && runs[0].outcome.passed());
    assert_eq!(merged_count(&w, task), 1);
    w.settle().await;
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_running_check_cleared_is_stopped_and_its_result_never_recorded() {
    let (w, task, marks) = a_running_check_changed_to(None).await;
    assert_eq!(marks, "", "the first command never finished");
    assert!(runs(&w.state(), task).is_empty());
    assert_eq!(merged_count(&w, task), 1);
    w.settle().await;
    w.finish().await;
}
