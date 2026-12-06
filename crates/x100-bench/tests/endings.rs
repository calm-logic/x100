//! How a run ends when it does not end at its budget. A question the operator's script answers
//! is answered and counted; one it has no answer for ends the run as blocked, at once. A run in
//! which nothing happens with money left ends idle, and one that runs past its wall-clock limit
//! ends there. A run whose runner is killed, or whose daemon is, can be told from a finished one,
//! and the next run of its number starts again cleanly.

mod common;

use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use x100_bench::arm::Arm;
use x100_bench::record::Ending;
use x100_bench::run::{Found, found};
use x100_bench::task::{Rule, Task, Waits};

/// The chief asks the builder a question at once, and goes on when answered.
const ASKS: &str = r#"
[harness]
name = "fake-anthropic"

[[model]]
model = "fake-small"
context_window = 200000
efforts = ["low", "medium", "high"]
price = { input = 1.0, output = 5.0 }

# The builder's answer is a message in reply to the question, so this comes first.
[[turn]]
when = { input_contains = "In reply to: " }
steps = [
  { usage = { input = 1000, output = 100, cost_micros = 250000 } },
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "Done.", no_evidence = "Nothing to show.", coverage = [{ requirement = "Record the request", spec = "BRD: Request", met = true, how = "Read the draft BRD." }] } } },
]

[[turn]]
when = { input_contains = "A message from the builder." }
steps = [
  { call = { write_spec = { spec = "brd", status = "draft", body = "Business requirements\n## Request\nLend books." } } },
  { call = { raise_task = { title = "Lend books", ask = "Lend books.", attachments = [], serves = { spec = "brd", section = "Request" } } }, save = "requested" },
  { call = { start_task = { task = "{{requested.task}}" } } },
  { usage = { input = 1000, output = 100, cost_micros = 250000 } },
  { call = { message = { to = "builder", body = "Should the page be green or blue?", attachments = [] } }, save = "q" },
  { call = { wait = { task = "{{requested.task}}", progress = { note = "Asked.", done = 10 } } } },
]

[[turn]]
when = { input_contains = "A task for you: Round" }
repeat = true
steps = [
  { usage = { input = 1000, output = 100, cost_micros = 250000 } },
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "Done.", no_evidence = "Nothing to show.", coverage = [{ requirement = "Record the request", spec = "BRD: Request", met = true, how = "Read the draft BRD." }] } } },
]

[[turn]]
repeat = true
steps = [{ text = "nothing to do" }]
"#;

#[tokio::test(flavor = "multi_thread")]
async fn a_question_is_answered_by_the_script_and_without_an_answer_the_run_is_blocked() {
    let Some(browser) = common::skip() else {
        return;
    };
    let dir = common::dir();
    let task_dir = common::small_task(dir.path(), &["01-"], "1.0", "1.0", &[]);
    let script = dir.path().join("asks.toml");
    std::fs::write(&script, ASKS).unwrap();
    let mut task = Task::read(&task_dir).unwrap();
    task.scripts.team = script;

    // With the script's answer: the operator writes it once, it is counted, and the run goes on
    // to its budget.
    let out = dir.path().join("answered");
    let answered = x100_bench::run::run(&mut common::plan(&task, Arm::Fixed, 1, &out, &browser))
        .await
        .unwrap();
    assert_eq!(
        answered.ending,
        Ending::Budget,
        "{}",
        answered.ending.words()
    );
    let acts: Vec<_> = answered
        .operator
        .iter()
        .map(|a| (a.waits, a.did.clone()))
        .collect();
    assert_eq!(
        acts,
        [
            (None, "sent the brief".to_owned()),
            (
                Some(Waits::Question),
                "wrote: I am away and cannot answer. Decide as you think best, say what you \
                 decided, and carry on."
                    .to_owned()
            ),
        ]
    );
    assert!(answered.operator[1].what.contains("green or blue"));

    // Without one: the run ends, blocked, naming the question, and does not wait for anything.
    task.operator.on.remove(&Waits::Question);
    let out = dir.path().join("blocked");
    let started = Instant::now();
    let blocked = x100_bench::run::run(&mut common::plan(&task, Arm::Fixed, 1, &out, &browser))
        .await
        .unwrap();
    match &blocked.ending {
        Ending::Blocked { on } => assert!(on.contains("green or blue"), "{on}"),
        other => panic!("not blocked: {other:?}"),
    }
    assert!(started.elapsed() < Duration::from_secs(120));
    assert_eq!(blocked.operator.len(), 1, "only the brief");
    assert_eq!(found(&out.join("fixed-1")), Found::Finished);
}

/// The chief reports round 1 and then does nothing: it neither works nor reports again.
const STOPS: &str = r#"
[harness]
name = "fake-anthropic"

[[model]]
model = "fake-small"
context_window = 200000
efforts = ["low", "medium", "high"]
price = { input = 1.0, output = 5.0 }

