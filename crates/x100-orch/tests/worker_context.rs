mod common;

use common::*;
use x100_core::fold::{LeaseRecord, ProjectState};
use x100_core::id::{AgentId, TaskId};
use x100_core::run::{EndReason, LeaseStart, LeaseState, RetireReason};
use x100_core::task::TaskState;

const SCRIPT: &str = r#"
[harness]
name = "fake-context"

[[model]]
model = "small"
context_window = 200000
cache_lifetime_secs = 3600
efforts = ["low", "medium", "high"]
price = { input = 1.0, output = 5.0, cache_read = 0.1 }

[[model]]
model = "big"
context_window = 200000
cache_lifetime_secs = 3600
efforts = ["low", "medium", "high"]
price = { input = 10.0, output = 50.0, cache_read = 1.0 }
[[turn]]
when = { start_pack_contains = "NAME: Lead\n", input_contains = "Fix the defects" }
steps = [
  { call = { delegate = { name = "Tech", task = { new = { title = "Fix the defects", ask = "Fix them all.", attachments = [] } }, effort = "medium" } } },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "Tech fixes them.", done = 10 } } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Tech\n", input_contains = "A task for you: Fix the defects" }
steps = [
  { call = { delegate = { name = "Implementer", task = { new = { title = "Fix D1-D4", ask = "Fix defects D1 to D4.", attachments = [] } }, effort = "low" } } },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "Implementer has D1-D4.", done = 20 } } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Tech\n", input_contains = "Fixed D1-D4." }
steps = [
  { call = { delegate = { name = "Implementer", task = { new = { title = "Fix D5-D9", ask = "Fix defects D5 to D9.", attachments = [] } }, effort = "low" } } },
  { call = { review = { task = "{{input:Report on}}", verdict = "accept" } } },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "Implementer has D5-D9.", done = 60 } } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Tech\n", input_contains = "A report on Fix D5-D9" }
steps = [
  { call = { review = { task = "{{input:Report on}}", verdict = "accept" } } },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "Both rounds are in.", done = 90 } } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Implementer\n", input_contains = "A task for you: Fix D1-D4" }
steps = [
  { usage = { input = 1000, output = 100, cache_write_short = 900 } },
  { text = "session {{session}}" },
  { write = "d1.txt", content = "D1 to D4\n" },
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Fixed D1-D4." } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Implementer\n", input_contains = "A task for you: Fix D5-D9" }
steps = [
  { usage = { input = 1100, output = 100, cache_write_short = 1000 } },
  { text = "session {{session}}" },
  { write = "d5.txt", content = "D5 to D9, from scratch\n" },
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Started D5-D9 cold." } } },
]
"#;

fn task_titled(s: &ProjectState, title: &str) -> TaskId {
    s.tasks()
        .find(|t| t.task.title == title)
        .map(|t| t.task.id)
        .unwrap_or_else(|| panic!("no task {title}"))
}

fn reported(s: &ProjectState, title: &str) -> bool {
    s.tasks().any(|t| {
        t.task.title == title && matches!(t.state, TaskState::InReview(..) | TaskState::Done(..))
    })
}

fn leases_of(s: &ProjectState, agent: AgentId) -> Vec<LeaseRecord> {
    s.agent(agent)
        .unwrap()
        .leases
        .iter()
        .filter_map(|d| s.lease(*d).cloned())
        .collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_follow_up_goes_to_a_fresh_agent_and_the_first_agents_lease_ends_with_its_assignment() {
    let w = World::new(Setup::new(SCRIPT)).await;
    w.send("Fix the defects").await;
    w.until("the second round is reported", |s| reported(s, "Fix D5-D9"))
        .await;
    w.settle().await;
    let s = w.state();
    let implementers: Vec<AgentId> = s
        .agents()
        .filter(|a| a.name == "Implementer")
        .map(|a| a.id)
        .collect();
    assert_eq!(implementers.len(), 2, "each delegate mints its own agent");
    let assignee = |title: &str| {
        s.task(task_titled(&s, title))
            .and_then(|t| t.state.assignment())
            .map(|a| a.assignee)
            .unwrap()
    };
    let (first, second) = (assignee("Fix D1-D4"), assignee("Fix D5-D9"));
    assert_ne!(first, second);
    let (a, b) = (leases_of(&s, first), leases_of(&s, second));
    assert_eq!((a.len(), b.len()), (1, 1), "{a:#?} {b:#?}");
    assert_eq!(
        a[0].state,
        LeaseState::Ended(EndReason::Retired(RetireReason::AssignmentEnded))
    );
    assert_eq!(
        b[0].grant.why,
        LeaseStart::NewTask {
            task: task_titled(&s, "Fix D5-D9")
        }
    );
    assert_ne!(a[0].lease.run, b[0].lease.run);
    let tech = agent(&s, "Tech");
    assert_eq!(s.parent_of(first), Some(tech));
    assert_eq!(s.parent_of(second), Some(tech));
    w.finish().await;
}
