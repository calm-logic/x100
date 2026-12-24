mod common;

use std::collections::BTreeSet;

use common::*;
use x100_core::codebase::BranchStatus;
use x100_core::comment::Target;
use x100_core::environment::{EnvironmentKind, EnvironmentPurpose};
use x100_core::evidence::EvidenceKind;
use x100_core::run::LeaseState;
use x100_core::task::TaskState;

const SCRIPT: &str = r#"
[harness]
name = "fake-swarm"

[[model]]
model = "fake-one"
context_window = 200000
cache_lifetime_secs = 604800
efforts = ["low", "medium", "high", "max"]
price = { input = 1.0, output = 5.0 }

# Project lead registers local + Homebox environments, forms Tech, and delegates the optimization
# task linked to the latency heading of the builder's spec file.
[[turn]]
when = { start_pack_contains = "NAME: Lead\n", input_contains = "Optimize the query engine" }
steps = [
  { call = { upsert_environment = { name = "local-bench", kind = { local = {} }, purpose = "compute", status = "active" } }, save = "env_local" },
  { call = { upsert_environment = { name = "staging-homebox", kind = { homebox = { instance = "https://hb.example", project_id = "hb_1", project_name = "query-engine", environment = "staging" } }, purpose = "staging", url = "https://staging.hb.example", status = "active" } }, save = "env_hb" },
  { call = { delegate = { name = "Tech", task = { new = { title = "Optimize query engine", ask = "Benchmark three strategies in parallel and land the fastest.", attachments = [], specs = ["specs/perf.md#perf-1"] } }, effort = "medium" } }, save = "opt" },
  { text = "Tech is on it." },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "Environments recorded; Tech is running strategy swarm.", done = 20 } } } },
]

# Tech delegates 3 competing strategies, each to a fresh agent named Optimizer.
[[turn]]
when = { start_pack_contains = "NAME: Tech\n", input_contains = "A task for you: Optimize query engine" }
steps = [
  { call = { delegate = { name = "Optimizer", task = { new = { title = "Strategy A: index scan", ask = "Implement strategy_a.rs and report latency.", attachments = [] } }, effort = "low" } }, save = "a" },
  { call = { delegate = { name = "Optimizer", task = { new = { title = "Strategy B: vectorized hash", ask = "Implement strategy_b.rs and report latency.", attachments = [] } }, effort = "low" } }, save = "b" },
  { call = { delegate = { name = "Optimizer", task = { new = { title = "Strategy C: bloom filter", ask = "Implement strategy_c.rs and report latency.", attachments = [] } }, effort = "low" } }, save = "c" },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "Three strategies running concurrently on three agents.", done = 30 } } } },
]

# Three Optimizer agents, each in its own branch and sandbox.
[[turn]]
when = { start_pack_contains = "NAME: Optimizer\n", input_contains = "Strategy A: index scan" }
steps = [
  { sleep_ms = 120 },
  { write = "strategy_a.rs", content = "pub fn run() -> u32 { 42 }\n" },
  { call = { list_secrets = {} } },
  { call = { add_evidence = { task = "{{input:Task}}", kind = { metric = { name = "p99_latency", value = "42", unit = "ms" } }, summary = "Index scan measured 42ms p99." } } },
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Strategy A benchmarked at 42ms p99." } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Optimizer\n", input_contains = "Strategy B: vectorized hash" }
steps = [
  { sleep_ms = 120 },
  { write = "strategy_b.rs", content = "pub fn run() -> u32 { 11 }\n" },
  { call = { add_evidence = { task = "{{input:Task}}", kind = { metric = { name = "p99_latency", value = "11", unit = "ms" } }, summary = "Vectorized hash measured 11ms p99." } } },
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Strategy B benchmarked at 11ms p99." } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Optimizer\n", input_contains = "Strategy C: bloom filter" }
steps = [
  { sleep_ms = 120 },
  { write = "strategy_c.rs", content = "pub fn run() -> u32 { 68 }\n" },
  { call = { add_evidence = { task = "{{input:Task}}", kind = { metric = { name = "p99_latency", value = "68", unit = "ms" } }, summary = "Bloom filter measured 68ms p99." } } },
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Strategy C benchmarked at 68ms p99." } } },
]

# Each strategy's Review run decides as its report arrives: accept B (winner), discard A and C.
[[turn]]
when = { start_pack_contains = "PURPOSE: review\n", input_contains = "Strategy A benchmarked" }
steps = [{ call = { review = { task = "{{input:Report on}}", verdict = { discard = { reason = "Slower than vectorized hash (42ms vs 11ms)." } } } } }]

[[turn]]
when = { start_pack_contains = "PURPOSE: review\n", input_contains = "Strategy C benchmarked" }
steps = [{ call = { review = { task = "{{input:Report on}}", verdict = { discard = { reason = "Slower than vectorized hash (68ms vs 11ms)." } } } } }]

[[turn]]
when = { start_pack_contains = "PURPOSE: review\n", input_contains = "Report on: " }
repeat = true
steps = [{ call = { review = { task = "{{input:Report on}}", verdict = "accept" } } }]

[[turn]]
when = { start_pack_contains = "NAME: Tech\n", input_contains = "Summarize the three verdicts." }
steps = [
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "Strategy B won at 11ms p99 and is merged; A and C discarded.", coverage = [{ requirement = "P99 query latency under 20ms", spec = "specs/perf.md#perf-1", met = true, how = "benchmarked the three strategies", ran = { command = "cargo bench", result = "B at 11ms p99" } }] } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Tech\n", input_contains = "Current task: " }
repeat = true
steps = [
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "Received a strategy verdict.", done = 60 } } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Tech\n", input_contains = "A review of Strategy" }
repeat = true
steps = [{ thinking = "The strategy verdict is in." }]