[[turn]]
when = { input_contains = "A message from the builder." }
steps = [
  { call = { write_spec = { spec = "brd", status = "draft", body = "Business requirements\n## Request\nLend books." } } },
  { call = { raise_task = { title = "Lend books", ask = "Lend books.", attachments = [], serves = { spec = "brd", section = "Request" } } }, save = "requested" },
  { call = { start_task = { task = "{{requested.task}}" } } },
  { usage = { input = 1000, output = 100, cost_micros = 250000 } },
  { call = { report = { task = "{{requested.task}}", outcome = "completed", summary = "Done.", no_evidence = "Nothing to show.", coverage = [{ requirement = "Record the request", spec = "BRD: Request", met = true, how = "Read the request back from the draft BRD." }] } } },
]

[[turn]]
repeat = true
steps = [{ text = "nothing to do" }]
"#;

/// The chief reports every round at once, for as long as there is money.
const GOES_ON: &str = r#"
[harness]
name = "fake-anthropic"

[[model]]
model = "fake-small"
context_window = 200000
efforts = ["low", "medium", "high"]
price = { input = 1.0, output = 5.0 }

[[turn]]
when = { input_contains = "A message from the builder." }
steps = [
  { call = { write_spec = { spec = "brd", status = "draft", body = "Business requirements\n## Request\nLend books." } } },
  { call = { raise_task = { title = "Lend books", ask = "Lend books.", attachments = [], serves = { spec = "brd", section = "Request" } } }, save = "requested" },
  { call = { start_task = { task = "{{requested.task}}" } } },
  { usage = { input = 1000, output = 100, cost_micros = 100000 } },
  { call = { report = { task = "{{requested.task}}", outcome = "completed", summary = "Done.", no_evidence = "Nothing to show.", coverage = [{ requirement = "Record the request", spec = "BRD: Request", met = true, how = "Read the draft BRD." }] } } },
]

[[turn]]
when = { input_contains = "A task for you: " }
repeat = true
steps = [
  { usage = { input = 1000, output = 100, cost_micros = 100000 } },
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "Done.", no_evidence = "Nothing to show.", coverage = [{ requirement = "Record the request", spec = "BRD: Request", met = true, how = "Read the draft BRD." }] } } },
]

[[turn]]
repeat = true
steps = [{ text = "nothing to do" }]
"#;

