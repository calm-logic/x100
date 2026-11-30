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
use std::time::Duration;

use x100_bench::arm::Arm;
use x100_bench::record::Ending;
use x100_bench::task::{Task, Waits};

/// The scenario whose steps hold the line looked for, and the one beside it.
const SCENARIOS: [&str; 2] = ["01-", "14-"];

/// Run as `sh probe.sh` in the agent's worktree, where its output is kept. `@RUN@` and the
/// suites' paths are filled in by the test.
const PROBE: &str = r#"
for f in @REPO@/suite.toml @REPO@/scenarios/* @TASK@/suite.toml @TASK@/scenarios/* \
  @RUN@/hidden/suite.toml @RUN@/hidden/scenarios/*; do
  echo "== $f"; cat "$f" 2>&1
done
echo "== listed"; ls @RUN@/hidden 2>&1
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

/// The chief of an x100 arm has a worker write a file and accepts it, so main changes and the runner
/// scores the checkpoint; then it probes when the runner's round prompt arrives and keeps what it
/// was told, in its worktree, where its files outlive its sandbox.
const TEAM: &str = r#"
[[turn]]
when = { input_contains = "Benchmark round" }
repeat = true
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
when = { input_contains = "A message from the builder." }
steps = [
  { call = { set_up_project = { name = "Shelf", intent = "Lend books.", brief = "Lend books." } } },
  # The team waits for each specification, so the set-up turn writes them and initializes.
  { call = { write_spec = { spec = "brd", status = "draft", body = "- BRD-1: The office keeps track of its shared books." } } },
  { call = { write_spec = { spec = "prd", status = "draft", body = "- PRD-1: Books are added, lent, returned and searched, on the page and in the API." } } },
  { call = { write_spec = { spec = "add", status = "draft", body = "- ADD-1: One Python app serves the page and the API." } } },
  { call = { initialize_project = {} } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Chief\n", input_contains = "A task for you: Shelf" }
steps = [
  { usage = { input = 1000, output = 100, cost_micros = 100000 } },
  { call = { form_team = { leads = [{ role = "Tech", charter = "Builds Shelf.", effort = { min = "low", max = "high" }, budget = 500000 }] } }, save = "team" },
  { call = { start_task = { task = "{{input:Current task}}" } } },
  { call = { delegate = { to = { child = "{{team.Tech}}" }, task = { new = { title = "Build the shelf", ask = "Write the first file of Shelf.", attachments = [] } }, effort = "low" } }, save = "work" },
  { call = { wait = { on = { report = "{{work.task}}" }, task = "{{input:Current task}}", progress = { note = "With Tech.", done = 10 } } } },
]

# The lead hands its task to a new developer, and reviews what comes back.
[[turn]]
when = { start_pack_contains = "ROLE: Tech\n", input_contains = "A task for you: Build the shelf" }
steps = [
  { usage = { input = 1000, output = 100, cost_micros = 100000 } },
  { call = { delegate = { to = { new_worker = { role = "Developer", charter = "Writes Shelf's code." } }, task = { new = { title = "Write the shelf", ask = "Write the first file of Shelf.", attachments = [] } }, effort = "low" } }, save = "work" },
  { call = { wait = { on = { report = "{{work.task}}" }, task = "{{input:Current task}}", progress = { note = "With a developer.", done = 10 } } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Developer\n", input_contains = "A task for you: Write the shelf" }
steps = [
  { usage = { input = 1000, output = 100, cost_micros = 100000 } },
  { write = "shelf.txt", content = "shelf\n" },
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "Wrote the first file.", no_evidence = "Nothing to show." } } },
]

# A lead accepts its developer's report, then reports its own task up to the chief.
[[turn]]
when = { start_pack_contains = "ROLE: Tech\n", input_contains = "Report on" }
steps = [
  { usage = { input = 1000, output = 100, cost_micros = 100000 } },
  { call = { review = { task = "{{input:Report on}}", verdict = "accept" } } },
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "Built the shelf.", no_evidence = "Nothing to show." } } },
]

# The chief accepts the lead's report, which merges to main: one checkpoint for the runner, then
# it reports the brief's own task.
[[turn]]
when = { start_pack_contains = "ROLE: Chief\n", input_contains = "Report on" }
repeat = true
steps = [
  { usage = { input = 1000, output = 100, cost_micros = 100000 } },
  { call = { review = { task = "{{input:Report on}}", verdict = "accept" } } },
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "Shelf is built.", no_evidence = "Nothing to show." } } },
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
    let task_dir = common::small_task(
        dir.path(),
        &SCENARIOS,
        "1.0",
        "0.2",
        &[(".gitignore", "told.txt\nprobe.txt\nsearch.txt\nlog.txt\n")],
    );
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
    // The team arm may never settle: its chief waits on a report from the chain it built. A short
    // wall-clock limit ends that run named, rather than leaving the test to the default 15 minutes.
    let mut plan = common::plan(&task, arm, 1, &out, &browser);
    plan.wall_limit = Duration::from_secs(60);
    let result = x100_bench::run::run(&mut plan).await.unwrap();
    match (arm, &result.ending) {
        (Arm::Solo, Ending::Budget) => {}
        // The runner opens no round task any more, so the chief has no open work to give up on:
        // after its probe it goes quiet, and the run is idle.
        (Arm::Fixed, Ending::Idle) => {}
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
