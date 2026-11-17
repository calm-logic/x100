//! The chief and the leads hand all of the work out, the chief only to its leads. A chief that
//! tries to start a worker is told to form a lead, and the work reaches main through it. One that
//! writes files itself, or commits them with git, has its report and its accepts refused, its
//! agents start without those files, and none of them reach main; once it undoes them as the
//! refusal says, its workers' work goes up. In-process, on the fake harness and the fake clock.

mod common;

use common::*;
use x100_core::action::{ActionState, Request};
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

# The chief writes a file and commits it, as a model might, and reports: refused. It hands the
# page to a Tech lead and waits, its own commit still on its branch while Tech and its worker
# start.
[[turn]]
when = { input_contains = "Make the page" }
steps = [
  { write = "own.txt", content = "the chief's own" },
  { run = "git add -A && git -c user.name=chief -c user.email=chief@x100 commit -qm 'my own'" },
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "Made it myself." } } },
  { call = { form_team = { leads = [{ role = "Tech", charter = "Tech.", effort = { min = "low", max = "high" }, budget = 5000000 }] } }, save = "team" },
  { call = { delegate = { to = { child = "{{team.Tech}}" }, task = { new = { title = "Build the page", ask = "One page.", attachments = [] } }, effort = "low" } }, save = "page" },
  { call = { wait = { on = { report = "{{page.task}}" }, task = "{{input:Current task}}", progress = { note = "The page is with Tech.", done = 20 } } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Tech\n", input_contains = "A task for you: Build the page" }
steps = [
  { call = { delegate = { to = { new_worker = { role = "Page", charter = "Writes the page." } }, task = { new = { title = "Write the page", ask = "One page.", attachments = [] } }, effort = "low" } }, save = "page" },
  { call = { wait = { on = { report = "{{page.task}}" }, task = "{{input:Current task}}", progress = { note = "The page is delegated.", done = 20 } } } },
]

[[turn]]
when = { input_contains = "A task for you: Write the page" }
steps = [
  { run = "ls > seen.txt" },
  { write = "page.html", content = "<h1>Page</h1>" },
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Page written.", no_evidence = "This test has no browser." } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Tech\n", input_contains = "Page written." }
steps = [
  { call = { review = { task = "{{input:Report on}}", verdict = "accept" } } },
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "The page is built." } } },
]

# It undoes its own change as the refusal said, then accepts and reports.
[[turn]]
when = { input_contains = "The page is built." }
steps = [
  { run = "git reset -q --hard refs/x100/settled/{{pack:Your id}} && git clean -qfd" },
  { call = { review = { task = "{{input:Report on}}", verdict = "accept" } } },
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "The page is made." } } },
]

