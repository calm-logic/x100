//! A builder's task that ends Done has its work on main, when every manager's `wait` is held and
//! answered inside its turn. A model may end its turn after reading what answered its wait,
//! without a report or another wait, as the scripted models of `x100-app`'s `real_e2e` do. That
//! turn left its task, so it is nudged like any other. Counting it as one that waited left Tech
//! idle for ever with its worker's report already read, and the brief's run never finished
//! (tsk_01M8JJVSTY92NFNZE6SKAFR9BD).
//!
//! The chief hands the brief to Tech, Tech to a worker, Page, which writes `shipped.txt`. Each
//! manager accepts, waits on the merge and reports, and the work is checked on main by commit.

mod common;

use common::{DaemonProc, Env, create_project, until};
use x100_core::fold::ProjectState;
use x100_core::id::TaskId;
use x100_core::task::{Outcome, TaskState};

const SCRIPT: &str = r##"
[harness]
name = "fake-anthropic"
supports = { holds_calls = true }

[[model]]
model = "fake-small"
context_window = 200000
efforts = ["low", "medium", "high"]
price = { input = 1.0, output = 5.0 }

[[turn]]
when = { start_pack_contains = "PROJECT: not set up yet" }
steps = [{ call = { set_up_project = { name = "ship", intent = "Ship a page.", brief = "{{input}}" } } }]

[[turn]]
when = { start_pack_contains = "ROLE: Chief\n", input_contains = "A task for you: SHIP" }
steps = [
  { call = { form_team = { leads = [{ role = "Tech", charter = "Builds it.", effort = { min = "low", max = "high" }, budget = 5000000 }] } }, save = "team" },
  { call = { delegate = { to = { child = "{{team.Tech}}" }, task = { new = { title = "Ship the page", ask = "Ship shipped.txt.", attachments = [] } }, effort = "low" } }, save = "story" },
  { call = { wait = { on = { report = "{{story.task}}" }, task = "{{input:Current task}}", progress = { note = "Tech ships it.", done = 10 } } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Chief\n", input_contains = "A report on Ship the page" }
steps = [
  { call = { review = { task = "{{input:Report on}}", verdict = "accept" } } },
  { call = { wait = { on = { merge = "{{input:Report on}}" }, task = "{{input:Current task}}", progress = { note = "Merging Tech's work.", done = 80 } } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Chief\n", input_contains = "Your wait is over" }
steps = [
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "shipped.txt is in." } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Tech\n", input_contains = "A task for you: Ship the page" }
steps = [
  { call = { delegate = { to = { new_worker = { role = "Page", charter = "Writes the page." } }, task = { new = { title = "Write the page", ask = "Write shipped.txt.", attachments = [] } }, effort = "low" } }, save = "page" },
  { call = { wait = { on = { report = "{{page.task}}" }, task = "{{input:Current task}}", progress = { note = "Page writes it.", done = 10 } } } },
]

# Tech reads the report that answered its wait and ends its turn there.
[[turn]]
when = { start_pack_contains = "ROLE: Tech\n", input_contains = "A report on Write the page" }
steps = [{ text = "Waiting on the page." }]

# The nudge: Tech accepts the report it read, waits on the merge and reports.
[[turn]]
when = { start_pack_contains = "ROLE: Tech\n", input_contains = "neither reported nor waited on" }
steps = [
  { call = { review = { task = "{{page.task}}", verdict = "accept" } } },
  { call = { wait = { on = { merge = "{{page.task}}" }, task = "{{input:Task}}", progress = { note = "Merging Page's work.", done = 80 } } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Tech\n", input_contains = "Your wait is over" }
steps = [
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "The page is in." } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Page\n", input_contains = "A task for you: Write the page" }
steps = [
  { write = "shipped.txt", content = "Shipped by Page.\n" },
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "shipped.txt is written." } } },
]

[[turn]]
repeat = true
steps = [{ text = "noted" }]
"##;

fn titled(p: &ProjectState, title: &str) -> Option<TaskId> {
    p.tasks().find(|t| t.task.title == title).map(|t| t.task.id)
}

fn git(dir: &str, args: &[&str]) -> Option<String> {
    let out = std::process::Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
        .expect("git runs");
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).trim().to_owned())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_done_builder_task_has_its_work_on_main_when_waits_are_answered_inside_turns() {
    let env = Env::new();
    std::fs::write(env.scripts.join("fake.toml"), SCRIPT).unwrap();
    let daemon = DaemonProc::spawn(env.daemon_args(std::path::Path::new(env!(
        "CARGO_BIN_EXE_x100d-fake-harness"
    ))));
    let client = env.client().await;
    let project = create_project(&client, &env, "ship").await;
    // Tech's turn that ends after its wait is answered is nudged once; `create_project`'s limit
    // of one turn would give the task up instead.
    client
        .request(x100_proto::SetDaemonSetting {
            setting: x100_core::settings::DaemonSetting::TurnsWithoutProgress(3),
        })
        .await
        .expect("the setting is taken");
    client
        .send_chat(project, "SHIP", vec![], None)
        .await
        .unwrap();

    let brief = until(&client, project, "the brief's task is open", |p| {
        p.tasks()
            .find(|t| t.task.title.starts_with("SHIP"))
            .map(|t| t.task.id)
    })
    .await;
    let page = until(&client, project, "Tech hands the page on", |p| {
        titled(p, "Write the page")
    })
    .await;
    let p = until(&client, project, "the brief's task is done", |p| {
        matches!(p.task(brief).map(|t| &t.state), Some(TaskState::Done(..))).then(|| p.clone())
    })
    .await;
    let dir = env.project_dir("ship");
    // Page's commit: its branch's last, the one that added the file.
    let writer = p
        .agents()
        .find(|a| a.role == "Page")
        .expect("Page was formed")
        .id;
    let commit = git(
        &dir,
        &[
            "log",
            "-1",
            "--format=%H",
            &p.branches()
                .find(|b| b.worker == writer)
                .expect("Page's branch for its task")
                .name,
            "--",
            "shipped.txt",
        ],
    )
    .filter(|c| !c.is_empty())
    .expect("Page's work is committed on its branch");
    assert!(
        matches!(p.task(page).map(|t| &t.state), Some(TaskState::Done(..))),
        "Page's task is done: {:?}",
        p.task(page).map(|t| &t.state)
    );

    let Some(TaskState::Done(_, report)) = p.task(brief).map(|t| &t.state) else {
        unreachable!()
    };
    assert_eq!(report.outcome, Outcome::Completed);
    assert!(
        git(&dir, &["merge-base", "--is-ancestor", &commit, "main"]).is_some(),
        "Page's commit {commit} for the brief's Done task is not on main; main is {:?}",
        git(&dir, &["log", "--oneline", "main"])
    );
    assert_eq!(
        git(&dir, &["show", "main:shipped.txt"]).as_deref(),
        Some("Shipped by Page."),
        "shipped.txt is on main as Page wrote it"
    );
    drop(daemon);
}
