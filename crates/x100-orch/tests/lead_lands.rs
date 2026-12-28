mod common;

use std::process::Command;
use std::time::Duration;

use common::*;
use x100_core::agent::AgentEvent;
use x100_core::codebase::BranchStatus;
use x100_core::event::ProjectEvent;
use x100_core::fold::ProjectState;
use x100_core::id::TaskId;
use x100_core::inbox::InboxItem;
use x100_core::message::Route;
use x100_core::party::{Actor, Party};
use x100_core::project::SettingChange;
use x100_core::review::{AgentsReview, CheckCommand};
use x100_core::run::RunPurpose;
use x100_core::task::TaskState;
use x100_core::time::Clock;

const HEAD: &str = r#"
[harness]
name = "fake-lead-lands"

[[model]]
model = "fake-one"
context_window = 200000
cache_lifetime_secs = 604800
efforts = ["low", "medium", "high", "max"]
price = { input = 1.0, output = 5.0 }

[[turn]]
when = { start_pack_contains = "PURPOSE: review\n", initial_context_contains = "This is the one review this work gets" }
steps = [
  { call = { comment = { on = "{{input:Report on}}", text = "One picture, with nothing over anything else." } } },
  { call = { review = { task = "{{input:Report on}}", verdict = "accept" } } },
]

[[turn]]
when = { start_pack_contains = "PURPOSE: review\n" }
repeat = true
steps = [{ call = { review = { task = "{{input:Report on}}", verdict = "accept" } } }]
"#;

const REST: &str = r#"
[[turn]]
when = { start_pack_contains = "NAME: Lead\n" }
repeat = true
steps = [{ call = { wait = { task = "{{input:Current task}}", progress = { note = "Heard.", done = 50 } } } }]
"#;

const TWICE: &str = r#"
[[turn]]
when = { start_pack_contains = "NAME: Lead\n", input_contains = "Build it" }
steps = [
  { write = "core.txt", content = "one\ntwo\nthree\n" },
  { write = "look.png", content = "a picture" },
  { call = { land = { title = "The core", summary = "What every part reads.", paths = ["core.txt"] } } },
  { write = "core.txt", content = "one\n2\nthree\n" },
  { call = { land = { title = "A fix", summary = "Two is a number.", paths = ["core.txt"] } } },
  { call = { land = { title = "Nothing", summary = "Nothing new.", paths = ["core.txt"] } } },
  { call = { land = { title = "Outside", summary = "Not here.", paths = ["../core.txt"] } } },
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "It is built." } } },
]
"#;

fn git(w: &World, args: &[&str]) -> String {
    let out = Command::new("git")
        .arg("-C")
        .arg(w.project_dir())
        .args(["-c", "user.name=Test", "-c", "user.email=test@example.com"])
        .args(args)
        .output()
        .expect("git runs");
    assert!(out.status.success(), "git {args:?}: {out:?}");
    String::from_utf8_lossy(&out.stdout).trim().to_owned()
}

fn titled(s: &ProjectState, title: &str) -> Option<TaskId> {
    s.tasks().find(|t| t.task.title == title).map(|t| t.task.id)
}

fn is_done(s: &ProjectState, title: &str) -> bool {
    titled(s, title).is_some_and(|t| matches!(s.task(t).unwrap().state, TaskState::Done(..)))
}

fn landings(w: &World) -> Vec<Option<String>> {
    let s = w.state();
    w.log()
        .into_iter()
        .filter_map(|e| match e.event {
            ProjectEvent::ActionProposed(a) if a.agent == w.lead => Some(a),
            _ => None,
        })
        .filter(|a| format!("{:?}", a.request).contains("Land {"))
        .map(|a| s.action(a.id).unwrap().error.clone())
        .collect()
}

fn told(w: &World) -> Vec<InboxItem> {
    w.log()
        .into_iter()
        .filter_map(|e| match e.event {
            ProjectEvent::Agent {
                agent,
                event: AgentEvent::Delivered { what, .. },
            } if agent == w.lead => Some(what),
            _ => None,
        })
        .collect()
}

