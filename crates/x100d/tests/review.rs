//! R7's check through the daemon as a child process, on the fake harness, every driver and every
//! check in a sandbox of its own where this machine can make one. A worker writes a page, its lead
//! accepts it, and that landing on main is the one reviewed; the chief reports the builder's task
//! once it is there:
//!
//! - held by the project's setting, set through the protocol, the landing's diff (`merges.diff`)
//!   is the difference `git diff` reads between main and the landing made ready, and main does not
//!   move until Approve, which lands exactly that commit;
//! - a comment on a line of it (`comments.post` with `at`) reaches the worker that wrote the line,
//!   which answers; Send back (`merges.send_back`) returns the worker's task, and its lead's accept
//!   of its next report makes a new held landing whose diff has the line changed;
//! - a check command that fails stops the landing, and the worker is told why with the end of the
//!   output, which the task's thread keeps. The check runs contained: it cannot see the daemon's
//!   data;
//! - with the check before every merge, a failing check stops the worker's landing and the worker
//!   is told why; the lead waits on the landing, the worker's fix passes, and the work reaches main;
//! - an approved merge made again on a main that moved, carrying another change than the one
//!   read, lands nothing and waits for review again, with the new diff, until approved again.

mod common;

use std::path::Path;
use std::process::Command;
use std::time::Duration;

use common::{Env, WAIT, create_project};
use x100_client::Client;
use x100_core::action::{Decision, Request};
use x100_core::agent::AgentEvent;
use x100_core::comment::{LineRef, Said, Target};
use x100_core::event::ProjectEvent;
use x100_core::fold::ProjectState;
use x100_core::id::{ProjectId, TaskId};
use x100_core::inbox::InboxItem;
use x100_core::project::SettingChange;
use x100_core::review::{CheckCommand, CheckGates, CheckOutcome, FileBody, LineKind, MergeReview};
use x100_core::signal::AutoTrigger;
use x100_core::task::TaskState;

const FIRST: &str = "<html>\n<h1>Welcome</h1>\n<p>Fernleaf</p>\n</html>\n";
const SECOND: &str = "<html>\n<h1>Welcome</h1>\n<p>Fernleaf Farms</p>\n</html>\n";

const SCRIPT: &str = r#"
[harness]
name = "fake-anthropic"

[[model]]
model = "fake-small"
context_window = 200000
efforts = ["low", "medium", "high"]
price = { input = 1.0, output = 5.0 }

[[turn]]
when = { input_contains = "A comment from the builder on line" }
repeat = true
steps = [
  { call = { comment = { on = "{{input:On}}", body = "I will name the farm in full.", in_reply_to = "{{input:Comment}}" } } },
]

[[turn]]
when = { input_contains = "comments on lines your work wrote" }
repeat = true
steps = [
  { write = "site.html", content = "SECOND" },
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Site renamed.", no_evidence = "This test has no browser." } } },
]

# Its own landing sent back by the builder: it makes the change and reports again.
[[turn]]
when = { input_contains = "the builder sent the merge back" }
repeat = true
steps = [
  { write = "site.html", content = "SECOND" },
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Site renamed.", no_evidence = "This test has no browser." } } },
]

# Its landing failed a check: the worker leaves it as it is, for the test to read.
[[turn]]
when = { input_contains = "it is back with you to resolve: the project's check command" }
repeat = true
steps = [{ text = "Looking at the failure." }]

[[turn]]
when = { input_contains = "A task for you: Write the site" }
repeat = true
steps = [
  { write = "zone.txt", content = "the delivery zone" },
  { write = "site.html", content = "FIRST" },
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Site written.", no_evidence = "This test has no browser." } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Chief\n", input_contains = "Reopened: " }
repeat = true
steps = [
  { call = { wait = { on = { report = "{{input:Reopened}}" }, task = "{{input:Task}}", progress = { note = "The change is with the team.", done = 80 } } } },
]

