//! End-to-end swarm concurrency and first-class entity test on the fake harness, real git, and
//! real store:
//! - Chief creates a first-class SpecDocument and categorized/subcategorized ordered
//!   Specifications, plus Local and Homebox Environments, then delegates to Tech.
//! - Tech verifies non-chief spec writes are refused, creates one durable Optimizer worker with
//!   `max_concurrency: 3`, and delegates three competing optimization strategy tasks concurrently.
//! - Optimizer runs all three strategies on separate per-task branches (`x100/<agent>-<task>`) and
//!   concurrent drivers pinned to distinct tasks, recording first-class Metric evidence on each.
//! - Tech accepts the winning strategy (merging only its branch) and discards the two losing
//!   strategies (closing them without merging and marking their branches Discarded).

mod common;

use std::collections::BTreeSet;

use common::*;
use x100_core::codebase::BranchStatus;
use x100_core::environment::{EnvironmentKind, EnvironmentPurpose};
use x100_core::evidence::EvidenceKind;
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

# Chief creates first-class specs, registers local + Homebox environments, forms Tech, and
# delegates the optimization task linked to the latency specification.
[[turn]]
when = { start_pack_contains = "ROLE: Chief\n", input_contains = "Optimize the query engine" }
steps = [
  { call = { write_spec_doc = { title = "Query Engine Performance", description = "Latency and memory targets.", status = "approved" } }, save = "doc" },
  { call = { upsert_spec = { doc = "{{doc.doc}}", code = "PERF-1", title = "P99 query latency", body = "Keep p99 latency under 20ms.", category = "Performance", subcategory = "Latency", order = 0, status = "approved" } }, save = "lat" },
  { call = { upsert_spec = { doc = "{{doc.doc}}", code = "PERF-2", title = "Heap overhead", body = "Keep heap overhead under 64MB.", category = "Performance", subcategory = "Memory", order = 1, status = "approved" } }, save = "mem" },
  { call = { upsert_environment = { name = "local-bench", kind = { local = {} }, purpose = "compute", status = "active" } }, save = "env_local" },
  { call = { upsert_environment = { name = "staging-homebox", kind = { homebox = { instance = "https://hb.example", project_id = "hb_1", project_name = "query-engine", environment = "staging" } }, purpose = "staging", url = "https://staging.hb.example", status = "active" } }, save = "env_hb" },
  { call = { form_team = { leads = [{ role = "Tech", charter = "Runs performance engineering.", effort = { min = "low", max = "high" }, budget = 10000000 }] } }, save = "team" },
  { call = { delegate = { to = { child = "{{team.Tech}}" }, task = { new = { title = "Optimize query engine", ask = "Benchmark three strategies in parallel and land the fastest.", attachments = [], spec_ids = ["{{lat.spec}}"] } }, effort = "medium" } }, save = "opt" },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "Specs and environments recorded; Tech is running strategy swarm.", done = 20 } } } },
]

# Tech attempts a non-chief spec write (refused), creates one durable Optimizer worker with
# max_concurrency = 3, and delegates 3 competing strategies concurrently to that single worker.
[[turn]]
when = { start_pack_contains = "ROLE: Tech\n", input_contains = "A task for you: Optimize query engine" }
steps = [
  { call = { write_spec_doc = { title = "Unauthorized", description = "Should fail.", status = "draft" } } },
  { call = { list_spec_docs = {} } },
  { call = { create_worker = { role = "Optimizer", charter = "Implements and benchmarks one query optimization strategy per task.", manager = false, max_concurrency = 3 } }, save = "opt" },
  { call = { delegate = { to = { child = "{{opt.agent}}" }, task = { new = { title = "Strategy A: index scan", ask = "Implement strategy_a.rs and report latency.", attachments = [] } }, effort = "low" } }, save = "a" },
  { call = { delegate = { to = { child = "{{opt.agent}}" }, task = { new = { title = "Strategy B: vectorized hash", ask = "Implement strategy_b.rs and report latency.", attachments = [] } }, effort = "low" } }, save = "b" },
  { call = { delegate = { to = { child = "{{opt.agent}}" }, task = { new = { title = "Strategy C: bloom filter", ask = "Implement strategy_c.rs and report latency.", attachments = [] } }, effort = "low" } }, save = "c" },
  { call = { schedule = { when = { once = { at = 1794389400000 } }, does = { wake = { agent = "{{pack:Your id}}", note = "Time to report the swarm." } } } } },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "Three strategies running concurrently on Optimizer.", done = 30 } } } },
]

# Three concurrent copies of Optimizer, each in its own branch and sandbox.
[[turn]]
when = { start_pack_contains = "ROLE: Optimizer\n", input_contains = "Strategy A: index scan" }
steps = [
  { sleep_ms = 120 },
  { write = "strategy_a.rs", content = "pub fn run() -> u32 { 42 }\n" },
  { call = { list_secrets = {} } },
  { call = { add_evidence = { task = "{{input:Task}}", kind = { metric = { name = "p99_latency", value = "42", unit = "ms" } }, summary = "Index scan measured 42ms p99." } } },
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Strategy A benchmarked at 42ms p99." } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Optimizer\n", input_contains = "Strategy B: vectorized hash" }
steps = [
  { sleep_ms = 120 },
  { write = "strategy_b.rs", content = "pub fn run() -> u32 { 11 }\n" },
  { call = { add_evidence = { task = "{{input:Task}}", kind = { metric = { name = "p99_latency", value = "11", unit = "ms" } }, summary = "Vectorized hash measured 11ms p99." } } },
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Strategy B benchmarked at 11ms p99." } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Optimizer\n", input_contains = "Strategy C: bloom filter" }
steps = [
  { sleep_ms = 120 },
  { write = "strategy_c.rs", content = "pub fn run() -> u32 { 68 }\n" },
  { call = { add_evidence = { task = "{{input:Task}}", kind = { metric = { name = "p99_latency", value = "68", unit = "ms" } }, summary = "Bloom filter measured 68ms p99." } } },
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Strategy C benchmarked at 68ms p99." } } },
]