async fn world(turns: &str, agents: AgentsReview) -> World {
    let w = World::new(Setup::new(&format!("{HEAD}{turns}{REST}"))).await;
    set(&w, SettingChange::AgentsReview(agents));
    w
}

fn set(w: &World, change: SettingChange) {
    w.store
        .log
        .append(Actor::Builder, ProjectEvent::SettingChanged(change))
        .unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_lead_lands_its_own_work_twice_as_a_task_a_branch_and_a_commit_each() {
    let w = world(TWICE, AgentsReview::FinishedWork).await;
    let whole = w.send("Build it").await;
    let after = |s: &ProjectState| s.tasks().find(|t| t.reviews == Some(whole)).cloned();
    w.until("the whole is delivered and reviewed", |s| {
        after(s).is_some_and(|t| matches!(t.state, TaskState::Done(..)))
    })
    .await;
    let s = w.state();
    assert_eq!(
        read(&w.project_dir().join("core.txt")).unwrap(),
        "one\n2\nthree\n"
    );
    assert_eq!(read(&w.project_dir().join("look.png")), None);
    let subjects = git(&w, &["log", "-2", "--format=%s"]);
    let lines: Vec<&str> = subjects.lines().collect();
    assert!(
        lines[0].ends_with(": A fix") && lines[1].ends_with(": The core"),
        "{subjects}"
    );
    let changed = git(&w, &["show", "--format=", "--numstat", "HEAD"]);
    assert_eq!(changed, "1\t1\tcore.txt", "the fix alone is in its commit");

    for title in ["The core", "A fix"] {
        let task = titled(&s, title).unwrap();
        let rec = s.task(task).unwrap();
        assert_eq!(rec.task.parent, Some(whole));
        assert!(is_done(&s, title), "{title}: {:?}", rec.state);
        let given = rec.state.assignment().unwrap();
        assert_eq!(
            (given.assignee, given.delegator),
            (w.lead, Party::Agent(w.lead))
        );
        let made: Vec<_> = s.task_branches(task).collect();
        assert_eq!(made.len(), 1);
        assert_eq!(made[0].status, BranchStatus::Merged);
        let change = rec.state.report().unwrap().change.as_ref().unwrap();
        assert_eq!(change.branch, made[0].name);
        assert_eq!(change.total_files, 1, "{title}");
    }
    let said = landings(&w);
    assert_eq!(said.len(), 4, "{said:?}");
    assert_eq!(said[..2], [None, None]);
    assert!(
        said[2].as_ref().unwrap().contains("nothing to land"),
        "{said:?}"
    );
    assert!(
        said[3]
            .as_ref()
            .unwrap()
            .contains("not a path in your working"),
        "{said:?}"
    );
    assert_eq!((titled(&s, "Nothing"), titled(&s, "Outside")), (None, None));
    assert!(
        !told(&w)
            .iter()
            .any(|i| matches!(i, InboxItem::Landed { .. })),
        "it heard of its landings in their answers"
    );
    let reviews: Vec<_> = s
        .runs()
        .filter(|r| r.run.purpose == RunPurpose::Review)
        .map(|r| r.run.task)
        .collect();
    assert_eq!(
        reviews,
        [after(&s).map(|t| t.task.id)],
        "the finished whole gets its one review"
    );
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn with_every_part_reviewed_a_landing_of_the_leads_is_reviewed_first() {
    let turns = r#"
[[turn]]
when = { start_pack_contains = "NAME: Lead\n", input_contains = "Build it" }
steps = [
  { write = "core.txt", content = "one\n" },
  { call = { land = { title = "The core", summary = "What every part reads.", paths = ["."] } } },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "In review.", done = 20 } } } },
]
"#;
    let w = world(turns, AgentsReview::EveryPart).await;
    w.send("Build it").await;
    w.until("the core has landed", |s| is_done(s, "The core"))
        .await;
    w.settle().await;
    let s = w.state();
    let core = titled(&s, "The core").unwrap();
    let review = s.review_run_on(core).expect("a review of the landing");
    assert_ne!(review.run.agent, w.lead);
    assert_eq!(read(&w.project_dir().join("core.txt")).unwrap(), "one\n");
    assert!(
        told(&w)
            .iter()
            .any(|i| matches!(i, InboxItem::Reviewed { task, .. } if *task == core))
    );
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_landing_that_fails_the_check_comes_back_and_lands_again_as_the_same_task() {
    let turns = r#"
[[turn]]
when = { start_pack_contains = "NAME: Lead\n", input_contains = "Build it" }
steps = [
  { write = "core.txt", content = "bad\n" },
  { call = { land = { title = "The core", summary = "First try.", paths = ["core.txt"] } } },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "Being checked.", done = 20 } } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Lead\n", input_contains = "the project's check command" }
