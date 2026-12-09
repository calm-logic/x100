mod common;

use common::*;
use x100_core::action::Request;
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
  { call = { form_team = { team_leads = [{ role = "Tech", charter = "Tech.", effort = { min = "low", max = "high" }, budget = 5000000 }] } }, save = "team" },
  { call = { delegate = { to = { child = "{{team.Tech}}" }, task = { new = { title = "Build the page", ask = "One page.", attachments = [] } }, effort = "low" } }, save = "page" },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "The page is with Tech.", done = 20 } } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Tech\n", input_contains = "A task for you: Build the page" }
steps = [
  { call = { delegate = { to = { new_worker = { role = "Page", charter = "Writes the page." } }, task = { new = { title = "Write the page", ask = "One page.", attachments = [] } }, effort = "low" } }, save = "page" },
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
  { call = { review = { task = "{{input:Report on}}", verdict = "accept" } } },
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "The page is built." } } },
]

[[turn]]
when = { input_contains = "The page is built." }
steps = [
  { call = { review = { task = "{{input:Report on}}", verdict = "accept" } } },
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "The page is made." } } },
]

# The project lead can create and delegate directly to a non-manager worker; that non-manager worker is
# refused if it tries to delegate further.
[[turn]]
when = { start_pack_contains = "NAME: Lead\n", input_contains = "Make the list" }
steps = [
  { call = { delegate = { to = { new_worker = { role = "List", charter = "Writes the list." } }, task = { new = { title = "Write the list", ask = "One list.", attachments = [] } }, effort = "low" } }, save = "list" },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "The list is with List.", done = 20 } } } },
]

[[turn]]
when = { start_pack_contains = "NAME: List\n", input_contains = "A task for you: Write the list" }
steps = [
  { call = { delegate = { to = { new_worker = { role = "Helper", charter = "Helps." } }, task = { new = { title = "Help write the list", ask = "Help.", attachments = [] } }, effort = "low" } } },
  { write = "list.js", content = "export const items = [];" },
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "The list is written." } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Lead\n", input_contains = "The list is written." }
steps = [
  { call = { review = { task = "{{input:Report on}}", verdict = "accept" } } },
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "The list is in." } } },
]

# The lead writes a file of its own, then starts a worker.
[[turn]]
when = { input_contains = "A task for you: Build the API part" }
steps = [
  { write = "lead.txt", content = "the lead's own" },
  { call = { delegate = { to = { new_worker = { role = "Backend", charter = "Writes the routes." } }, task = { new = { title = "Write the routes", ask = "Two routes.", attachments = [] } }, effort = "low" } }, save = "routes" },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "Routes delegated.", done = 20 } } } },
]

# A lead: the project lead forms a team of one and hands it the API.
[[turn]]
when = { input_contains = "Build the API" }
steps = [
  { call = { form_team = { team_leads = [{ role = "Tech", charter = "Tech.", effort = { min = "low", max = "high" }, budget = 5000000 }] } }, save = "team" },
  { call = { delegate = { to = { child = "{{team.Tech}}" }, task = { new = { title = "Build the API part", ask = "The routes.", attachments = [] } }, effort = "low" } }, save = "api" },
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
  { call = { review = { task = "{{input:Report on}}", verdict = "accept" } } },
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "The API is built." } } },
]

[[turn]]
when = { input_contains = "The API is built." }
steps = [
  { call = { review = { task = "{{input:Report on}}", verdict = "accept" } } },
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

#[tokio::test(flavor = "multi_thread")]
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

#[tokio::test(flavor = "multi_thread")]
async fn a_team_lead_can_edit_files_itself_while_lead_stays_delegate_only() {
    let w = World::new(Setup::new(SCRIPT)).await;
    let task = w.send("Build the API").await;
    w.settle().await;
    let s = w.state();
    let tech = agent(&s, "Tech");

    let reviews = refusals(&w, tech, "review");
    let reports = refusals(&w, tech, "report");
    assert_eq!(reviews, vec![None], "{reviews:?}");
    assert_eq!(reports, vec![None], "{reports:?}");

    assert!(matches!(s.task(task).unwrap().state, TaskState::Done(..)));
    assert!(read(&w.project_dir().join("routes.ts")).is_some());
    assert!(read(&w.project_dir().join("lead.txt")).is_some());
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_lead_can_start_workers_directly_and_non_managers_cannot_delegate() {
    let w = World::new(Setup::new(SCRIPT)).await;
    let task = w.send("Make the list").await;
    w.settle().await;
    let s = w.state();
    let project_lead = s.project().unwrap().lead;
    let list = agent(&s, "List");

    let lead_delegates = refusals(&w, project_lead, "delegate");
    assert_eq!(
        lead_delegates,
        vec![None],
        "the project lead can create a worker directly"
    );
    let worker_delegates = refusals(&w, list, "delegate");
    assert_eq!(worker_delegates.len(), 1, "{worker_delegates:?}");
    let refused = worker_delegates[0]
        .as_deref()
        .expect("a non-manager worker's delegate is refused");
    assert!(refused.contains("only managers"), "{refused}");
    assert!(
        s.agents().all(|a| a.role != "Helper"),
        "the non-manager worker started no sub-worker"
    );

    assert_eq!(s.children(project_lead), vec![list]);
    assert!(matches!(s.task(task).unwrap().state, TaskState::Done(..)));
    assert_eq!(
        read(&w.project_dir().join("list.js")).as_deref(),
        Some("export const items = [];")
    );
    w.finish().await;
}
