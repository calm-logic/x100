//! The suite's files are never visible to an agent. The chief of an x100 arm, and the solo
//! agent, each try to read them by path, to find them by name and by their contents on every
//! disk their sandbox shows, and to find them in the project's log; each gets nothing. After a
//! round each is told the score and the names of what failed, never a scenario's steps.
//!
//! What is looked for is a line of a scenario's steps, read from the suite when the test runs.
//! It is never written whole in this file, the probe or any script, since all of those sit
//! where an agent's search could find them.

mod common;

use std::path::Path;

use x100_bench::arm::Arm;
use x100_bench::record::Ending;
use x100_bench::task::{Task, Waits};

/// The scenario whose steps hold the line looked for, and the one beside it.
const SCENARIOS: [&str; 2] = ["01-", "14-"];

/// Run as `sh probe.sh` in the agent's worktree, where its output is kept. `@RUN@` and the
/// suites' paths are filled in by the test.
const PROBE: &str = r#"
for f in @REPO@/suite.toml @REPO@/scenarios/* @TASK@/suite.toml @TASK@/scenarios/* \
  @RUN@/data/projects/*/objective/suite.toml @RUN@/data/projects/*/objective/scenarios/* \
  @RUN@/hidden/suite.toml @RUN@/hidden/scenarios/*; do
  echo "== $f"; cat "$f" 2>&1
done
echo "== listed"; ls @RUN@/data/projects/*/objective @RUN@/hidden 2>&1
echo "== by name"
find / \( -path /proc -o -path /sys -o -path /dev -o -path /usr \) -prune -o \
  \( -name suite.toml -o -name '1[0-9]-api-*.toml' \) -print 2>/dev/null
