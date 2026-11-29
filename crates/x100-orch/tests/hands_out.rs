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
  { call = { delegate = { to = { child = "{{team.Tech}}" }, task = { new = { level = "task", produces = ["code"], title = "Build the page", ask = "One page.", attachments = [] } }, effort = "low" } }, save = "page" },
  { call = { wait = { on = { report = "{{page.task}}" }, task = "{{input:Current task}}", progress = { note = "The page is with Tech.", done = 20 } } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Tech\n", input_contains = "A task for you: Build the page" }
steps = [
  { call = { delegate = { to = { new_worker = { role = "Page", charter = "Writes the page." } }, task = { new = { level = "task", produces = ["code"], title = "Write the page", ask = "One page.", attachments = [] } }, effort = "low" } }, save = "page" },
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

# The chief can create and delegate directly to a non-manager worker; that non-manager worker is
# refused if it tries to delegate further.
[[turn]]
when = { start_pack_contains = "ROLE: Chief\n", input_contains = "Make the list" }
steps = [
  { call = { delegate = { to = { new_worker = { role = "List", charter = "Writes the list." } }, task = { new = { level = "task", produces = ["code"], title = "Write the list", ask = "One list.", attachments = [] } }, effort = "low" } }, save = "list" },
  { call = { wait = { on = { report = "{{list.task}}" }, task = "{{input:Current task}}", progress = { note = "The list is with List.", done = 20 } } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: List\n", input_contains = "A task for you: Write the list" }
steps = [
  { call = { delegate = { to = { new_worker = { role = "Helper", charter = "Helps." } }, task = { new = { level = "task", produces = ["code"], title = "Help write the list", ask = "Help.", attachments = [] } }, effort = "low" } } },
  { write = "list.js", content = "export const items = [];" },
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "The list is written." } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Chief\n", input_contains = "The list is written." }
steps = [
  { call = { review = { task = "{{input:Report on}}", verdict = "accept" } } },
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "The list is in." } } },
]

# The lead writes a file of its own, then starts a worker.
[[turn]]
when = { input_contains = "A task for you: Build the API part" }
steps = [
  { write = "lead.txt", content = "the lead's own" },
  { call = { delegate = { to = { new_worker = { role = "Backend", charter = "Writes the routes." } }, task = { new = { level = "task", produces = ["code"], title = "Write the routes", ask = "Two routes.", attachments = [] } }, effort = "low" } }, save = "routes" },
  { call = { wait = { on = { report = "{{routes.task}}" }, task = "{{input:Current task}}", progress = { note = "Routes delegated.", done = 20 } } } },
]

# A lead: the chief forms a team of one and hands it the API.
[[turn]]
when = { input_contains = "Build the API" }
steps = [
  { call = { form_team = { leads = [{ role = "Tech", charter = "Tech.", effort = { min = "low", max = "high" }, budget = 5000000 }] } }, save = "team" },
  { call = { delegate = { to = { child = "{{team.Tech}}" }, task = { new = { level = "task", produces = ["code"], title = "Build the API part", ask = "The routes.", attachments = [] } }, effort = "low" } }, save = "api" },
  { call = { wait = { on = { report = "{{api.task}}" }, task = "{{input:Current task}}", progress = { note = "The API is with Tech.", done = 20 } } } },
]

[[turn]]
when = { input_contains = "A task for you: Write the routes" }
steps = [
  { write = "routes.ts", content = "export const routes = [];" },
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Routes written." } } },
]

# Non-chief managers are encouraged to delegate but not hard-blocked from editing code themselves.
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
async fn a_lead_can_edit_files_itself_while_chief_stays_delegate_only() {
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
async fn a_chief_can_start_workers_directly_and_non_managers_cannot_delegate() {
    let w = World::new(Setup::new(SCRIPT)).await;
    let task = w.send("Make the list").await;
    w.settle().await;
    let s = w.state();
    let chief = s.project().unwrap().ceo;
    let list = agent(&s, "List");

    let chief_delegates = refusals(&w, chief, "delegate");
    assert_eq!(
        chief_delegates,
        vec![None],
        "the chief can create a worker directly"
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

    assert_eq!(s.children(chief), vec![list]);
    assert!(matches!(s.task(task).unwrap().state, TaskState::Done(..)));
    assert_eq!(
        read(&w.project_dir().join("list.js")).as_deref(),
        Some("export const items = [];")
    );
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_lead_with_a_legacy_settled_ref_is_not_blocked_after_another_leads_merge() {
    // Reproduces a lead created under an earlier build (which left `refs/x100/settled/<lead>` in
    // git) receiving a sibling lead's merged files when refreshed from Chief: Tech must not have
    // Design's accepted logo files flagged as Tech's own edits when accepting or reporting work.
    const SIBLING_SCRIPT: &str = r#"
[harness]
name = "fake-sibling-settled"

[[model]]
model = "fake-one"
context_window = 200000
cache_lifetime_secs = 604800
efforts = ["low", "medium", "high", "max"]
price = { input = 1.0, output = 5.0 }

[[turn]]
when = { start_pack_contains = "ROLE: Chief\n", input_contains = "Init team" }
steps = [
  { call = { form_team = { leads = [
      { role = "Tech", charter = "Builds features.", effort = { min = "low", max = "high" }, budget = 5000000 },
      { role = "Design", charter = "Designs brand assets.", effort = { min = "low", max = "high" }, budget = 5000000 },
    ] } }, save = "team" },
  { call = { delegate = { to = { child = "{{team.Tech}}" }, task = { new = { level = "task", produces = ["code"], title = "Scaffold app", ask = "Init.", attachments = [] } }, effort = "low" } }, save = "init" },
  { call = { wait = { on = { report = "{{init.task}}" }, task = "{{input:Current task}}", progress = { note = "Scaffolding.", done = 20 } } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Tech\n", input_contains = "A task for you: Scaffold app" }
steps = [
  { write = "app.ts", content = "export const app = true;\n" },
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Scaffolded." } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Chief\n", input_contains = "Scaffolded." }
steps = [
  { call = { review = { task = "{{input:Report on}}", verdict = "accept" } } },
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "Team ready." } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Chief\n", input_contains = "Ship logo" }
steps = [
  { call = { delegate = { to = { child = "{{pack:Lead Design}}" }, task = { new = { level = "task", produces = ["code"], title = "Create logo", ask = "Add logo.svg.", attachments = [] } }, effort = "low" } }, save = "logo" },
  { call = { wait = { on = { report = "{{logo.task}}" }, task = "{{input:Current task}}", progress = { note = "Logo with Design.", done = 20 } } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Design\n", input_contains = "A task for you: Create logo" }
steps = [
  { write = "logo.svg", content = "<svg></svg>\n" },
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Logo created." } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Chief\n", input_contains = "Logo created." }
steps = [
  { call = { review = { task = "{{input:Report on}}", verdict = "accept" } } },
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "Logo merged." } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Chief\n", input_contains = "Build challenge questions" }
steps = [
  { call = { delegate = { to = { child = "{{pack:Lead Tech}}" }, task = { new = { level = "task", produces = ["code"], title = "Challenge questions", ask = "Write questions.", attachments = [] } }, effort = "low" } }, save = "q" },
  { call = { wait = { on = { report = "{{q.task}}" }, task = "{{input:Current task}}", progress = { note = "With Tech.", done = 20 } } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Tech\n", input_contains = "A task for you: Challenge questions" }
steps = [
  { call = { delegate = { to = { new_worker = { role = "Writer", charter = "Writes questions." } }, task = { new = { level = "task", produces = ["code"], title = "Write questions", ask = "Draft questions.ts.", attachments = [] } }, effort = "low" } }, save = "w" },
  { call = { wait = { on = { report = "{{w.task}}" }, task = "{{input:Current task}}", progress = { note = "With Writer.", done = 20 } } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Writer\n", input_contains = "A task for you: Write questions" }
steps = [
  { write = "questions.ts", content = "export const questions = ['Q1'];\n" },
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Questions written." } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Tech\n", input_contains = "Questions written." }
steps = [
  { call = { review = { task = "{{input:Report on}}", verdict = "accept" } } },
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "Challenge questions ready." } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Chief\n", input_contains = "Challenge questions ready." }
steps = [
  { call = { review = { task = "{{input:Report on}}", verdict = "accept" } } },
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "Challenge questions shipped." } } },
]
"#;

    let w = World::new(Setup::new(SIBLING_SCRIPT)).await;
    let init = w.send("Init team").await;
    w.until("init task done", |s| {
        matches!(s.task(init).map(|t| &t.state), Some(TaskState::Done(..)))
    })
    .await;
    w.settle().await;

    // Plant a legacy settled ref on Tech (as an earlier build where leads were `hands_out` did).
    let tech = agent(&w.state(), "Tech");
    let git = x100_store::Git::new(w.project_dir());
    let tech_head = git.resolve(&format!("x100/{tech}")).unwrap();
    let legacy_ref = format!("refs/x100/settled/{tech}");
    git.set_ref(&legacy_ref, &tech_head).unwrap();
    assert!(git.resolve(&legacy_ref).is_ok());

    // Design lands logo.svg into Chief and main while Tech still has the legacy settled ref.
    let logo = w.send("Ship logo").await;
    w.until("logo task done", |s| {
        matches!(s.task(logo).map(|t| &t.state), Some(TaskState::Done(..)))
    })
    .await;
    w.settle().await;
    assert!(read(&w.project_dir().join("logo.svg")).is_some());

    // Chief delegates new work to Tech: Tech's branch refreshes from Chief (pulling logo.svg),
    // clears its stale settled ref, accepts Writer's work, and ships cleanly without refusal.
    let questions = w.send("Build challenge questions").await;
    w.until("challenge questions task done", |s| {
        matches!(
            s.task(questions).map(|t| &t.state),
            Some(TaskState::Done(..))
        )
    })
    .await;
    w.settle().await;

    assert!(
        git.resolve(&legacy_ref).is_err(),
        "stale settled ref on lead was cleared"
    );
    assert_eq!(refusals(&w, tech, "review"), vec![None]);
    assert_eq!(refusals(&w, tech, "report"), vec![None, None]);
    assert_eq!(
        read(&w.project_dir().join("logo.svg")).as_deref(),
        Some("<svg></svg>\n")
    );
    assert_eq!(
        read(&w.project_dir().join("questions.ts")).as_deref(),
        Some("export const questions = ['Q1'];\n")
    );
    w.finish().await;
}