[[turn]]
when = { input_contains = "A message from the builder." }
steps = [
  { call = { set_up_project = { name = "Fernleaf", intent = "A farm's site.", brief = "One page." } } },
  { call = { message = { to = "builder", body = "set up", attachments = [] } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Chief\n", input_contains = "A task for you: Ship it" }
steps = [
  { call = { form_team = { leads = [{ role = "Tech", charter = "Builds the site.", effort = { min = "low", max = "high" }, budget = 5000000 }] } }, save = "team" },
  { call = { delegate = { to = { child = "{{team.Tech}}" }, task = { new = { title = "Build the site", ask = "One page.", attachments = [] } }, effort = "low" } }, save = "site" },
  { call = { wait = { on = { report = "{{site.task}}" }, task = "{{input:Task}}", progress = { note = "The site is with Tech.", done = 10 } } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Tech\n", input_contains = "A task for you: Build the site" }
steps = [
  { call = { delegate = { to = { new_worker = { role = "Site", charter = "Writes the site." } }, task = { new = { title = "Write the site", ask = "One page.", attachments = [] } }, effort = "low" } }, save = "site" },
  { call = { wait = { on = { report = "{{site.task}}" }, task = "{{input:Task}}", progress = { note = "The site is delegated.", done = 10 } } } },
]

# The lead accepts the site, which lands it on main, and reports its own task once it has.
[[turn]]
when = { start_pack_contains = "ROLE: Tech\n", input_contains = "Your wait is over" }
repeat = true
steps = [
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "The site is built." } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Tech\n", input_contains = "The merge was not done" }
repeat = true
steps = [{ text = "The site is back with its worker." }]

[[turn]]
when = { start_pack_contains = "ROLE: Tech\n", input_contains = "A comment from" }
repeat = true
steps = [{ text = "Noted." }]

[[turn]]
when = { start_pack_contains = "ROLE: Tech\n", input_contains = "A report on" }
repeat = true
steps = [
  { call = { review = { task = "{{input:Report on}}", verdict = "accept" } } },
  { call = { wait = { on = { merge = "{{input:Report on}}" }, task = "{{input:Current task}}", progress = { note = "The site lands.", done = 80 } } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Chief\n", input_contains = "The site is built." }
repeat = true
steps = [
  { call = { review = { task = "{{input:Report on}}", verdict = "accept" } } },
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "Shipped." } } },
]

[[turn]]
repeat = true
steps = [{ text = "noted" }]
"#;

fn env() -> Env {
    let env = Env::new();
    let toml = |s: &str| s.replace('\n', "\\n");
    let script = SCRIPT
        .replace("\"SECOND\"", &format!("\"{}\"", toml(SECOND)))
        .replace("\"FIRST\"", &format!("\"{}\"", toml(FIRST)));
    std::fs::write(env.scripts.join("fake.toml"), script).unwrap();
    env
}

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
        .expect("git runs");
    assert!(out.status.success(), "git {args:?}: {out:?}");
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// The builder's task.
fn builders_task(p: &ProjectState) -> Option<TaskId> {
    p.tasks()
        .find(|t| t.task.title == "Ship it")
        .map(|t| t.task.id)
}

/// The worker's task, whose landing on main is the one checked and reviewed.
fn workers_task(p: &ProjectState) -> Option<TaskId> {
    p.tasks()
        .find(|t| t.task.title == "Write the site")
        .map(|t| t.task.id)
}

fn held(p: &ProjectState, task: TaskId) -> Option<x100_core::id::ActionId> {
    p.held_actions()
        .find(|a| a.action.request == Request::Merge { task })
        .map(|a| a.action.id)
}

fn dump(client: &Client, project: ProjectId) -> String {
    let p = client.project(project).unwrap();
    let tasks: Vec<_> = p
        .tasks()
        .map(|t| (t.task.title.clone(), t.state.name(), t.conflict.clone()))
        .collect();
    let errors: Vec<_> = p.actions().filter_map(|a| a.error.clone()).collect();
    format!("{tasks:#?}\n{errors:#?}")
}

/// The worker's task, its landing on main held for review and made ready.
async fn shipped(client: &Client, project: ProjectId) -> (TaskId, x100_core::id::ActionId) {
    client
        .send_chat(project, "Ship it", vec![], None)
        .await
        .unwrap();
    let found = client
        .wait_for(WAIT * 4, |s| {
            let p = s.projects.get(&project)?;
            let task = workers_task(p)?;
            Some((task, held(p, task)?))
        })
        .await;
    found.unwrap_or_else(|_| panic!("the landing on main is held\n{}", dump(client, project)))
}

#[tokio::test(flavor = "multi_thread")]
async fn a_held_merge_shows_its_diff_and_a_line_comment_comes_back_up_the_tree() {
    let env = env();
    let mut daemon = env.spawn();
    let client = env.client().await;
    let project = create_project(&client, &env, "fernleaf").await;
    client
        .change_setting(project, SettingChange::MergeReview(Some(MergeReview::Main)))
        .await
        .unwrap();
    let dir = Path::new(&env.project_dir("fernleaf")).to_path_buf();
    let main_before = git(&dir, &["rev-parse", "HEAD"]).trim().to_owned();
    let (task, _) = shipped(&client, project).await;

    // The diff is what git reads between main and the merge made ready; main has not moved.
    let diff = client.merge_diff(project, task, 0).await.unwrap();
    assert_eq!(diff.base.0, main_before);
    assert_eq!(git(&dir, &["rev-parse", "HEAD"]).trim(), main_before);
    let git_names = git(&dir, &["diff", "--name-only", &diff.base.0, &diff.commit.0]);
    let names: Vec<&str> = diff.changed.iter().map(|c| c.path.as_str()).collect();
    assert_eq!(names, git_names.lines().collect::<Vec<_>>());
    let FileBody::Hunks(hunks) = &diff.files[0].body else {
        panic!("its lines are shown");
    };
    let added: Vec<&str> = hunks
        .iter()
        .flat_map(|h| &h.lines)
        .filter(|l| l.kind == LineKind::Added)
        .map(|l| l.text.as_str())
        .collect();
    let file = git(&dir, &["show", &format!("{}:site.html", diff.commit.0)]);
    assert_eq!(added, file.lines().collect::<Vec<_>>());

    // A comment on line 3 reaches the worker that wrote it, which answers.
    let comment = client
        .comment_on_line(
            project,
            task,
            LineRef {
                file: "site.html".into(),
                line: 3,
                commit: diff.commit.clone(),
                removed: false,
            },
            "Name the farm in full.",
        )
        .await
        .unwrap();
    let p = common::caught_up(&client, project).await;
    let worker = p.agents().find(|a| a.role == "Site").unwrap().id;
    let line = p
        .thread(Target::Task(task))
        .unwrap()
        .iter()
        .find_map(|e| e.comment().filter(|c| c.id == comment))
        .and_then(|c| c.at.clone())
        .unwrap();
    assert_eq!(line.writer.map(|w| w.agent), Some(worker));
    client
        .wait_for(WAIT, |s| {
            let p = s.projects.get(&project)?;
            p.thread(Target::Task(task))?
                .iter()
                .any(|e| {
                    e.comment().is_some_and(|c| {
                        c.in_reply_to == Some(comment)
                            && c.by == x100_core::party::Party::Agent(worker)
                    })
                })
                .then_some(())
        })
        .await
        .expect("the worker answers on the line");

    // Sent back, the worker makes the change and its lead's accept makes a new landing.
    client
        .send_back(project, task, "One change before it ships.")
        .await
        .unwrap();
    let action = client
        .wait_for(WAIT * 4, |s| {
            let p = s.projects.get(&project)?;
            let v = p.merge_of(task)?;
            (v.candidate != Some(&diff.commit)).then_some(())?;
            held(p, task)
        })
        .await
        .unwrap_or_else(|_| panic!("a new held merge\n{}", dump(&client, project)));
    let again = client.merge_diff(project, task, 0).await.unwrap();
    let FileBody::Hunks(hunks) = &again.files[0].body else {
        panic!("its lines are shown");
    };
    let line3 = hunks
        .iter()
        .flat_map(|h| &h.lines)
        .find(|l| l.new == Some(3))
        .unwrap();
    assert_eq!(line3.text, "<p>Fernleaf Farms</p>");

    client
        .decide_action(project, action, Decision::Approved)
        .await
        .unwrap();
    client
        .wait_for(WAIT, |s| {
            let t = s.projects.get(&project)?.task(task)?;
            matches!(t.state, TaskState::Done(..)).then_some(())
        })
        .await
        .expect("the merge lands");
    assert_eq!(git(&dir, &["rev-parse", "HEAD"]).trim(), again.commit.0);
    assert_eq!(
        std::fs::read_to_string(dir.join("site.html")).unwrap(),
        SECOND
    );
    daemon.terminate();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_failing_check_stops_the_landing_and_the_worker_is_told_why() {
    let env = env();
    let mut daemon = env.spawn();
    let client = env.client().await;
    let project = create_project(&client, &env, "fernleaf").await;
    client
        .change_setting(project, SettingChange::MergeReview(Some(MergeReview::None)))
        .await
        .unwrap();
    // The daemon writes down its drivers' processes here; the check must not see it.
    let data = env.data.display().to_string();
    let command = format!(
        "if [ -e '{data}/drivers.json' ]; then echo 'the check saw the daemon data'; else echo \
         'contained'; fi; for t in site; do echo \"test $t ... FAILED\" >&2; done; exit 3"
    );
    let bad = CheckCommand {
        command: String::new(),
        dir: "".into(),
        limit: Duration::from_secs(60),
        network: false,
        gates: CheckGates::Main,
    };
    let refused = client
        .change_setting(project, SettingChange::Check(Some(bad.clone())))
        .await
        .unwrap_err();
    assert!(refused.to_string().contains("needs a command"), "{refused}");
    client
        .change_setting(
            project,
            SettingChange::Check(Some(CheckCommand { command, ..bad })),
        )
        .await
        .unwrap();
    let dir = Path::new(&env.project_dir("fernleaf")).to_path_buf();
    let main_before = git(&dir, &["rev-parse", "HEAD"]).trim().to_owned();
    client
        .send_chat(project, "Ship it", vec![], None)
        .await
        .unwrap();
    let (task, why) = client
        .wait_for(WAIT * 4, |s| {
            let p = s.projects.get(&project)?;
            let task = workers_task(p)?;
            let t = p.task(task)?;
            Some((task, t.conflict.clone()?))
        })
        .await
        .unwrap_or_else(|_| panic!("the check sends the task back\n{}", dump(&client, project)));
    assert!(why.contains("failed (exit 3)"), "{why}");
    assert!(why.contains("test site ... FAILED"), "{why}");
    assert_eq!(git(&dir, &["rev-parse", "HEAD"]).trim(), main_before);
    let p = client.project(project).unwrap();
    let run = p
        .thread(Target::Task(task))
        .unwrap()
        .iter()
        .find_map(|e| match &e.said {
            Said::Check(r) => Some(r.clone()),
            _ => None,
        })
        .unwrap();
    assert_eq!(run.outcome, CheckOutcome::Failed { exit: Some(3) });
    assert!(
        env.data.join("drivers.json").exists(),
        "the probe looked for a file that is there"
    );
    if common::available::sandbox_works() {
        assert!(run.output.contains("contained"), "{}", run.output);
    }
    daemon.terminate();
}

#[tokio::test(flavor = "multi_thread")]
async fn an_approved_merge_made_again_on_a_moved_main_with_another_change_waits_for_review_again() {
    let env = env();
    let mut daemon = env.spawn();
    let client = env.client().await;
    let project = create_project(&client, &env, "fernleaf").await;
    client
        .change_setting(project, SettingChange::MergeReview(Some(MergeReview::Main)))
        .await
        .unwrap();
    let dir = Path::new(&env.project_dir("fernleaf")).to_path_buf();
    let (task, first) = shipped(&client, project).await;
    let reviewed = client.merge_diff(project, task, 0).await.unwrap().commit;
    // While the landing waits, the builder commits the same page on main by hand: the landing
    // made again brings only the zone file, which is another change than the one read.
    std::fs::write(dir.join("site.html"), FIRST).unwrap();
    git(&dir, &["add", "site.html"]);
    git(
        &dir,
        &[
            "-c",
            "user.name=b",
            "-c",
            "user.email=b@x",
            "commit",
            "-qm",
            "The page, by hand",
        ],
    );
    let moved = git(&dir, &["rev-parse", "HEAD"]).trim().to_owned();
    client
        .decide_action(project, first, Decision::Approved)
        .await
        .unwrap();
    let second = client
        .wait_for(WAIT * 2, |s| {
            let p = s.projects.get(&project)?;
            held(p, task).filter(|a| *a != first)
        })
        .await
        .unwrap_or_else(|_| panic!("held again\n{}", dump(&client, project)));
    assert_eq!(
        git(&dir, &["rev-parse", "HEAD"]).trim(),
        moved,
        "nothing landed"
    );
    let p = common::caught_up(&client, project).await;
    assert_eq!(
        x100_client::review::waits(&p, task).as_deref(),
        Some(
            "Waits for your review again to merge into main: main moved 1 commit since you \
             approved it, and the change differs from the one you read"
        )
    );
    let again = client.merge_diff(project, task, 0).await.unwrap();
    assert_eq!(
        again.base.0, moved,
        "the new diff is against main as it moved"
    );
    assert_ne!(again.commit, reviewed);
    assert!(again.changed.iter().all(|c| c.path != "site.html"));
    client
        .decide_action(project, second, Decision::Approved)
        .await
        .unwrap();
    client
        .wait_for(WAIT, |s| {
            let t = s.projects.get(&project)?.task(task)?;
            matches!(t.state, TaskState::Done(..)).then_some(())
        })
        .await
        .expect("the second approval lands it");
    assert_eq!(git(&dir, &["rev-parse", "HEAD"]).trim(), again.commit.0);
    daemon.terminate();
}

/// The lead accepts a report and waits on its merge before it reports; a merge that does not land
/// sends it back to waiting on the next report. The worker makes the page pass when it is told
/// why its merge failed.
const EVERY_MERGE: &str = r#"
[harness]
name = "fake-anthropic"

[[model]]
model = "fake-small"
context_window = 200000
efforts = ["low", "medium", "high"]
price = { input = 1.0, output = 5.0 }

[[turn]]
when = { input_contains = "Its merge failed" }
repeat = true
steps = [
  { sleep_ms = 300 },
  { write = "site.html", content = "SECOND" },
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Site fixed.", no_evidence = "This test has no browser." } } },
]

[[turn]]
when = { input_contains = "A task for you: Write the site" }
steps = [
  { write = "site.html", content = "FIRST" },
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Site written.", no_evidence = "This test has no browser." } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Tech\n", input_contains = "Report on: " }
repeat = true
steps = [
  { call = { review = { task = "{{input:Report on}}", verdict = "accept" } } },
  { call = { wait = { on = { merge = "{{input:Report on}}" }, task = "{{input:Current task}}", progress = { note = "The site's merge is checked.", done = 80 } } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Tech\n", input_contains = "It landed on main." }
repeat = true
steps = [
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "The site is built." } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Tech\n", input_contains = "did not land on main" }
repeat = true
steps = [
  { call = { wait = { on = { report = "{{input:Task}}" }, task = "{{input:Current task}}", progress = { note = "The site went back to Site.", done = 50 } } } },
]

[[turn]]
when = { input_contains = "A message from the builder." }
steps = [
  { call = { set_up_project = { name = "Fernleaf", intent = "A farm's site.", brief = "One page." } } },
  { call = { message = { to = "builder", body = "set up", attachments = [] } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Chief\n", input_contains = "A task for you: Ship it" }
steps = [
  { call = { form_team = { leads = [{ role = "Tech", charter = "Builds the site.", effort = { min = "low", max = "high" }, budget = 5000000 }] } }, save = "team" },
  { call = { delegate = { to = { child = "{{team.Tech}}" }, task = { new = { title = "Build the site", ask = "One page.", attachments = [] } }, effort = "low" } }, save = "site" },
  { call = { wait = { on = { report = "{{site.task}}" }, task = "{{input:Task}}", progress = { note = "The site is with Tech.", done = 10 } } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Tech\n", input_contains = "A task for you: Build the site" }
steps = [
  { call = { delegate = { to = { new_worker = { role = "Site", charter = "Writes the site." } }, task = { new = { title = "Write the site", ask = "One page.", attachments = [] } }, effort = "low" } }, save = "site" },
  { call = { wait = { on = { report = "{{site.task}}" }, task = "{{input:Task}}", progress = { note = "The site is delegated.", done = 10 } } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Chief\n", input_contains = "The site is built." }
repeat = true
steps = [
  { call = { review = { task = "{{input:Report on}}", verdict = "accept" } } },
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "Shipped." } } },
]

[[turn]]
repeat = true
steps = [{ text = "noted" }]
"#;

#[tokio::test(flavor = "multi_thread")]
async fn a_failing_check_on_a_workers_merge_tells_the_worker_why() {
    let env = Env::new();
    let toml = |s: &str| s.replace('\n', "\\n");
    let script = EVERY_MERGE
        .replace("\"SECOND\"", &format!("\"{}\"", toml(SECOND)))
        .replace("\"FIRST\"", &format!("\"{}\"", toml(FIRST)));
    std::fs::write(env.scripts.join("fake.toml"), script).unwrap();
    let mut daemon = env.spawn();
    let client = env.client().await;
    let project = create_project(&client, &env, "fernleaf").await;
    client
        .change_setting(project, SettingChange::MergeReview(Some(MergeReview::None)))
        .await
        .unwrap();
    let data = env.data.display().to_string();
    // The builder chose every merge.
    let check = CheckCommand {
        command: format!(
            "if [ -e '{data}/drivers.json' ]; then echo 'the check saw the daemon data'; else \
             echo 'contained'; fi; grep -q 'Fernleaf Farms' site.html || {{ echo 'test \
             site::names_the_farm ... FAILED'; exit 3; }}"
        ),
        dir: "".into(),
        limit: Duration::from_secs(60),
        network: false,
        gates: CheckGates::Every,
    };
    client
        .change_setting(project, SettingChange::Check(Some(check)))
        .await
        .unwrap();
    client
        .send_chat(project, "Ship it", vec![], None)
        .await
        .unwrap();
    let (written, why) = client
        .wait_for(WAIT * 4, |s| {
            let p = s.projects.get(&project)?;
            let t = p.tasks().find(|t| t.task.title == "Write the site")?;
            let run = p
                .thread(Target::Task(t.task.id))?
                .iter()
                .find_map(|e| match &e.said {
                    Said::Check(r) => Some(r.clone()),
                    _ => None,
                })?;
            // The reason stays in the log; the fold clears it once the worker reports again.
            Some((t.task.id, run))
        })
        .await
        .unwrap_or_else(|_| panic!("the worker's merge is checked\n{}", dump(&client, project)));
    assert_eq!(why.outcome, CheckOutcome::Failed { exit: Some(3) });
    if common::available::sandbox_works() {
        assert!(why.output.contains("contained"), "{}", why.output);
    }
    let task = client
        .wait_for(WAIT * 4, |s| {
            let p = s.projects.get(&project)?;
            let task = builders_task(p)?;
            matches!(p.task(task)?.state, TaskState::Done(..)).then_some(task)
        })
        .await
        .unwrap_or_else(|_| panic!("the fixed work reaches main\n{}", dump(&client, project)));
    let p = client.project(project).unwrap();
    // The worker was told why in the words it was sent back with, and its lead that the work
    // did not reach its branch; the lead reported once it had.
    let (worker, tech) = (
        p.agents().find(|a| a.role == "Site").unwrap().id,
        p.agents().find(|a| a.role == "Tech").unwrap().id,
    );
    let log = client
        .read_events_before(project, None, 5_000)
        .await
        .unwrap();
    let told = |agent, what: &dyn Fn(&InboxItem) -> bool| {
        log.iter().any(|e| {
            matches!(&e.event, ProjectEvent::Agent { agent: a, event: AgentEvent::Delivered { what: item, .. } }
                if *a == agent && what(item))
        })
    };
    let sent_back = log.iter().find_map(|e| match &e.event {
        ProjectEvent::Task {
            task: t,
            event: x100_core::task::TaskEvent::MergeFailed { conflict, .. },
        } if *t == written => Some(conflict.clone()),
        _ => None,
    });
    let sent_back = sent_back.expect("the worker's merge failed");
    assert!(
        sent_back.contains("names_the_farm ... FAILED"),
        "{sent_back}"
    );
    assert!(told(
        worker,
        &|i| matches!(i, InboxItem::Task { task: t } if *t == written)
    ));
    assert!(told(tech, &|i| matches!(
        i,
        InboxItem::NotMerged { task: t, why } if *t == written && why.contains("names_the_farm ... FAILED")
    )));
    let runs: Vec<_> = p
        .thread(Target::Task(written))
        .unwrap()
        .iter()
        .filter_map(|e| match &e.said {
            Said::Check(r) => Some(r.outcome.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(
        runs,
        [CheckOutcome::Failed { exit: Some(3) }, CheckOutcome::Passed]
    );
    let dir = Path::new(&env.project_dir("fernleaf")).to_path_buf();
    assert_eq!(
        std::fs::read_to_string(dir.join("site.html")).unwrap(),
        SECOND
    );
    assert!(p.task(task).is_some());
    daemon.terminate();
}

/// The lead waits on the merge of the work it accepted, and reports once its wait is over. With
/// `after_it_lands`, the lead makes that call only once the daemon has told it the merge is done:
/// it waits on a job that never fires meanwhile, and the word of the merge wakes it. Without, it
/// waits in the turn that accepts, which a merge that lands in the accept has already ended.
fn waits_on_the_merge(after_it_lands: bool) -> String {
    let lead_waits = r#"[[turn]]
when = { start_pack_contains = "ROLE: Tech\n", input_contains = "Report on: " }
repeat = true
steps = [
  { call = { review = { task = "{{input:Report on}}", verdict = "accept" } } },
  { call = { wait = { on = { merge = "{{input:Report on}}" }, task = "{{input:Current task}}", progress = { note = "The site's merge is checked.", done = 80 } } } },
]
"#;
    let told_done = r#"[[turn]]
when = { start_pack_contains = "ROLE: Tech\n", input_contains = "It landed on main." }
repeat = true
steps = [
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "The site is built." } } },
]
"#;
    assert!(EVERY_MERGE.contains(lead_waits) && EVERY_MERGE.contains(told_done));
    let reports = r#"[[turn]]
when = { start_pack_contains = "ROLE: Tech\n", input_contains = "Your wait is over" }
repeat = true
steps = [
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "The site is built." } } },
]
"#;
    let script = if after_it_lands {
        EVERY_MERGE
            .replace(
                lead_waits,
                r#"[[turn]]
when = { start_pack_contains = "ROLE: Tech\n", input_contains = "Report on: " }
repeat = true
steps = [
  { call = { review = { task = "{{input:Report on}}", verdict = "accept" } }, save = "accepted" },
  { call = { schedule = { when = { once = { at = 1894387600000 } }, does = { wake = { agent = "{{pack:Your id}}", note = "Never." } } } }, save = "never" },
  { call = { wait = { on = { job = "{{never.job}}" }, task = "{{input:Current task}}", progress = { note = "The site's merge is checked.", done = 80 } } } },
]
"#,
            )
            .replace(
                told_done,
                &format!(
                    r#"[[turn]]
when = {{ start_pack_contains = "ROLE: Tech\n", input_contains = "It landed on main." }}
steps = [
  {{ call = {{ cancel_job = {{ job = "{{{{never.job}}}}" }} }} }},
  {{ call = {{ wait = {{ on = {{ merge = "{{{{accepted.task}}}}" }}, task = "{{{{input:Current task}}}}", progress = {{ note = "The site is merged.", done = 90 }} }} }} }},
]

{reports}"#
                ),
            )
    } else {
        EVERY_MERGE.replace(lead_waits, &format!("{lead_waits}\n{reports}"))
    };
    let toml = |s: &str| s.replace('\n', "\\n");
    script
        .replace("\"SECOND\"", &format!("\"{}\"", toml(SECOND)))
        .replace("\"FIRST\"", &format!("\"{}\"", toml(FIRST)))
}

/// A lead whose `wait` on a merge comes after the merge ended, at the daemon tests' limit of one
/// turn without progress: the wait is over at once with what came of the merge, the turn counts
/// as having waited, and every task ends Done with nothing in the builder's list.
async fn a_wait_after_the_merge(check: Option<CheckGates>, after_it_lands: bool) {
    let env = Env::new();
    std::fs::write(
        env.scripts.join("fake.toml"),
        waits_on_the_merge(after_it_lands),
    )
    .unwrap();
    let mut daemon = env.spawn();
    let client = env.client().await;
    let project = create_project(&client, &env, "fernleaf").await;
    client
        .change_setting(project, SettingChange::MergeReview(Some(MergeReview::None)))
        .await
        .unwrap();
    // The chief reflects once its report on the builder's task is accepted, in a task of its own
    // that opens after the three below are Done and runs on: a read of "every task" raced it,
    // seeing it in progress whenever the machine was slow. It is not what this test is about.
    client
        .change_setting(
            project,
            SettingChange::Reflect {
                when: AutoTrigger::Accepted,
                on: false,
            },
        )
        .await
        .unwrap();
    if let Some(gates) = check {
        let check = CheckCommand {
            command: "true".into(),
            dir: "".into(),
            limit: Duration::from_secs(60),
            network: false,
            gates,
        };
        client
            .change_setting(project, SettingChange::Check(Some(check)))
            .await
            .unwrap();
    }
    client
        .send_chat(project, "Ship it", vec![], None)
        .await
        .unwrap();
    client
        .wait_for(WAIT * 4, |s| {
            let p = s.projects.get(&project)?;
            let done = |title| {
                p.tasks()
                    .any(|t| t.task.title == title && matches!(t.state, TaskState::Done(..)))
            };
            (done("Ship it") && done("Build the site") && done("Write the site")).then_some(())
        })
        .await
        .unwrap_or_else(|_| panic!("every task ends Done\n{}", dump(&client, project)));
    let p = client.project(project).unwrap();
    assert!(
        p.tasks().all(|t| matches!(t.state, TaskState::Done(..))),
        "{}",
        dump(&client, project)
    );
    assert!(
        p.waiting().is_empty(),
        "nothing reaches the builder's list: {:?}",
        p.waiting()
    );
    let tech = p.agents().find(|a| a.role == "Tech").unwrap().id;
    let log = client
        .read_events_before(project, None, 5_000)
        .await
        .unwrap();
    let merged = log
        .iter()
        .find(|e| {
            matches!(&e.event, ProjectEvent::Task { event: x100_core::task::TaskEvent::Merged { .. }, task }
                if p.task(*task).is_some_and(|t| t.task.title == "Write the site"))
        })
        .expect("the worker's merge landed")
        .seq;
    let opened = log
        .iter()
        .find_map(|e| match &e.event {
            ProjectEvent::Agent {
                agent,
                event: AgentEvent::WaitOpened(w),
            } if *agent == tech && matches!(w.on, x100_core::wait::WaitOn::Merge(_)) => {
                Some((e.seq, w.id))
            }
            _ => None,
        })
        .expect("the lead's wait on the merge was carried out");
    assert!(merged < opened.0, "the merge landed before the lead waited");
    let ended = log
        .iter()
        .find(|e| {
            matches!(&e.event, ProjectEvent::Agent { event: AgentEvent::WaitEnded { wait, end: x100_core::wait::WaitEnd::Satisfied }, .. }
                if *wait == opened.1)
        })
        .expect("the wait ended")
        .seq;
    assert_eq!(ended.0, opened.0.0 + 1, "the wait was over at once");
    daemon.terminate();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_wait_on_a_merge_that_landed_in_the_accept_is_over_at_once() {
    a_wait_after_the_merge(None, false).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_wait_on_a_merge_whose_check_passed_before_the_call_is_over_at_once() {
    a_wait_after_the_merge(Some(CheckGates::Every), true).await;
}

/// A daemon killed while a check ran, or while a merge was being made, leaves the check's copy of
/// the files and the merge's worktree in the project's store; the next daemon clears both as it
/// starts, the worktree's registration with it, whether or not that merge is ever made again.
#[tokio::test(flavor = "multi_thread")]
async fn leftovers_of_a_killed_daemons_checks_and_merges_are_cleared_at_the_next_start() {
    let env = env();
    let mut daemon = env.spawn();
    let client = env.client().await;
    let project = create_project(&client, &env, "fernleaf").await;
    let dir = env.project_dir("fernleaf");
    let code = Path::new(&dir);
    client
        .wait_for(WAIT, |s| {
            let p = s.projects.get(&project)?;
            p.project()?.code_dir.as_ref()?;
            Some(())
        })
        .await
        .expect("the project has its code directory");
    daemon.terminate();

    let store = x100_store::project_dir(&env.data, project);
    let copy = store.join("checks").join("tsk_left").join("files");
    std::fs::create_dir_all(&copy).unwrap();
    std::fs::write(copy.join("site.html"), FIRST).unwrap();
    if git(code, &["rev-list", "--all"]).trim().is_empty() {
        git(
            code,
            &[
                "-c",
                "user.name=b",
                "-c",
                "user.email=b@x",
                "commit",
                "--allow-empty",
                "-qm",
                "start",
            ],
        );
    }
    let scratch = store.join("merges").join("tsk_left");
    let at = scratch.display().to_string();
    git(code, &["worktree", "add", "-q", "--detach", &at, "HEAD"]);
    assert!(git(code, &["worktree", "list", "--porcelain"]).contains(&at));

    let mut daemon = env.spawn();
    let client = env.client().await;
    client
        .wait_for(WAIT, |s| s.projects.get(&project).map(|_| ()))
        .await
        .expect("the project is served again");
    assert!(!store.join("checks").exists(), "the check's copy is gone");
    assert!(!scratch.exists(), "the merge's worktree is gone");
    assert!(
        !git(code, &["worktree", "list", "--porcelain"]).contains(&at),
        "and no longer registered"
    );
    daemon.terminate();
}
