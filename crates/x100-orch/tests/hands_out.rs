//! The chief and the leads hand all of the work out. One that writes files itself, or commits
//! them with git, has its report and its accepts refused, its workers start without those files,
//! and none of them reach main; once it undoes them as the refusal says, its workers' work goes
//! up. In-process, on the fake harness and the fake clock.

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
# page to a worker and waits, its own commit still on its branch while the worker starts.
[[turn]]
when = { input_contains = "Make the page" }
steps = [
  { write = "own.txt", content = "the chief's own" },
  { run = "git add -A && git -c user.name=chief -c user.email=chief@x100 commit -qm 'my own'" },
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "Made it myself." } } },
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

# It undoes its own change as the refusal said, then accepts and reports.
[[turn]]
when = { input_contains = "Page written." }
steps = [
  { run = "git reset -q --hard refs/x100/settled/{{pack:Your id}} && git clean -qfd" },
  { call = { review = { task = "{{input:Report on}}", verdict = "accept" } } },
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "The page is made." } } },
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
            ("report", ToolCall::Report { .. }) | ("review", ToolCall::Review { .. })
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
