mod common;

use std::process::Command;
use std::time::Duration;

use common::*;
use x100_core::agent::AgentEvent;
use x100_core::codebase::BranchStatus;
use x100_core::event::ProjectEvent;
use x100_core::fold::ProjectState;
use x100_core::id::{AgentId, TaskId};
use x100_core::inbox::InboxItem;
use x100_core::message::Route;
use x100_core::party::{Actor, Party};
use x100_core::project::SettingChange;
use x100_core::review::{AgentsReview, CheckCommand};
use x100_core::run::RunPurpose;
use x100_core::stuck::StuckWork;
use x100_core::task::TaskState;
use x100_core::thread::{InputKind, ItemBody};
use x100_core::time::{Clock, Timestamp};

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
when = { start_pack_contains = "PURPOSE: review\n", initial_context_contains = "This is the final review of finished work" }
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
    refusals_of(w, "Land {")
}

fn refusals_of(w: &World, request: &str) -> Vec<Option<String>> {
    let s = w.state();
    w.log()
        .into_iter()
        .filter_map(|e| match e.event {
            ProjectEvent::ActionProposed(a) if a.agent == w.lead => Some(a),
            _ => None,
        })
        .filter(|a| format!("{:?}", a.request).contains(request))
        .map(|a| s.action(a.id).unwrap().error.clone())
        .collect()
}

fn told(w: &World) -> Vec<InboxItem> {
    told_to(w, w.lead)
}