#[tokio::test(flavor = "multi_thread")]
async fn a_run_in_which_nothing_happens_with_money_left_ends_idle() {
    let Some(browser) = common::skip() else {
        return;
    };
    let dir = common::dir();
    let task_dir = common::small_task(dir.path(), &["01-"], "1.0", "1.0", &[]);
    let script = dir.path().join("stops.toml");
    std::fs::write(&script, STOPS).unwrap();
    let mut task = Task::read(&task_dir).unwrap();
    task.scripts.team = script;
    // What the chief leaves undone is left to it, so nothing waits on the operator either.
    task.operator.on.insert(Waits::GaveUp, Rule::Leave);
    task.operator.on.insert(Waits::Unanswered, Rule::Leave);
    let out = dir.path().join("out");
    let idle = x100_bench::run::run(&mut common::plan(&task, Arm::Fixed, 1, &out, &browser))
        .await
        .unwrap();
    assert_eq!(idle.ending, Ending::Idle, "{}", idle.ending.words());
    assert!(
        idle.spent < idle.given.budget,
        "money was left: {:?}",
        idle.spent
    );
    assert_eq!(idle.rounds.iter().filter(|r| r.scored).count(), 1);
    assert_eq!(found(&out.join("fixed-1")), Found::Finished);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_run_past_its_wall_clock_limit_ends_there() {
    let Some(browser) = common::skip() else {
        return;
    };
    let dir = common::dir();
    let task_dir = common::small_task(dir.path(), &["01-"], "100.0", "1.0", &[]);
    let script = dir.path().join("goes-on.toml");
    std::fs::write(&script, GOES_ON).unwrap();
    let mut task = Task::read(&task_dir).unwrap();
    task.scripts.team = script;
    let out = dir.path().join("out");
    let mut plan = common::plan(&task, Arm::Fixed, 1, &out, &browser);
    plan.wall_limit = Duration::from_secs(20);
    let started = Instant::now();
    let ran = x100_bench::run::run(&mut plan).await.unwrap();
    assert_eq!(ran.ending, Ending::WallClock, "{}", ran.ending.words());
    assert!(started.elapsed() < Duration::from_secs(60));
    assert!(ran.spent < ran.given.budget);
    assert!(
        ran.rounds.iter().filter(|r| r.scored).count() >= 2,
        "it was going on: {:?}",
        ran.rounds.len()
    );
    assert_eq!(found(&out.join("fixed-1")), Found::Finished);
}

fn alive(pid: u32) -> bool {
    let out = Command::new("ps")
        .args(["-o", "stat=", "-p", &pid.to_string()])
        .output()
        .expect("ps");
    let stat = String::from_utf8_lossy(&out.stdout).trim().to_owned();
    !stat.is_empty() && !stat.starts_with('Z')
}

/// The daemon a run in `dir` wrote down, once it is up.
fn daemon_of(dir: &std::path::Path) -> u32 {
    let until = Instant::now() + Duration::from_secs(60);
    loop {
        if let Ok(text) = std::fs::read_to_string(dir.join("running.json"))
            && let Ok(v) = serde_json::from_str::<serde_json::Value>(&text)
            && let Some(pid) = v["daemon"].as_u64()
            && dir.join("data/x100d.sock").exists()
        {
            return pid as u32;
        }
        assert!(
            Instant::now() < until,
            "no daemon came up in {}",
            dir.display()
        );
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn kill(pid: u32) {
    let _ = nix::sys::signal::kill(
        nix::unistd::Pid::from_raw(pid as i32),
        nix::sys::signal::Signal::SIGKILL,
    );
}

/// A run of the fixed arm, killed part way by `kill` in the directory of its own it is given, and
/// what then holds: the kind of run its directory holds after the kill, and that it then starts
/// again and finishes at its budget.
struct Killed {
    task_dir: std::path::PathBuf,
    task: Task,
    out: std::path::PathBuf,
    browser: std::path::PathBuf,
    _dir: tempfile::TempDir,
}

impl Killed {
    fn new() -> Option<Killed> {
        let browser = common::skip()?;
        let dir = common::dir();
        // The team's script needs $3: its Tech lead is given $2.
        let task_dir = common::small_task(dir.path(), &["01-"], "3.0", "3.0", &[]);
        Some(Killed {
            task: Task::read(&task_dir).unwrap(),
            task_dir,
            out: dir.path().join("out"),
            browser,
            _dir: dir,
        })
    }

    fn runner(&self) -> std::process::Child {
        Command::new(env!("CARGO_BIN_EXE_x100-bench"))
            .args(["run", "--arm", "fixed"])
            .arg("--task")
            .arg(&self.task_dir)
            .arg("--out")
            .arg(&self.out)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("the runner starts")
    }

    fn run_dir(&self) -> std::path::PathBuf {
        self.out.join("fixed-1")
    }

    async fn again(&self) -> Result<x100_bench::record::RunResult, String> {
        let mut plan = common::plan(&self.task, Arm::Fixed, 1, &self.out, &self.browser);
        x100_bench::run::run(&mut plan).await
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_run_whose_runner_was_killed_is_told_from_a_finished_one_and_starts_again() {
    let Some(k) = Killed::new() else {
        return;
    };
    // The runner killed: its daemon is left running, and the run has no result.
    let mut child = k.runner();
    let daemon = daemon_of(&k.run_dir());
    child.kill().unwrap();
    child.wait().unwrap();
    assert_eq!(found(&k.run_dir()), Found::Killed);
    assert!(alive(daemon), "the daemon outlives its runner");
    // Started again, the run stops the daemon it left, empties its directory and runs anew.
    let result = k.again().await.unwrap();
    assert_eq!(result.ending, Ending::Budget, "{}", result.ending.words());
    assert_eq!(found(&k.run_dir()), Found::Finished);
    assert!(!alive(daemon), "the old daemon was stopped");
    assert!(k.again().await.unwrap_err().contains("finished run"));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_run_whose_runner_and_daemon_were_killed_starts_again() {
    let Some(k) = Killed::new() else {
        return;
    };
    let mut child = k.runner();
    let daemon = daemon_of(&k.run_dir());
    kill(daemon);
    child.kill().unwrap();
    child.wait().unwrap();
    assert_eq!(found(&k.run_dir()), Found::Killed);
    let result = k.again().await.unwrap();
    assert_eq!(result.ending, Ending::Budget, "{}", result.ending.words());
    assert_eq!(found(&k.run_dir()), Found::Finished);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_run_whose_daemon_was_killed_under_it_fails_and_starts_again() {
    let Some(k) = Killed::new() else {
        return;
    };
    // The daemon killed under a running runner: the run ends at once as failed, and the next
    // run of its number starts again.
    let mut child = k.runner();
    let dir = k.run_dir();
    let daemon = daemon_of(&dir);
    // Once the objective is set, the runner is watching the rounds.
    let until = Instant::now() + Duration::from_secs(60);
    while common::find(&dir.join("data/projects"), "suite.toml").is_empty() {
        assert!(Instant::now() < until, "the objective was never set");
        std::thread::sleep(Duration::from_millis(100));
    }
    std::thread::sleep(Duration::from_secs(1));
    kill(daemon);
    let until = Instant::now() + Duration::from_secs(60);
    while child.try_wait().unwrap().is_none() {
        assert!(
            Instant::now() < until,
            "the runner noticed its daemon was gone"
        );
        std::thread::sleep(Duration::from_millis(100));
    }
    assert_eq!(found(&dir), Found::Failed);
    let result = k.again().await.unwrap();
    assert_eq!(result.ending, Ending::Budget, "{}", result.ending.words());
    assert_eq!(found(&dir), Found::Finished);
}