steps = [
  { write = "core.txt", content = "good\n" },
  { call = { land = { title = "The core", summary = "Second try.", paths = ["core.txt"], task = "{{input:Task}}" } } },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "Checked again.", done = 40 } } } },
]
"#;
    let w = world(turns, AgentsReview::FinishedWork).await;
    set(
        &w,
        SettingChange::Check(Some(CheckCommand {
            command: "grep -q good core.txt".into(),
            dir: "".into(),
            limit: Duration::from_secs(60),
            network: false,
        })),
    );
    w.send("Build it").await;
    w.until("the core has landed", |s| is_done(s, "The core"))
        .await;
    w.settle().await;
    let s = w.state();
    assert_eq!(landings(&w), [None, None]);
    assert_eq!(read(&w.project_dir().join("core.txt")).unwrap(), "good\n");
    assert_eq!(
        s.tasks().filter(|t| t.task.title == "The core").count(),
        1,
        "one task for both tries"
    );
    assert_eq!(s.task_branches(titled(&s, "The core").unwrap()).count(), 1);
    assert!(git(&w, &["log", "-1", "--format=%b"]).contains("Second try."));
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_landing_that_conflicts_with_main_is_refused_and_leaves_no_task() {
    let turns = r#"
[[turn]]
when = { start_pack_contains = "NAME: Lead\n", input_contains = "Build it" }
steps = [
  { write = "core.txt", content = "the lead's\n" },
  { run = "until [ -e %GO% ]; do sleep 0.1; done" },
  { call = { land = { title = "The core", summary = "Mine.", paths = ["core.txt"] } } },
  { run = "git -c user.name=Lead -c user.email=lead@x100 merge main; echo both > core.txt; git add core.txt; git -c user.name=Lead -c user.email=lead@x100 commit -qm 'both'" },
  { call = { land = { title = "The core", summary = "Both.", paths = ["core.txt"] } } },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "Landed.", done = 40 } } } },
]
"#;
    let signal = tempfile::tempdir().unwrap();
    let go = signal.path().join("go");
    let turns = turns.replace("%GO%", &go.display().to_string());
    let w = world(&turns, AgentsReview::FinishedWork).await;
    let main = git(&w, &["branch", "--show-current"]);
    assert_eq!(main, "main");
    w.send("Build it").await;
    let own = w.project_dir().join(".x100/worktrees");
    let written = || {
        std::fs::read_dir(&own)
            .into_iter()
            .flatten()
            .flatten()
            .any(|e| e.path().join("core.txt").exists())
    };
    let hung = std::time::Instant::now() + Duration::from_secs(60);
    while !written() {
        assert!(
            std::time::Instant::now() < hung,
            "the lead never wrote its file"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    std::fs::write(w.project_dir().join("core.txt"), "someone else's\n").unwrap();
    git(&w, &["add", "core.txt"]);
    git(&w, &["commit", "-qm", "theirs"]);
    std::fs::write(&go, "").unwrap();
    w.until("the core has landed", |s| is_done(s, "The core"))
        .await;
    let said = landings(&w);
    assert_eq!(said.len(), 2, "{said:?}");
    let refused = said[0].as_ref().unwrap();
    assert!(
        refused.contains("conflicts with main in core.txt"),
        "{refused}"
    );
    assert_eq!(said[1], None);
    let s = w.state();
    assert_eq!(s.tasks().filter(|t| t.task.title == "The core").count(), 1);
    assert_eq!(read(&w.project_dir().join("core.txt")).unwrap(), "both\n");
    w.finish().await;
}

fn late(before: &str, parent: &str, go: &std::path::Path) -> String {
    let go = go.display();
    HEAD.replace(
        r#"  { call = { review ="#,
        &format!(
            r#"  {{ run = "until [ -e '{go}' ]; do sleep 0.05; done" }},
  {{ call = {{ review ="#
        ),
    ) + &format!(
        r#"
[[turn]]
when = {{ start_pack_contains = "NAME: Lead\n", input_contains = "Build it" }}
steps = [
  {{ write = "core.txt", content = "one\n" }},
  {{ call = {{ land = {{ title = "The core", summary = "All of it.", paths = ["core.txt"] }} }} }},
  {{ call = {{ report = {{ task = "{{{{input:Current task}}}}", outcome = "completed", summary = "It is built." }} }} }},
  {before}
  {{ write = "core.txt", content = "two\n" }},
  {{ call = {{ land = {{ title = "A late fix", summary = "One was wrong.", paths = ["core.txt"] {parent} }} }} }},
]

[[turn]]
when = {{ start_pack_contains = "NAME: Lead\n", input_contains = "Now make it blue." }}
steps = [{{ text = "Heard." }}]
"#
    )
}

async fn a_late_fix(w: &World, whole: TaskId, go: &std::path::Path) {
    let review = |s: &ProjectState| s.tasks().find(|t| t.reviews.is_some()).cloned();
    w.until("the late fix is on main", |s| is_done(s, "A late fix"))
        .await;
    let s = w.state();
    let after = review(&s).unwrap();
    assert_eq!(after.reviews, Some(whole));
    assert!(matches!(after.state, TaskState::InReview(..)));
    let fix = s.task(titled(&s, "A late fix").unwrap()).unwrap();
    assert_eq!(fix.task.parent, Some(after.task.id));
    assert_eq!(read(&w.project_dir().join("core.txt")).unwrap(), "two\n");
    std::fs::write(go, "").unwrap();
    w.until("the review is done", |s| {
        review(s).is_some_and(|t| matches!(t.state, TaskState::Done(..)))
    })
    .await;
    w.settle().await;
    let s = w.state();
    let reviews = s
        .runs()
        .filter(|r| r.run.purpose == RunPurpose::Review)
        .count();
    assert_eq!(reviews, 1, "one review of what was delivered");
    assert_eq!(s.tasks().filter(|t| t.reviews.is_some()).count(), 1);
}

async fn late_world(script: &str) -> World {
    let w = World::new(Setup::new(&format!("{script}{REST}"))).await;
    set(&w, SettingChange::AgentsReview(AgentsReview::FinishedWork));
    w
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_fix_the_lead_lands_while_its_delivery_is_reviewed_opens_no_second_review() {
    let signal = tempfile::tempdir().unwrap();
    let go = signal.path().join("go");
    let w = late_world(&late("", "", &go)).await;
    let whole = w.send("Build it").await;
    a_late_fix(&w, whole, &go).await;
    assert_eq!(landings(&w), [None, None]);
    let s = w.state();
    let line = s
        .messages()
        .find(|m| m.message.route == Route::DaemonToBuilder)
        .unwrap();
    assert_eq!(
        line.message.body,
        "The review of T-001 is done. It found nothing to fix. After its report the lead also \
         worked on: A late fix."
    );
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn once_the_builder_has_written_a_landing_goes_with_the_review_only_by_name() {
    let signal = tempfile::tempdir().unwrap();
    let (go, wrote) = (signal.path().join("go"), signal.path().join("wrote"));
    let before = format!(
        r#"{{ run = "until [ -e '{}' ]; do sleep 0.05; done" }},
  {{ write = "core.txt", content = "new\n" }},
  {{ call = {{ land = {{ title = "Unnamed", summary = "It may be new.", paths = ["core.txt"] }} }} }},"#,
        wrote.display()
    );
    let parent = r#", parent = "{{input:Current task}}""#;
    let w = late_world(&late(&before, parent, &go)).await;
    let whole = w.send("Build it").await;
    w.until("the review runs", |s| {
        s.tasks().any(|t| t.reviews.is_some())
    })
    .await;
    w.clock_to(w.clock.now() + Duration::from_secs(1)).await;
    w.say("Now make it blue.").await;
    std::fs::write(&wrote, "").unwrap();
    a_late_fix(&w, whole, &go).await;
    let said = landings(&w);
    assert_eq!((said.len(), &said[0], &said[2]), (3, &None, &None));
    let refused = said[1].as_ref().unwrap();
    assert!(
        refused.contains("name that review as `parent`"),
        "{refused}"
    );
    assert_eq!(titled(&w.state(), "Unnamed"), None);
    w.finish().await;
}

async fn the_review_ends_before_the_late_fix_is_checked(check: &str, turns: &str) -> World {
    let signal = tempfile::tempdir().unwrap();
    let (go, checked) = (signal.path().join("go"), signal.path().join("checked"));
    let before = format!(
        r#"{{ run = "until [ -e '{}' ]; do sleep 0.05; done" }},"#,
        checked.display()
    );
    let heard = r#"
[[turn]]
when = { start_pack_contains = "NAME: Lead\n" }
repeat = true
steps = [{ text = "Heard." }]
"#;
    let w = late_world(&(late(&before, "", &go) + turns + heard)).await;
    w.send("Build it").await;
    w.until("the review runs", |s| {
        s.tasks().any(|t| t.reviews.is_some())
    })
    .await;
    set(
        &w,
        SettingChange::Check(Some(CheckCommand {
            command: check.into(),
            dir: "".into(),
            limit: Duration::from_secs(60),
            network: false,
        })),
    );
    std::fs::write(&checked, "").unwrap();
    w.until("the late fix is on its way", |s| {
        titled(s, "A late fix").is_some()
    })
    .await;
    std::fs::write(&go, "").unwrap();
    w.until("the review is done", |s| {
        s.tasks()
            .any(|t| t.reviews.is_some() && matches!(t.state, TaskState::Done(..)))
    })
    .await;
    assert!(
        !is_done(&w.state(), "A late fix"),
        "the review ended before the check did"
    );
    w.until("the late fix is on main", |s| is_done(s, "A late fix"))
        .await;
    w.settle().await;
    let s = w.state();
    assert_eq!(s.tasks().filter(|t| t.reviews.is_some()).count(), 1);
    assert_eq!(
        s.tasks().filter(|t| t.task.title == "A late fix").count(),
        1
    );
    let said: Vec<_> = s
        .messages()
        .filter(|m| m.message.route == Route::DaemonToBuilder)
        .map(|m| m.message.body.clone())
        .collect();
    assert_eq!(said.len(), 1, "{said:?}");
    assert!(
        said[0].ends_with("the lead also worked on: A late fix."),
        "{said:?}"
    );
    w
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_late_fix_still_in_its_check_lands_after_the_review_has_ended() {
    let w = the_review_ends_before_the_late_fix_is_checked("sleep 5", "").await;
    assert_eq!(landings(&w), [None, None]);
    assert_eq!(read(&w.project_dir().join("core.txt")).unwrap(), "two\n");
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_late_fix_that_fails_its_check_after_the_review_has_ended_lands_again_as_the_same_task() {
    let again = r#"
[[turn]]
when = { start_pack_contains = "NAME: Lead\n", input_contains = "the project's check command" }
steps = [
  { write = "core.txt", content = "good\n" },
  { call = { land = { title = "A late fix", summary = "Second try.", paths = ["core.txt"], task = "{{input:Task}}" } } },
]
"#;
    let check = "grep -q good core.txt || { sleep 5; false; }";
    let w = the_review_ends_before_the_late_fix_is_checked(check, again).await;
    assert_eq!(landings(&w), [None, None, None]);
    assert_eq!(read(&w.project_dir().join("core.txt")).unwrap(), "good\n");
    w.finish().await;
}