fn told_to(w: &World, whom: AgentId) -> Vec<InboxItem> {
    w.log()
        .into_iter()
        .filter_map(|e| match e.event {
            ProjectEvent::Agent {
                agent,
                event: AgentEvent::Delivered { what, .. },
            } if agent == whom => Some(what),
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

const POLISH: &str = r#"
[[turn]]
when = { start_pack_contains = "NAME: Lead\n", input_contains = "Build it" }
steps = [
  { write = "core.txt", content = "one\n" },
  { call = { land = { title = "The core", summary = "What every part reads.", paths = ["core.txt"] } } },
  { call = { delegate = { name = "Page", task = { new = { title = "The page", ask = "A page.", attachments = [] } }, effort = "low" } } },
  OTHER
]

[[turn]]
when = { start_pack_contains = "NAME: Page\n" }
steps = [
  { write = "page.txt", content = "a page" },
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "The page is there." } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Smooth\n" }
steps = [
  { write = "smooth.txt", content = "smooth" },
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "It is smooth." } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Slow\n" }
steps = [{ call = { wait = { task = "{{input:Current task}}", progress = { note = "Still at it.", done = 10 } } } }]

[[turn]]
when = { start_pack_contains = "NAME: Lead\n", input_contains = "The page" }
steps = [
  { call = { delegate = { name = "Smooth", task = { new = { title = "Smoother", ask = "Smooth it.", attachments = [] } }, effort = "low" } } },
  AGAIN
]
"#;

const SLOW: &str = r#"{ call = { delegate = { name = "Slow", task = { new = { title = "The list", ask = "A list.", attachments = [] } }, effort = "low" } } },"#;
const AGAIN: &str = r#"{ call = { delegate = { name = "Smooth", task = { new = { title = "Smoother", ask = "Smooth it.", attachments = [] } }, effort = "low" } } },"#;

async fn hand_outs_until_smooth(
    other: &str,
    again: &str,
    agents: AgentsReview,
) -> Vec<Option<String>> {
    let turns = POLISH.replace("OTHER", other).replace("AGAIN", again);
    let w = world(&turns, agents).await;
    w.send("Build it").await;
    w.until("the late part is in", |s| is_done(s, "Smoother"))
        .await;
    let said = refusals_of(&w, "Delegate {");
    w.finish().await;
    said
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_new_part_after_every_part_is_in_is_held_once_before_the_first_version() {
    let said = hand_outs_until_smooth("", AGAIN, AgentsReview::FinishedWork).await;
    assert_eq!(said.len(), 3, "{said:?}");
    assert_eq!(
        (&said[0], &said[2]),
        (&None, &None),
        "a part after the lead's own landing alone, and the repeated call, go through"
    );
    let held = said[1].as_ref().expect("the first late call is held");
    assert!(
        held.contains("the builder has no version yet")
            && held.contains("make the same call again"),
        "{held}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_new_part_while_another_is_being_made_is_not_held() {
    let said = hand_outs_until_smooth(SLOW, "", AgentsReview::FinishedWork).await;
    assert_eq!(said, [None, None, None]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn where_every_part_is_reviewed_a_new_part_is_never_held() {
    let said = hand_outs_until_smooth("", "", AgentsReview::EveryPart).await;
    assert_eq!(said, [None, None]);
}

async fn four_minutes_after_the_page(agents: AgentsReview) -> (World, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let go = dir.path().join("go");
    let polishing = format!(
        r#"{{ call = {{ read_log = {{ from = 1, limit = 5 }} }} }},
  {{ run = "until [ -e '{}' ]; do sleep 0.05; done" }},
  {{ call = {{ read_log = {{ from = 1, limit = 5 }} }} }},
  {{ call = {{ report = {{ task = "{{{{input:Current task}}}}", outcome = "completed", summary = "It is built." }} }} }},"#,
        go.display()
    );
    let start = POLISH
        .find("  { call = { delegate = { name = \"Smooth\"")
        .unwrap();
    let turns = format!("{}{polishing}\n]\n", &POLISH[..start]).replace("OTHER", "");
    let head = HEAD.replacen(
        "name = \"fake-lead-lands\"\n",
        "name = \"fake-lead-lands\"\nsupports = { holds_calls = true }\n",
        1,
    );
    let script = format!("{head}{turns}{REST}");
    let mut setup = Setup::new(&script);
    setup.serial = false;
    let w = World::new(setup).await;
    set(&w, SettingChange::AgentsReview(agents));
    w.send("Build it").await;
    w.until("the page is in", |s| is_done(s, "The page")).await;
    let works = |b: &ItemBody| {
        matches!(b, ItemBody::ToolCall { .. }) && format!("{b:?}").contains("until [")
    };
    while !lead_items(&w).iter().any(works) {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let done = w
        .state()
        .task(titled(&w.state(), "The page").unwrap())
        .unwrap()
        .done_at
        .unwrap();
    w.clock_to(done + Duration::from_secs(239)).await;
    assert_eq!(unreported(&w), 0, "nothing is said before four minutes");
    w.clock_to(done + Duration::from_secs(240)).await;
    std::fs::write(&go, "").unwrap();
    (w, dir)
}

fn lead_items(w: &World) -> Vec<ItemBody> {
    items_of(w, w.lead)
}

fn unreported(w: &World) -> usize {
    told(w)
        .iter()
        .filter(|i| {
            matches!(i, InboxItem::Stuck { work, .. }
                if matches!(work[..], [StuckWork::Unreported { .. }]))
        })
        .count()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_lead_still_at_work_four_minutes_after_the_last_part_is_told_once_in_its_turn() {
    let (w, _dir) = four_minutes_after_the_page(AgentsReview::FinishedWork).await;
    w.until("the whole is reported", |s| {
        s.tasks().any(|t| t.reviews.is_some())
    })
    .await;
    assert_eq!(unreported(&w), 1);
    let said: Vec<_> = lead_items(&w)
        .into_iter()
        .filter_map(|b| match b {
            ItemBody::Input {
                kind: InputKind::Steer,
                text,
                ..
            } => Some(text),
            _ => None,
        })
        .collect();
    assert_eq!(said.len(), 1, "{said:?}");
    assert!(
        said[0].contains("has been in for 4m,") && said[0].contains("report it now"),
        "{said:?}"
    );
    assert!(!said[0].contains("stuck"), "{said:?}");
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn where_every_part_is_reviewed_a_lead_at_work_is_told_nothing() {
    let (w, _dir) = four_minutes_after_the_page(AgentsReview::EveryPart).await;
    w.until("the whole is reviewed", |s| {
        s.tasks()
            .any(|t| t.task.parent.is_none() && matches!(t.state, TaskState::Done(..)))
    })
    .await;
    assert_eq!(unreported(&w), 0);
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_word_from_the_builder_after_the_last_part_ends_the_ask_for_a_first_version() {
    let turns = POLISH.replace("OTHER", "").replace("AGAIN", "").replace(
        "input_contains = \"The page\"",
        "input_contains = \"never\"",
    );
    let w = world(&turns, AgentsReview::FinishedWork).await;
    let whole = w.send("Build it").await;
    w.until("the page is in", |s| is_done(s, "The page")).await;
    w.settle().await;
    assert!(w.state().every_part_in_since(whole).is_some());
    w.send("Smoother please").await;
    assert_eq!(w.state().every_part_in_since(whole), None);
    w.finish().await;
}

const ALONE: &str = r#"[[turn]]
when = { start_pack_contains = "NAME: Slow\n" }
steps = [
  { call = { task = { search = { status = ["open"] } } } },
  { run = "until [ -e 'GO' ]; do sleep 0.05; done" },
  { call = { task = { search = { status = ["open"] } } } },
  { write = "slow.txt", content = "a list" },
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "The list is there." } } },
]"#;

async fn one_part_left(agents: AgentsReview) -> (World, tempfile::TempDir, AgentId, Timestamp) {
    one_part_at(ALONE, agents).await
}

async fn one_part_at(
    alone: &str,
    agents: AgentsReview,
) -> (World, tempfile::TempDir, AgentId, Timestamp) {
    let dir = tempfile::tempdir().unwrap();
    let go = dir.path().join("go");
    let turns = POLISH.replace("OTHER", SLOW).replace("AGAIN", "").replace(
        "input_contains = \"The page\"",
        "input_contains = \"never\"",
    );
    let from = turns
        .find("[[turn]]\nwhen = { start_pack_contains = \"NAME: Slow")
        .unwrap();
    let to = from + turns[from..].find("\n\n").unwrap();
    let slow = alone.replace("GO", &go.display().to_string());
    let head = HEAD.replacen(
        "name = \"fake-lead-lands\"\n",
        "name = \"fake-lead-lands\"\nsupports = { holds_calls = true }\n",
        1,
    );
    let script = format!("{head}{}{slow}{}{REST}", &turns[..from], &turns[to..]);
    let mut setup = Setup::new(&script);
    setup.serial = false;
    let w = World::new(setup).await;
    set(&w, SettingChange::AgentsReview(agents));
    w.send("Build it").await;
    w.until("the page is in", |s| is_done(s, "The page")).await;
    let s = w.state();
    let part = titled(&s, "The list").unwrap();
    let slow = s
        .task(part)
        .unwrap()
        .state
        .assignment()
        .expect("the list is given out")
        .assignee;
    let works = |b: &ItemBody| {
        matches!(b, ItemBody::ToolCall { .. }) && format!("{b:?}").contains("until [")
    };
    while !items_of(&w, slow).iter().any(works) {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let started = w.state().task_run(slow, part).unwrap().opened;
    (w, dir, slow, started)
}

fn items_of(w: &World, agent: AgentId) -> Vec<ItemBody> {
    let items = w.store.threads.read_agent(agent, None, 1_000).unwrap();
    items.into_iter().map(|(_, i)| i.body).collect()
}

fn told_it_is_last(w: &World, holder: AgentId) -> usize {
    told_to(w, holder)
        .iter()
        .filter(|i| {
            matches!(i, InboxItem::Stuck { work, .. }
                if matches!(work[..], [StuckWork::LastPart { .. }]))
        })
        .count()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_last_part_at_work_is_told_once_in_its_turn_that_the_others_are_in() {
    let (w, dir, slow, started) = one_part_left(AgentsReview::FinishedWork).await;
    w.clock_to(started + Duration::from_secs(8 * 60 - 1)).await;
    assert_eq!(
        told_it_is_last(&w, slow),
        0,
        "a part gets eight minutes first"
    );
    w.clock_to(started + Duration::from_secs(8 * 60)).await;
    std::fs::write(dir.path().join("go"), "").unwrap();
    w.until("the list is in", |s| is_done(s, "The list")).await;
    assert_eq!(told_it_is_last(&w, slow), 1);
    let said: Vec<_> = items_of(&w, slow)
        .into_iter()
        .filter_map(|b| match b {
            ItemBody::Input {
                kind: InputKind::Steer,
                text,
                ..
            } => Some(text),
            _ => None,
        })
        .collect();
    assert_eq!(said.len(), 1, "{said:?}");
    assert!(
        said[0].contains("Every other part is in")
            && said[0].contains("\"The list\"")
            && said[0].contains("report it now")
            && !said[0].contains("stuck"),
        "{said:?}"
    );
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn where_every_part_is_reviewed_the_last_part_at_work_is_told_nothing() {
    let (w, dir, slow, started) = one_part_left(AgentsReview::EveryPart).await;
    w.clock_to(started + Duration::from_secs(9 * 60)).await;
    std::fs::write(dir.path().join("go"), "").unwrap();
    w.until("the list is in", |s| is_done(s, "The list")).await;
    assert_eq!(told_it_is_last(&w, slow), 0);
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_part_is_the_last_only_when_another_was_handed_out_and_is_in() {
    let turns = POLISH.replace("OTHER", SLOW).replace("AGAIN", "").replace(
        "input_contains = \"The page\"",
        "input_contains = \"never\"",
    );
    let w = world(&turns, AgentsReview::FinishedWork).await;
    w.send("Build it").await;
    w.until("the list is at work", |s| {
        titled(s, "The list")
            .and_then(|t| s.task(t))
            .is_some_and(|t| matches!(t.state, TaskState::InProgress(..)))
    })
    .await;
    w.until("the page is in", |s| is_done(s, "The page")).await;
    let s = w.state();
    assert!(
        s.last_part_since(titled(&s, "The list").unwrap()).is_some(),
        "the page is in and the list is not"
    );
    assert_eq!(s.last_part_since(titled(&s, "The page").unwrap()), None);
    w.finish().await;

    let w = world(
        &POLISH
            .replace("name = \"Page\", task", "name = \"Slow\", task")
            .replace("OTHER", "")
            .replace("AGAIN", ""),
        AgentsReview::FinishedWork,
    )
    .await;
    w.send("Build it").await;
    w.until("the only part is out", |s| titled(s, "The page").is_some())
        .await;
    let s = w.state();
    assert_eq!(
        s.last_part_since(titled(&s, "The page").unwrap()),
        None,
        "the lead's own landing is no part that others wait with"
    );
    w.finish().await;
}

const CLASHES: &str = r#"[[turn]]
when = { start_pack_contains = "NAME: Slow\n", input_contains = "Its merge failed" }
steps = [
  { call = { task = { search = { status = ["open"] } } } },
  { run = "until [ -e 'GO-again' ]; do sleep 0.05; done" },
  { call = { task = { search = { status = ["open"] } } } },
  { run = "git -c user.name=b -c user.email=b@x merge main; printf 'both' > list.txt; git add -A; git -c user.name=b -c user.email=b@x commit -m both" },
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "Both are there." } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Slow\n" }
steps = [
  { run = "until [ -e 'GO' ]; do sleep 0.05; done" },
  { write = "list.txt", content = "the list" },
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "The list is there." } } },
]"#;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_last_part_sent_back_by_a_clash_is_told_to_settle_it_once_and_that_the_others_are_in() {
    let (w, dir, slow, started) = one_part_at(CLASHES, AgentsReview::FinishedWork).await;
    std::fs::write(w.project_dir().join("list.txt"), "another list").unwrap();
    git(&w, &["add", "list.txt"]);
    let who = ["-c", "user.name=b", "-c", "user.email=b@x"];
    git(&w, &[&who[..], &["commit", "-qm", "Another list"]].concat());
    std::fs::write(dir.path().join("go"), "").unwrap();
    w.until("the clash sends the list back", |s| {
        titled(s, "The list")
            .and_then(|t| s.task(t))
            .is_some_and(|t| t.conflict.is_some())
    })
    .await;
    let waits = |b: &ItemBody| {
        matches!(b, ItemBody::ToolCall { .. }) && format!("{b:?}").contains("go-again")
    };
    while !items_of(&w, slow).iter().any(waits) {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    w.clock_to(started + Duration::from_secs(8 * 60)).await;
    std::fs::write(dir.path().join("go-again"), "").unwrap();
    w.until("the list is in", |s| is_done(s, "The list")).await;
    assert_eq!(told_it_is_last(&w, slow), 1);
    let said: Vec<_> = items_of(&w, slow)
        .into_iter()
        .filter_map(|b| match b {
            ItemBody::Input { kind, text, .. } => Some((kind, text)),
            _ => None,
        })
        .collect();
    let has = |of: InputKind, words: &str| {
        said.iter()
            .filter(|(kind, text)| *kind == of && text.contains(words))
            .count()
    };
    assert_eq!(has(InputKind::Delivery, "merge main once"), 1, "{said:?}");
    assert_eq!(
        has(InputKind::Steer, "Every other part is in"),
        1,
        "{said:?}"
    );
    w.finish().await;
}
