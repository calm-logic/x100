mod common;

use common::*;
use x100_core::action::Request;
use x100_core::agent::AgentState;
use x100_core::event::ProjectEvent;
use x100_core::id::AgentId;
use x100_core::task::TaskState;
use x100_core::tool::ToolCall;

const SCRIPT: &str = r#"
[harness]
name = "fake-hands-out"

[[model]]
model = "fake-one"
context_window = 200000
cache_lifetime_secs = 604800
efforts = ["low", "medium", "high", "max"]
price = { input = 1.0, output = 5.0 }

# The project lead writes a file and commits it, as a model might. It hands the page to a Tech lead and
# waits, its own commit still on its branch while Tech and its worker start.
[[turn]]
when = { input_contains = "Make the page" }
steps = [
  { write = "own.txt", content = "the project lead's own" },
  { run = "git add -A && git -c user.name=project-lead -c user.email=project-lead@x100 commit -qm 'my own'" },
  { call = { delegate = { name = "Tech", task = { new = { title = "Build the page", ask = "One page.", attachments = [] } }, effort = "low" } }, save = "page" },
  { text = "On it." },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "The page is with Tech.", done = 20 } } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Tech\n", input_contains = "A task for you: Build the page" }
steps = [
  { call = { delegate = { name = "Page", task = { new = { title = "Write the page", ask = "One page.", attachments = [] } }, effort = "low" } }, save = "page" },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "The page is delegated.", done = 20 } } } },
]

[[turn]]
when = { input_contains = "A task for you: Write the page" }
steps = [
  { run = "ls > seen.txt" },
  { write = "page.html", content = "<h1>Page</h1>" },
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Page written.", no_evidence = "This test has no browser." } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Tech\n", input_contains = "Page written." }
steps = [
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "The page is built." } } },
]

[[turn]]
when = { input_contains = "The page is built." }
steps = [
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "The page is made." } } },
]

# The project lead delegates to a fresh agent, List, and List delegates the writing to a fresh
# Helper of its own.
[[turn]]
when = { start_pack_contains = "NAME: Lead\n", input_contains = "Make the list" }
steps = [
  { call = { delegate = { name = "List", task = { new = { title = "Write the list", ask = "One list.", attachments = [] } }, effort = "low" } }, save = "list" },
  { text = "On it." },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "The list is with List.", done = 20 } } } },
]

[[turn]]
when = { start_pack_contains = "NAME: List\n", input_contains = "A task for you: Write the list" }
steps = [
  { call = { delegate = { name = "Helper", task = { new = { title = "Help write the list", ask = "Help.", attachments = [] } }, effort = "low" } } },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "Helper writes it.", done = 20 } } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Helper\n", input_contains = "A task for you: Help write the list" }
steps = [
  { write = "list.js", content = "export const items = [];" },
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Helper wrote the list." } } },
]

[[turn]]
when = { start_pack_contains = "NAME: List\n", input_contains = "Helper wrote the list." }
steps = [
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "The list is written." } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Lead\n", input_contains = "The list is written." }
steps = [
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "The list is in." } } },
]

# The lead writes a file of its own, then starts a worker.
[[turn]]
when = { input_contains = "A task for you: Build the API part" }
steps = [
  { write = "lead.txt", content = "the lead's own" },
  { call = { delegate = { name = "Backend", task = { new = { title = "Write the routes", ask = "Two routes.", attachments = [] } }, effort = "low" } }, save = "routes" },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "Routes delegated.", done = 20 } } } },
]

# A lead: the project lead forms a team of one and hands it the API.
[[turn]]
when = { input_contains = "Build the API" }
steps = [
  { call = { delegate = { name = "Tech", task = { new = { title = "Build the API part", ask = "The routes.", attachments = [] } }, effort = "low" } }, save = "api" },
  { text = "On it." },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "The API is with Tech.", done = 20 } } } },
]

[[turn]]
when = { input_contains = "A task for you: Write the routes" }
steps = [
  { write = "routes.ts", content = "export const routes = [];" },
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Routes written." } } },
]

# Non-lead managers are encouraged to delegate but not hard-blocked from editing code themselves.
[[turn]]
when = { input_contains = "Routes written." }
steps = [
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "The API is built." } } },
]

[[turn]]
when = { input_contains = "The API is built." }
steps = [
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "The API is in." } } },
]
"#;

fn is_call(request: &Request, tool: &str) -> bool {
    match request {
        Request::Tool { call, .. } => matches!(
            (tool, call),
            ("report", ToolCall::Report { .. })
                | ("review", ToolCall::Review { .. })
                | ("delegate", ToolCall::Delegate { .. })
        ),
        _ => false,
    }
}

