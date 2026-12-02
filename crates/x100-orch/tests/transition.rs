//! The one-off transition to landings on main, on the fake harness, real git and the real store.
//! Tech's worker finishes two tasks, which land; the repository is then put back as the build
//! before landings on main left a project in use: the work on a lead's branch, main without it,
//! and main moved on by the builder. `land_accepted` lands each accepted task's own branch on main
//! through the guard, oldest accept first, and lists the one that conflicts, with why.

mod common;

use std::process::Command;

use common::*;
use x100_core::task::TaskState;
use x100_orch::{Transitioned, land_accepted};

const SCRIPT: &str = r#"
[harness]
name = "fake-transition"

[[model]]
model = "fake-one"
context_window = 200000
cache_lifetime_secs = 604800
efforts = ["low", "medium", "high", "max"]
price = { input = 1.0, output = 5.0 }

[[turn]]
when = { start_pack_contains = "ROLE: Chief\n", input_contains = "Ship them" }
steps = [
  { call = { form_team = { leads = [{ role = "Tech", charter = "Runs the code.", effort = { min = "low", max = "high" }, budget = 10000000 }] } }, save = "team" },
  { call = { delegate = { to = { child = "{{team.Tech}}" }, task = { new = { title = "Ship them", ask = "Ship them.", attachments = [] } }, effort = "medium" } }, save = "r" },
  { call = { wait = { on = { report = "{{r.task}}" }, task = "{{input:Current task}}", progress = { note = "With Tech.", done = 10 } } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Tech\n", input_contains = "A task for you: Ship them" }
steps = [
  { call = { create_worker = { role = "Coder", charter = "Writes code.", manager = false, max_concurrency = 1 } }, save = "c" },
  { call = { delegate = { to = { child = "{{c.agent}}" }, task = { new = { title = "Write alpha", ask = "Alpha.", attachments = [] } }, effort = "low" } } },
  { call = { delegate = { to = { child = "{{c.agent}}" }, task = { new = { title = "Write beta", ask = "Beta.", attachments = [] } }, effort = "low" } }, save = "b" },
  { call = { wait = { on = { report = "{{b.task}}" }, task = "{{input:Current task}}", progress = { note = "Coder writes.", done = 20 } } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Tech\n", input_contains = "Written." }
repeat = true
steps = [
  { call = { review = { task = "{{input:Report on}}", verdict = "accept" } } },
  { call = { schedule = { when = { once = { at = 1894387600000 } }, does = { wake = { agent = "{{pack:Your id}}", note = "Later." } } } }, save = "later" },
  { call = { wait = { on = { job = "{{later.job}}" }, task = "{{input:Current task}}", progress = { note = "Landing.", done = 50 } } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Coder\n", input_contains = "A task for you: Write alpha" }
steps = [
  { write = "alpha.txt", content = "alpha\n" },
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Written." } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Coder\n", input_contains = "A task for you: Write beta" }
steps = [
  { write = "beta.txt", content = "beta\n" },
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Written." } } },
]

[[turn]]
repeat = true
steps = [{ text = "Nothing for me here." }]
"#;

fn git(dir: &std::path::Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["-c", "user.name=b", "-c", "user.email=b@x"])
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

#[tokio::test(flavor = "multi_thread")]
async fn accepted_work_off_main_lands_task_by_task_and_a_conflict_is_listed() {
    let w = World::new(Setup::new(SCRIPT)).await;
    let dir = w.project_dir();
    let start = git(&dir, &["rev-parse", "HEAD"]);
    w.send("Ship them").await;
    w.until("both tasks are done", |s| {
        ["Write alpha", "Write beta"].iter().all(|t| {
            s.tasks()
                .any(|r| r.task.title == *t && matches!(r.state, TaskState::Done(..)))
        })
    })
    .await;
    w.settle().await;
    let s = w.state();

    // As the earlier build left it: the work on Tech's branch, main without it, and the builder's
    // own commit on main, which conflicts with beta.
    let tech = agent(&s, "Tech");
    git(&dir, &["branch", &format!("x100/{tech}-held"), "HEAD"]);
    git(&dir, &["reset", "-q", "--hard", &start]);
    std::fs::write(dir.join("beta.txt"), "the builder's beta\n").unwrap();
    git(&dir, &["add", "beta.txt"]);
    git(&dir, &["commit", "-qm", "the builder's own beta"]);

    let scratch = tempfile::tempdir().unwrap();
    let done = land_accepted(&s, &x100_store::Git::new(&dir), scratch.path());
    let lines: Vec<String> = done.iter().map(ToString::to_string).collect();
    assert_eq!(done.len(), 2, "{lines:#?}");
    assert!(
        matches!(&done[0], Transitioned::Landed { title, .. } if title == "Write alpha"),
        "{lines:#?}"
    );
    assert!(
        matches!(&done[1], Transitioned::Listed { title, why, .. } if title == "Write beta" && why.contains("beta.txt")),
        "{lines:#?}"
    );
    assert_eq!(
        std::fs::read_to_string(dir.join("alpha.txt")).unwrap(),
        "alpha\n"
    );
    assert_eq!(
        std::fs::read_to_string(dir.join("beta.txt")).unwrap(),
        "the builder's beta\n"
    );
    let message = git(&dir, &["log", "-1", "--format=%B"]);
    assert!(message.contains(": Write alpha\n"), "{message}");
    assert!(message.contains("Closes T-"), "{message}");

    // Run again, it finds alpha on main and lands nothing twice.
    let head = git(&dir, &["rev-parse", "HEAD"]);
    let again = land_accepted(&s, &x100_store::Git::new(&dir), scratch.path());
    assert!(
        matches!(again.as_slice(), [
            Transitioned::OnMain { title: a, .. },
            Transitioned::Listed { title: b, .. },
        ] if a == "Write alpha" && b == "Write beta"),
        "{again:#?}"
    );
    assert_eq!(git(&dir, &["rev-parse", "HEAD"]), head);
    w.finish().await;
}