# Tech reviews each strategy as reports arrive: accept B (winner), discard A and C.
[[turn]]
when = { start_pack_contains = "ROLE: Tech\n", input_contains = "Strategy A benchmarked" }
steps = [
  { call = { review = { task = "{{a.task}}", verdict = { discard = { reason = "Slower than vectorized hash (42ms vs 11ms)." } } } } },
  { call = { update_task = { task = "{{input:Current task}}", progress = { note = "Discarded Strategy A.", done = 60 } } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Tech\n", input_contains = "Strategy C benchmarked" }
steps = [
  { call = { review = { task = "{{c.task}}", verdict = { discard = { reason = "Slower than vectorized hash (68ms vs 11ms)." } } } } },
  { call = { update_task = { task = "{{input:Current task}}", progress = { note = "Discarded Strategy C.", done = 75 } } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Tech\n", input_contains = "Strategy B benchmarked" }
steps = [
  { call = { review = { task = "{{b.task}}", verdict = "accept" } } },
  { call = { update_task = { task = "{{input:Current task}}", progress = { note = "Accepted Strategy B.", done = 85 } } } },
]

# Reports that arrive together reach one of the turns above, so Tech wakes itself half an hour on to
# finish what is left in any arrival order under concurrency, and reports the winner to Chief.
[[turn]]
when = { start_pack_contains = "ROLE: Tech\n", input_contains = "Time to report the swarm." }
steps = [
  { call = { review = { task = "{{a.task}}", verdict = { discard = { reason = "Slower than vectorized hash (42ms vs 11ms)." } } } } },
  { call = { review = { task = "{{c.task}}", verdict = { discard = { reason = "Slower than vectorized hash (68ms vs 11ms)." } } } } },
  { call = { review = { task = "{{b.task}}", verdict = "accept" } } },
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "Strategy B won at 11ms p99 and is merged; A and C discarded." } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Chief\n", input_contains = "Strategy B won" }
steps = [
  { call = { review = { task = "{{input:Report on}}", verdict = "accept" } } },
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "Vectorized hash optimization landed (11ms p99)." } } },
]
"#;

#[tokio::test(flavor = "multi_thread")]
async fn swarm_worker_runs_parallel_strategies_accepts_winner_and_discards_losers() {
    let mut setup = Setup::new(SCRIPT);
    setup.serial = false;
    let w = World::new(setup).await;
    let epic = w.send("Optimize the query engine").await;
    w.settle().await;
    w.clock_to(START + std::time::Duration::from_secs(1800))
        .await;
    w.settle().await;

    let s = w.state();
    let tech = agent(&s, "Tech");
    let optimizer = agent(&s, "Optimizer");

    // 1. One durable Optimizer worker with max_concurrency == 3.
    let opt_rec = s.agent(optimizer).expect("Optimizer worker");
    assert_eq!(opt_rec.max_concurrency, 3);
    assert_eq!(
        s.agents().filter(|a| a.role == "Optimizer").count(),
        1,
        "swarm uses one durable worker, not duplicate worker records"
    );

    // 2. Three concurrent strategy tasks ran on distinct drivers pinned to each task.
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
    let driver_tasks: BTreeSet<_> = opt_rec
        .drivers
        .iter()
        .filter_map(|d| s.driver(*d).and_then(|r| r.driver.task))
        .collect();
    assert_eq!(
        driver_tasks,
        BTreeSet::from([strat_a, strat_b, strat_c]),
        "each parallel strategy ran on a driver pinned to its own task"
    );

    // 3. Per-task branches and first-class CommitRecords: B merged, A and C discarded.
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

    // 4. Only Strategy B's code reached main; discarded strategies never merged.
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

    // 5. First-class Metric evidence recorded for all three strategies.
    for (t, expected_val) in [(strat_a, "42"), (strat_b, "11"), (strat_c, "68")] {
        let ev: Vec<_> = s.task_evidences(t).collect();
        assert_eq!(ev.len(), 1, "expected 1 metric evidence item for {t}");
        assert!(matches!(
            &ev[0].item.kind,
            EvidenceKind::Metric { name, value, unit }
                if name == "p99_latency" && value == expected_val && unit.as_deref() == Some("ms")
        ));
    }

    // 6. Chief-only first-class SpecDocument and ordered categorized/subcategorized Specifications.
    let docs: Vec<_> = s.spec_docs().collect();
    assert_eq!(docs.len(), 1);
    assert_eq!(docs[0].doc.title, "Query Engine Performance");
    let specs = s.specs_in_doc(docs[0].doc.id);
    assert_eq!(specs.len(), 2);
    assert_eq!(specs[0].spec.code.as_deref(), Some("PERF-1"));
    assert_eq!(specs[0].spec.category, "Performance");
    assert_eq!(specs[0].spec.subcategory.as_deref(), Some("Latency"));
    assert_eq!(specs[1].spec.code.as_deref(), Some("PERF-2"));
    assert_eq!(specs[1].spec.subcategory.as_deref(), Some("Memory"));

    // Tech's unauthorized write_spec_doc was refused.
    assert!(
        s.actions().any(|a| a.action.agent == tech
            && a.error
                .as_deref()
                .is_some_and(|e| e.contains("only the chief"))),
        "non-chief spec doc write must be refused"
    );

    // 7. Local and Homebox environments were registered.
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