fn refusals(w: &World, agent: AgentId, tool: &str) -> Vec<Option<String>> {
    let s = w.state();
    w.log()
        .into_iter()
        .filter_map(|e| match e.event {
            ProjectEvent::ActionProposed(a) if a.agent == agent && is_call(&a.request, tool) => {
                Some(a)
            }
            _ => None,
        })
        .map(|a| s.action(a.id).unwrap().error.clone())
        .collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_leads_own_files_and_commits_never_reach_main() {
    let w = World::new(Setup::new(SCRIPT)).await;
    let task = w.send("Make the page").await;
    w.until("the builder's task is done", |s| {
        matches!(s.task(task).unwrap().state, TaskState::Done(..))
    })
    .await;
    let s = w.state();
    let project_lead = s.project().unwrap().lead;
    let page = agent(&s, "Page");
    assert!(
        refusals(&w, project_lead, "report")
            .iter()
            .all(Option::is_none),
        "nothing the project lead did itself stops its report: it lands nothing"
    );

    let branch = s
        .branches()
        .find(|b| b.worker == page)
        .expect("the worker's branch for its task")
        .name
        .clone();
    let shown = std::process::Command::new("git")
        .arg("-C")
        .arg(w.project_dir())
        .args(["show", &format!("{branch}:seen.txt")])
        .output()
        .unwrap();
    assert!(shown.status.success(), "the worker listed its files");
    let seen = String::from_utf8(shown.stdout).unwrap();
    assert!(!seen.contains("own.txt"), "the worker got {seen}");
    assert_eq!(
        read(&w.project_dir().join("page.html")).as_deref(),
        Some("<h1>Page</h1>")
    );
    assert!(read(&w.project_dir().join("own.txt")).is_none());
    let by_lead = std::process::Command::new("git")
        .arg("-C")
        .arg(w.project_dir())
        .args(["log", "--format=%s", "--author=project-lead", "HEAD"])
        .output()
        .unwrap();
    assert!(
        by_lead.stdout.is_empty(),
        "the project lead's commit is not on main"
    );
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_delegated_agent_can_edit_files_itself_while_lead_stays_delegate_only() {
    let w = World::new(Setup::new(SCRIPT)).await;
    let task = w.send("Build the API").await;
    w.settle().await;
    let s = w.state();
    let tech = agent(&s, "Tech");

    let reviews = refusals(&w, tech, "review");
    let reports = refusals(&w, tech, "report");
    assert_eq!(
        reviews,
        vec![],
        "Tech hears the verdict and reviews nothing"
    );
    assert_eq!(reports, vec![None], "{reports:?}");
    let reviewers: Vec<_> = s
        .agents()
        .filter(|a| a.name.starts_with("Review of "))
        .map(|a| a.id)
        .collect();
    assert_eq!(
        reviewers.len(),
        2,
        "each report to an agent has its own reviewer"
    );
    for reviewer in reviewers {
        assert_eq!(refusals(&w, reviewer, "review"), vec![None]);
    }

    assert!(matches!(s.task(task).unwrap().state, TaskState::Done(..)));
    assert!(read(&w.project_dir().join("routes.ts")).is_some());
    assert!(read(&w.project_dir().join("lead.txt")).is_some());
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_lead_and_the_agent_it_starts_both_delegate_to_fresh_agents() {
    let w = World::new(Setup::new(SCRIPT)).await;
    let task = w.send("Make the list").await;
    w.settle().await;
    let s = w.state();
    let project_lead = s.project().unwrap().lead;
    let list = agent(&s, "List");
    let helper = agent(&s, "Helper");

    assert_eq!(refusals(&w, project_lead, "delegate"), vec![None]);
    assert_eq!(
        refusals(&w, list, "delegate"),
        vec![None],
        "an agent the lead started delegates too"
    );
    assert_eq!(s.parent_of(list), Some(project_lead));
    assert_eq!(s.parent_of(helper), Some(list));
    let split = |of| -> (Vec<AgentId>, usize) {
        let (reviewers, workers): (Vec<AgentId>, Vec<AgentId>) = s
            .agents()
            .map(|a| a.id)
            .filter(|a| *a != of && s.parent_of(*a) == Some(of))
            .partition(|a| s.agent(*a).unwrap().name.starts_with("Review of "));
        let retired = reviewers
            .iter()
            .filter(|a| s.agent(**a).unwrap().state == AgentState::Retired)
            .count();
        (workers, retired)
    };
    assert_eq!(
        split(project_lead),
        (vec![list], 1),
        "List, and its report's reviewer, retired in the turn that gave its verdict"
    );
    assert_eq!(
        split(list),
        (vec![helper], 1),
        "Helper, and its report's reviewer, retired in the turn that gave its verdict"
    );
    assert!(matches!(s.task(task).unwrap().state, TaskState::Done(..)));
    assert_eq!(
        read(&w.project_dir().join("list.js")).as_deref(),
        Some("export const items = [];")
    );
    w.finish().await;
}