[[turn]]
when = { start_pack_contains = "NAME: Lead\n", input_contains = "A review of Optimize query engine: accepted." }
steps = [
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "Vectorized hash optimization landed (11ms p99)." } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Lead\n" }
repeat = true
steps = [
  { text = "Tech is landing it." },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "Tech is landing the winner.", done = 60 } } } },
]
"#;

const PERF: &str = "# Query engine performance\n\n## PERF-1: P99 query latency\nKeep p99 latency \
                    under 20ms.\n\n## PERF-2: Heap overhead\nKeep heap overhead under 64MB.\n";

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn three_fresh_agents_run_parallel_strategies_and_the_winner_is_accepted_and_the_losers_discarded()
 {
    let mut setup = Setup::new(SCRIPT);
    setup.serial = false;
    setup.files = &[("specs/perf.md", PERF)];
    let w = World::new(setup).await;
    let epic = w.send("Optimize the query engine").await;
    w.until("Tech reads all three strategy verdicts", |s| {
        let Some(optimization) = s
            .task(epic)
            .and_then(|t| t.children.first())
            .and_then(|id| s.task(*id))
        else {
            return false;
        };
        optimization.children.len() == 3
            && optimization
                .children
                .iter()
                .all(|id| s.task(*id).is_some_and(|t| t.state.is_finished()))
            && quiet(s)
    })
    .await;
    let optimization = w.state().task(epic).unwrap().children[0];
    w.orch
        .comment(
            w.project,
            Target::Task(optimization),
            "Summarize the three verdicts.".into(),
            None,
            None,
        )
        .await
        .expect("Tech is asked to report after the strategy verdicts");
    w.settle().await;

    let s = w.state();
    let tech = agent(&s, "Tech");
    assert!(
        s.leases()
            .all(|lease| !matches!(lease.state, LeaseState::Failed(_))),
        "a swarm connection failed\n{}",
        w.summary()
    );
    let optimizers: Vec<_> = s.agents().filter(|a| a.name == "Optimizer").collect();
    assert_eq!(optimizers.len(), 3, "each strategy goes to a fresh agent");
    assert!(
        optimizers.iter().all(|a| s.parent_of(a.id) == Some(tech)),
        "each is under Tech's run"
    );

    let strat_a = s
        .tasks()
        .find(|t| t.task.title == "Strategy A: index scan")
        .expect("Strategy A")
        .task
        .id;
    let strat_b = s
        .tasks()
        .find(|t| t.task.title == "Strategy B: vectorized hash")
        .expect("Strategy B")
        .task
        .id;
    let strat_c = s
        .tasks()
        .find(|t| t.task.title == "Strategy C: bloom filter")
        .expect("Strategy C")
        .task
        .id;
    let lease_tasks: BTreeSet<_> = optimizers
        .iter()
        .flat_map(|a| a.leases.iter())
        .filter_map(|d| s.lease(*d).and_then(|r| r.run.task))
        .collect();
    assert_eq!(
        lease_tasks,
        BTreeSet::from([strat_a, strat_b, strat_c]),
        "each parallel strategy ran on a connection pinned to its own task"
    );

    let branch_status = |task| {
        s.task_branches(task)
            .next()
            .unwrap_or_else(|| panic!("no branch recorded for {task}"))
            .status
    };
    assert_eq!(branch_status(strat_b), BranchStatus::Merged);
    assert_eq!(branch_status(strat_a), BranchStatus::Discarded);
    assert_eq!(branch_status(strat_c), BranchStatus::Discarded);
    for t in [strat_a, strat_b, strat_c] {
        assert!(
            s.commits().iter().any(|c| c.task == Some(t)),
            "no CommitRecord for {t}"
        );
    }

    assert!(matches!(s.task(epic).unwrap().state, TaskState::Done(..)));
    assert_eq!(
        read(&w.project_dir().join("strategy_b.rs")).as_deref(),
        Some("pub fn run() -> u32 { 11 }\n")
    );
    assert!(
        read(&w.project_dir().join("strategy_a.rs")).is_none(),
        "discarded Strategy A must not land on main"
    );
    assert!(
        read(&w.project_dir().join("strategy_c.rs")).is_none(),
        "discarded Strategy C must not land on main"
    );

    for (t, expected_val) in [(strat_a, "42"), (strat_b, "11"), (strat_c, "68")] {
        let ev: Vec<_> = s.task_evidences(t).collect();
        assert_eq!(ev.len(), 1, "expected 1 metric evidence item for {t}");
        assert!(matches!(
            &ev[0].item.kind,
            EvidenceKind::Metric { name, value, unit }
                if name == "p99_latency" && value == expected_val && unit.as_deref() == Some("ms")
        ));
    }

    let optimize = s.task(optimization).expect("the delegated task");
    assert_eq!(
        optimize.task.specs,
        [x100_core::spec::SpecLink::parse("specs/perf.md#perf-1").unwrap()]
    );
    assert_eq!(optimize.state.assignment().map(|a| a.assignee), Some(tech));
    let report = optimize.state.report().expect("Tech's report");
    assert_eq!(
        report.coverage[0].spec.as_deref(),
        Some("specs/perf.md#perf-1")
    );

    assert!(s.environments().any(|e| {
        e.name == "local-bench"
            && matches!(e.kind, EnvironmentKind::Local { .. })
            && e.purpose == EnvironmentPurpose::Compute
    }));
    assert!(s.environments().any(|e| {
        e.name == "staging-homebox"
            && matches!(e.kind, EnvironmentKind::Homebox { .. })
            && e.purpose == EnvironmentPurpose::Staging
    }));

    w.assert_log_folds();
    w.finish().await;
}