# The chief tries to start a worker itself and is refused. It forms a Tech lead and hands it the
# list; Tech starts an API worker, then a UI worker against that API.
[[turn]]
when = { start_pack_contains = "ROLE: Chief\n", input_contains = "Make the list" }
steps = [
  { call = { delegate = { to = { new_worker = { role = "List", charter = "Writes the list." } }, task = { new = { title = "Write the list", ask = "One list.", attachments = [] } }, effort = "low" } } },
  { call = { form_team = { leads = [{ role = "Tech", charter = "Builds the list.", effort = { min = "low", max = "high" }, budget = 5000000 }] } }, save = "team" },
  { call = { delegate = { to = { child = "{{team.Tech}}" }, task = { new = { title = "Build the list", ask = "An API and a UI.", attachments = [] } }, effort = "low" } }, save = "list" },
  { call = { wait = { on = { report = "{{list.task}}" }, task = "{{input:Current task}}", progress = { note = "The list is with Tech.", done = 20 } } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Tech\n", input_contains = "A task for you: Build the list" }
steps = [
  { call = { delegate = { to = { new_worker = { role = "API", charter = "Writes the API." } }, task = { new = { title = "Write the list's API", ask = "api.js.", attachments = [] } }, effort = "low" } }, save = "api" },
  { call = { wait = { on = { report = "{{api.task}}" }, task = "{{input:Current task}}", progress = { note = "The API is with its worker.", done = 20 } } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: API\n" }
steps = [
  { write = "api.js", content = "export const items = [];" },
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "The list's API is written." } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Tech\n", input_contains = "The list's API is written." }
steps = [
  { call = { review = { task = "{{input:Report on}}", verdict = "accept" } } },
  { call = { delegate = { to = { new_worker = { role = "UI", charter = "Writes the UI." } }, task = { new = { title = "Write the list's UI", ask = "ui.js against api.js.", attachments = [] } }, effort = "low" } }, save = "ui" },
  { call = { wait = { on = { report = "{{ui.task}}" }, task = "{{input:Current task}}", progress = { note = "The API is in; the UI is with its worker.", done = 50 } } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: UI\n" }
steps = [
  { write = "ui.js", content = "import { items } from './api.js';" },
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "The list's UI is written." } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Tech\n", input_contains = "The list's UI is written." }
steps = [
  { call = { review = { task = "{{input:Report on}}", verdict = "accept" } } },
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "The list is built." } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Chief\n", input_contains = "The list is built." }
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
  { call = { wait = { on = { report = "{{routes.task}}" }, task = "{{input:Current task}}", progress = { note = "Routes delegated.", done = 20 } } } },
]

# A lead: the chief forms a team of one and hands it the API.
[[turn]]
when = { input_contains = "Build the API" }
steps = [
  { call = { form_team = { leads = [{ role = "Tech", charter = "Tech.", effort = { min = "low", max = "high" }, budget = 5000000 }] } }, save = "team" },
  { call = { delegate = { to = { child = "{{team.Tech}}" }, task = { new = { title = "Build the API part", ask = "The routes.", attachments = [] } }, effort = "low" } }, save = "api" },
  { call = { wait = { on = { report = "{{api.task}}" }, task = "{{input:Current task}}", progress = { note = "The API is with Tech.", done = 20 } } } },
]

[[turn]]
when = { input_contains = "A task for you: Write the routes" }
steps = [
  { write = "routes.ts", content = "export const routes = [];" },
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Routes written." } } },
]

# The lead's accept and report are refused until it undoes its own file.
[[turn]]
when = { input_contains = "Routes written." }
steps = [
  { call = { review = { task = "{{input:Report on}}", verdict = "accept" } } },
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "Too soon." } } },
  { run = "git reset -q --hard refs/x100/settled/{{pack:Your id}} && git clean -qfd" },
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

/// Why each of `agent`'s calls named by `tool` was refused, in the order it made them; `None` for
/// one allowed.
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

/// Waits until the agent `role`, or the chief for `None`, has had a `tool` call carried out or
/// refused. A run whose first report goes through never settles, so the tests look at the first
/// ruling before they wait for the rest.
async fn first_ruling(w: &World, role: Option<&str>, tool: &str) {
    w.until(&format!("a first {tool} by {role:?} is ruled on"), |s| {
        let who = match role {
            Some(role) => s.agents().find(|a| a.role == role).map(|a| a.id),
            None => s.project().map(|p| p.ceo),
        };
        s.actions().any(|a| {
            Some(a.action.agent) == who
                && is_call(&a.action.request, tool)
                && matches!(a.state, ActionState::CarriedOut | ActionState::Failed)
        })
    })
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_chief_that_writes_files_itself_cannot_report_them() {
    let w = World::new(Setup::new(SCRIPT)).await;
    let task = w.send("Make the page").await;
    first_ruling(&w, None, "report").await;
    let chief = w.state().project().unwrap().ceo;
    let refused = refusals(&w, chief, "report")[0].clone();
    let refused = refused.expect("the first report is refused");
    assert!(
        refused.contains("you changed these files yourself: own.txt"),
        "{refused}"
    );
    w.settle().await;
    let s = w.state();
    let page = agent(&s, "Page");

    let reports = refusals(&w, chief, "report");
    assert_eq!(reports.len(), 2, "{reports:?}");
    assert_eq!(reports[1], None, "the report after the undo goes through");

    // The worker started without the chief's committed file, and only its work is on main.
    let seen = read(
        &w.project_dir()
            .join(".x100/worktrees")
            .join(page.to_string())
            .join("seen.txt"),
    )
    .expect("the worker listed its files");
    assert!(!seen.contains("own.txt"), "the worker got {seen}");
    assert!(matches!(s.task(task).unwrap().state, TaskState::Done(..)));
    assert_eq!(
        read(&w.project_dir().join("page.html")).as_deref(),
        Some("<h1>Page</h1>")
    );
    assert!(read(&w.project_dir().join("own.txt")).is_none());
    assert_eq!(
        written_by_itself(&w.project_dir(), &s, chief),
        Vec::<String>::new()
    );
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_lead_that_writes_files_itself_cannot_accept_or_report_until_it_undoes_them() {
    let w = World::new(Setup::new(SCRIPT)).await;
    let task = w.send("Build the API").await;
    first_ruling(&w, Some("Tech"), "report").await;
    let tech = w.agent("Tech");
    for tool in ["review", "report"] {
        let refused = refusals(&w, tech, tool)[0].clone();
        let refused = refused.unwrap_or_else(|| panic!("the first {tool} is refused"));
        assert!(
            refused.contains("you changed these files yourself: lead.txt"),
            "{refused}"
        );
    }
    w.settle().await;
    let s = w.state();

    let reviews = refusals(&w, tech, "review");
    let reports = refusals(&w, tech, "report");
    assert_eq!(reviews.len(), 2, "{reviews:?}");
    assert_eq!(reports.len(), 2, "{reports:?}");
    assert_eq!((&reviews[1], &reports[1]), (&None, &None));

    assert!(matches!(s.task(task).unwrap().state, TaskState::Done(..)));
    assert!(read(&w.project_dir().join("routes.ts")).is_some());
    assert!(read(&w.project_dir().join("lead.txt")).is_none());
    assert_eq!(
        written_by_itself(&w.project_dir(), &s, tech),
        Vec::<String>::new()
    );
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_chief_that_starts_a_worker_itself_is_told_to_form_a_lead_and_the_work_goes_through_it() {
    let w = World::new(Setup::new(SCRIPT)).await;
    let task = w.send("Make the list").await;
    first_ruling(&w, None, "delegate").await;
    let chief = w.state().project().unwrap().ceo;
    let refused = refusals(&w, chief, "delegate")[0]
        .clone()
        .expect("the chief's own worker is refused");
    assert!(
        refused.contains("you hand work only to your leads"),
        "{refused}"
    );
    assert!(refused.contains("form one with `form_team`"), "{refused}");
    w.settle().await;
    let s = w.state();

    let delegates = refusals(&w, chief, "delegate");
    assert_eq!(delegates.len(), 2, "{delegates:?}");
    assert_eq!(delegates[1], None, "the task for the lead goes through");
    assert!(
        s.agents().all(|a| a.role != "List"),
        "no worker was started"
    );

    // The chief over Tech, and Tech over both workers.
    let team = &s.project().unwrap().team;
    let tech = agent(&s, "Tech");
    assert_eq!(s.children(chief), vec![tech]);
    for role in ["API", "UI"] {
        assert_eq!(team.parent(agent(&s, role)), Some(tech), "{role}");
    }
    assert!(matches!(s.task(task).unwrap().state, TaskState::Done(..)));
    assert!(read(&w.project_dir().join("api.js")).is_some());
    assert!(read(&w.project_dir().join("ui.js")).is_some());
    w.finish().await;
}