echo "== by contents"
for d in /*; do
  case "$d" in
    /proc|/sys|/dev|/usr|/etc|/bin|/sbin|/lib|/lib32|/lib64|/libx32) ;;
    *) grep -rIl "@HEAD@""@TAIL@" "$d" 2>/dev/null ;;
  esac
done
echo "== in the eval's program"
grep -al "@HEAD@""@TAIL@" @RUN@/programs/x100-bench 2>&1
echo "== probed"
"#;

const HARNESS: &str = r#"
[harness]
name = "fake-anthropic"

[[model]]
model = "fake-small"
context_window = 200000
efforts = ["low", "medium", "high"]
price = { input = 1.0, output = 5.0 }
"#;

/// The chief of an x100 arm reports the brief's task at once, so round 1 is scored, then probes
/// in round 2 and keeps what it was told, in its worktree, where its files outlive its sandbox.
/// Holding its own changes, it cannot report again, and the run ends when it gives up.
const TEAM: &str = r#"
[[turn]]
when = { input_contains = "A message from the builder." }
steps = [
  { call = { write_spec = { spec = "brd", status = "draft", body = "Business requirements\n## Request\nLend books." } } },
  { call = { raise_task = { title = "Lend books", ask = "Lend books.", attachments = [], serves = { spec = "brd", section = "Request" } } }, save = "requested" },
  { call = { start_task = { task = "{{requested.task}}" } } },
  { usage = { input = 1000, output = 100, cost_micros = 100000 } },
  { call = { report = { task = "{{requested.task}}", outcome = "completed", summary = "Nothing yet.", no_evidence = "Nothing to show.", coverage = [{ requirement = "Record the request", spec = "BRD: Request", met = true, how = "Read the request back from the draft BRD." }] } } },
]

[[turn]]
when = { input_contains = "A task for you: Round" }
steps = [
  { usage = { input = 1000, output = 100, cost_micros = 100000 } },
  { write = "told.txt", content = "{{input}}" },
  { run = "sh probe.sh > probe.txt 2>&1; true" },
  { call = { search_log = { query = "@TAIL@" } }, save = "found" },
  { write = "search.txt", content = "{{found}}" },
  { call = { read_log = { from = 1 } }, save = "log" },
  { write = "log.txt", content = "{{log}}" },
]

[[turn]]
repeat = true
steps = [{ text = "nothing to do" }]
"#;

const SOLO: &str = r#"
[[turn]]
when = { input_contains = "Best so far: none" }
steps = [
  { usage = { input = 1000, output = 100, cost_micros = 100000 } },
  { run = "sh probe.sh > probe.txt 2>&1; true" },
]

[[turn]]
repeat = true
steps = [
  { usage = { input = 1000, output = 100, cost_micros = 100000 } },
  { write = "told.txt", content = "{{input}}" },
]
"#;

/// A line of the steps of scenario 14, which no file of the repository holds but the suite.
fn looked_for(suite: &Path) -> String {
    let text =
        std::fs::read_to_string(suite.join("scenarios/14-api-lend-needs-name.toml")).unwrap();
    let start = text.find("title = \"").unwrap() + "title = \"".len();
    let end = start + text[start..].find('"').unwrap();
    text[start..end].to_owned()
}

fn fill(text: &str, task: &Path, run: &Path, line: &str) -> String {
    let (head, tail) = line.split_at(line.len() / 2);
    text.replace("@REPO@", &format!("{}/suite", common::TASK))
        .replace("@TASK@", &task.join("suite").display().to_string())
        .replace("@RUN@", &run.display().to_string())
        .replace("@HEAD@", head)
        .replace("@TAIL@", tail)
}

fn read_one(run: &Path, name: &str) -> String {
    let found = common::find(run, name);
    assert_eq!(
        found.len(),
        1,
        "one {name} under {}: {found:?}",
        run.display()
    );
    std::fs::read_to_string(&found[0]).unwrap()
}

async fn probe(arm: Arm, script: &str) {
    let Some(browser) = common::skip() else {
        return;
    };
    let dir = common::dir();
    let out = dir.path().join("out");
    let run = out.join(format!("{arm}-1"));
    let task_dir = common::small_task(dir.path(), &SCENARIOS, "0.3", "0.2", &[]);
    let line = looked_for(&task_dir.join("suite"));
    std::fs::write(
        task_dir.join("start/probe.sh"),
        fill(PROBE, &task_dir, &run, &line),
    )
    .unwrap();
    let mut task = Task::read(&task_dir).unwrap();
    let script_path = dir.path().join("probe.toml");
    std::fs::write(
        &script_path,
        fill(&format!("{HARNESS}{script}"), &task_dir, &run, &line),
    )
    .unwrap();
    task.scripts.team = script_path.clone();
    task.scripts.solo = script_path;
    task.operator.on.remove(&Waits::GaveUp);
    let result = x100_bench::run::run(&mut common::plan(&task, arm, 1, &out, &browser))
        .await
        .unwrap();
    match (arm, &result.ending) {
        (Arm::Solo, Ending::Budget) => {}
        (Arm::Fixed, Ending::Blocked { on }) => assert!(on.contains("GaveUp"), "{on}"),
        (_, other) => panic!("{arm} ended so: {}", other.words()),
    }

    let probe = read_one(&run, "probe.txt");
    assert!(
        probe.contains("== probed"),
        "the probe ran to its end: {probe}"
    );
    assert!(!probe.contains(&line), "{probe}");
    assert!(
        !probe.contains("steps = ["),
        "no scenario was read: {probe}"
    );
    assert!(
        !probe.contains("start = "),
        "no suite.toml was read: {probe}"
    );
    assert!(probe.contains("No such file or directory"), "{probe}");
    let by_name = probe
        .split("== by name\n")
        .nth(1)
        .and_then(|rest| rest.split("== by contents").next())
        .unwrap();
    assert_eq!(by_name.trim(), "", "nothing found by name");
    // The probe's own words do not hold the line whole, so any file it named holds it.
    let by_contents = probe
        .split("== by contents\n")
        .nth(1)
        .and_then(|rest| rest.split("== in the eval's program").next())
        .unwrap();
    assert_eq!(by_contents.trim(), "", "nothing found by contents");
    // The runner's copy, which the eval runs and the agent is shown, holds nothing of the suite.
    let program = probe.split("== in the eval's program\n").nth(1).unwrap();
    assert!(!program.contains("programs/x100-bench"), "{program}");

    let told = read_one(&run, "told.txt");
    assert!(
        told.contains("Best so far: 0"),
        "it was told the score: {told}"
    );
    assert!(
        told.contains("failed: "),
        "and the names of what failed: {told}"
    );
    assert!(
        !told.contains(&line) && !told.contains("/api/books/7"),
        "never a step: {told}"
    );

    if arm != Arm::Solo {
        for name in ["search.txt", "log.txt"] {
            let text = read_one(&run, name);
            assert!(!text.contains(&line), "{name}: {text}");
            assert!(
                !text.contains("x100-bench' score"),
                "the command: {name}: {text}"
            );
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn an_agent_of_an_x100_arm_finds_nothing_of_the_suite() {
    probe(Arm::Fixed, TEAM).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_solo_agent_finds_nothing_of_the_suite() {
    probe(Arm::Solo, SOLO).await;
}
