mod common;

use std::collections::BTreeMap;

use common::*;
use x100_core::agent::AgentEvent;
use x100_core::event::ProjectEvent;
use x100_core::fold::{LeaseRecord, ProjectState};
use x100_core::id::{AgentId, RunId, TaskId};
use x100_core::inbox::InboxItem;
use x100_core::party::Actor;
use x100_core::project::SettingChange;
use x100_core::run::LeaseStart;
use x100_core::task::TaskState;
use x100_core::thread::{ItemBody, ThreadKey};

const SCRIPT: &str = r#"
[harness]
name = "fake-reuse"

[[model]]
model = "fake-one"
context_window = 200000
cache_lifetime_secs = 300
efforts = ["low", "medium", "high"]
price = { input = 1.0, output = 5.0 }

[[turn]]
when = { start_pack_contains = "NAME: Lead\n", input_contains = "Target: " }
repeat = true
steps = [
  { call = { delegate = { name = "{{input:Name}}", task = { new = { title = "{{input:Start}}", ask = "Target: {{input:Target}}", attachments = [] } }, effort = "low" } } },
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "Handed on." } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Lead\n", input_contains = "Start: " }
repeat = true
steps = [
  { call = { delegate = { name = "{{input:Name}}", task = { new = { title = "{{input:Start}}", ask = "As named.", attachments = [] } }, effort = "low" } } },
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "Handed on." } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Lead\n", input_contains = "Reuse: " }
repeat = true
steps = [
  { call = { delegate = { reuse = "{{input:Run}}", task = { new = { title = "{{input:Reuse}}", ask = "As named.", attachments = [] } }, effort = "low" } } },
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "Handed on again." } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Lead\n", input_contains = "Many: " }
steps = [
  { call = { delegate = { name = "C1", task = { new = { title = "hold-1", ask = "Hold.", attachments = [] } }, effort = "low" } } },
  { call = { delegate = { name = "C2", task = { new = { title = "hold-2", ask = "Hold.", attachments = [] } }, effort = "low" } } },
  { call = { delegate = { name = "C3", task = { new = { title = "hold-3", ask = "Hold.", attachments = [] } }, effort = "low" } } },
  { call = { delegate = { name = "C4", task = { new = { title = "hold-4", ask = "Hold.", attachments = [] } }, effort = "low" } } },
  { call = { delegate = { name = "C5", task = { new = { title = "hold-5", ask = "Hold.", attachments = [] } }, effort = "low" } } },
  { call = { delegate = { name = "C6", task = { new = { title = "hold-6", ask = "Hold.", attachments = [] } }, effort = "low" } } },
  { call = { delegate = { name = "C7", task = { new = { title = "hold-7", ask = "Hold.", attachments = [] } }, effort = "low" } } },
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "Handed out." } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Lead\n", input_contains = "Cancel: " }
steps = [
  { call = { cancel_task = { task = "{{input:Cancel}}", reason = "No longer needed." } } },
  { call = { delegate = { name = "C8", task = { new = { title = "hold-8", ask = "Hold.", attachments = [] } }, effort = "low" } } },
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "One more." } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Lead\n", input_contains = "List: " }
repeat = true
steps = [
  { call = { thread = { thread = "{{input:List}}", kind = "subagent" } } },
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "Listed." } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Lead\n", input_contains = "Dear: " }
repeat = true
steps = [
  { call = { delegate = { name = "{{input:Name}}", task = { new = { title = "{{input:Dear}}", ask = "As named.", attachments = [] } }, effort = "low", models = [{ model = "dear", effort = "low" }] } } },
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "Handed on." } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Lead\n", input_contains = "Later-reuse: " }
repeat = true
steps = [
  { call = { schedule = { when = { once = { at = 1794391200000 } }, does = { delegate = { reuse = "{{input:Run}}", title = "{{input:Later-reuse}}", ask = "As named.", effort = "low" } } } } },
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "Scheduled." } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Lead\n", input_contains = "Later-delegate: " }
repeat = true
steps = [
  { call = { schedule = { when = { once = { at = 1794391200000 } }, does = { delegate = { name = "{{input:Name}}", title = "{{input:Later-delegate}}", ask = "As named.", effort = "low" } } } } },
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "Scheduled." } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Lead\n", input_contains = "Window: " }
steps = [
  { call = { delegate = { name = "Spare", task = { new = { title = "queued-work", ask = "Queued.", attachments = [] } }, effort = "low" } }, save = "queued" },
  { call = { reassign_task = { task = "{{queued.task}}", to = "{{input:Agent}}" } } },
  { call = { review = { task = "{{input:Accept}}", verdict = "accept" } } },
  { call = { delegate = { reuse = "{{input:Run}}", task = { new = { title = "window-reuse", ask = "As named.", attachments = [] } }, effort = "low" } } },
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "Tried the window." } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Lead\n", input_contains = "Busy: " }
steps = [
  { call = { delegate = { name = "Spare", task = { new = { title = "{{input:Busy}}", ask = "Hold.", attachments = [] } }, effort = "low" } }, save = "held" },
  { call = { reassign_task = { task = "{{held.task}}", to = "{{input:Agent}}" } } },
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "Kept them busy." } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Lead\n", input_contains = "A report on window-work" }
repeat = true
steps = [{ text = "Holding the report." }]

[[turn]]
when = { start_pack_contains = "NAME: Lead\n", input_contains = "Report on: " }
repeat = true
steps = [{ call = { review = { task = "{{input:Report on}}", verdict = "accept" } } }]

[[turn]]
when = { start_pack_contains = "NAME: Lead\n" }
repeat = true
steps = [{ text = "Noted." }]

[[turn]]
when = { input_contains = "Report on: " }
repeat = true
steps = [
  { context = 12000 },
  { call = { review = { task = "{{input:Report on}}", verdict = "accept" } } },
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "My child's work is in." } } },
]

[[turn]]
when = { input_contains = "A task for you: peek" }
steps = [
  { call = { thread = { thread = "{{input:Target}}" } } },
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Peeked." } } },
]

[[turn]]
when = { input_contains = "A task for you: steal" }
steps = [
  { call = { delegate = { reuse = "{{input:Target}}", task = { new = { title = "stolen", ask = "As named.", attachments = [] } }, effort = "low" } } },
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Tried." } } },
]

[[turn]]
when = { input_contains = "A task for you: list-mine" }
steps = [
  { call = { thread = { thread = "self", kind = "subagent" } } },
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Listed mine." } } },
]

[[turn]]
when = { input_contains = "A task for you: list-other" }
steps = [
  { call = { thread = { thread = "{{input:Target}}", kind = "subagent" } } },
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Listed." } } },
]

[[turn]]
when = { input_contains = "A task for you: parent-work" }
steps = [
  { call = { delegate = { name = "Grand", task = { new = { title = "grand-work", ask = "As named.", attachments = [] } }, effort = "low" } } },
  { call = { wait = { task = "{{input:Task}}", progress = { note = "With Grand." } } } },
]

[[turn]]
when = { input_contains = "A task for you: deep-" }
repeat = true
steps = [
  { call = { delegate = { name = "Deeper", task = { new = { title = "deep-more", ask = "As named.", attachments = [] } }, effort = "low" } } },
  { call = { wait = { task = "{{input:Task}}", progress = { note = "Deeper." } } } },
]

[[turn]]
when = { input_contains = "A task for you: sched-deep" }
steps = [
  { call = { schedule = { when = { once = { at = 1794391200000 } }, does = { delegate = { name = "Deeper", title = "too-deep", ask = "As named.", effort = "low" } } } } },
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Tried to schedule." } } },
]

[[turn]]
when = { input_contains = "A task for you: hold-" }
repeat = true
steps = [{ call = { wait = { task = "{{input:Task}}", progress = { note = "Holding." } } } }]

[[turn]]
when = { input_contains = "A task for you: crash-" }
repeat = true
steps = [{ text = "Working." }, { crash = 4 }]

[[turn]]
when = { start_pack_contains = "Continues: ", input_contains = "A task for you: " }
steps = [
  { call = { thread = { thread = "{{pack:Continues}}" } } },
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Read my earlier run." } } },
]

[[turn]]
when = { input_contains = "A task for you: " }
repeat = true
steps = [
  { text = "Marker: the cache key is blue." },
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Done." } } },
]
"#;

const DEAR: &str = r#"
[harness]
name = "fake-dear"

[[model]]
model = "dear"
context_window = 200000
cache_lifetime_secs = 300
efforts = ["low", "medium", "high"]
price = { input = 5.0, output = 25.0 }
"#;

struct Call {
    name: String,
    output: String,
    refused: bool,
}

fn calls(w: &World, agent: AgentId) -> Vec<Call> {
    let items = w.store.threads.read_agent(agent, None, 10_000).unwrap();
    let mut names = BTreeMap::new();
    let mut out = Vec::new();
    for (_, item) in items {
        match item.body {
            ItemBody::ToolCall { call, name, .. } => {
                names.insert(call, name);
            }
            ItemBody::ToolResult {
                call,
                output,
                is_error,
            } => out.push(Call {
                name: names.get(&call).cloned().unwrap_or_default(),
                output,
                refused: is_error,
            }),
            _ => {}
        }
    }
    out
}

fn last_call(w: &World, agent: AgentId, name: &str) -> Call {
    calls(w, agent)
        .into_iter()
        .rfind(|c| c.name == name)
        .unwrap_or_else(|| panic!("no `{name}` call by {agent}:\n{}", w.summary()))
}

fn named(s: &ProjectState, name: &str) -> Vec<AgentId> {
    s.agents()
        .filter(|a| a.name == name)
        .map(|a| a.id)
        .collect()
}

fn task_titled(s: &ProjectState, title: &str) -> Option<TaskId> {
    s.tasks().find(|t| t.task.title == title).map(|t| t.task.id)
}

fn done(s: &ProjectState, title: &str) -> bool {
    s.tasks()
        .any(|t| t.task.title == title && matches!(t.state, TaskState::Done(..)))
}

fn run_of(s: &ProjectState, title: &str) -> RunId {
    let task = task_titled(s, title).unwrap_or_else(|| panic!("no task {title}"));
    s.runs()
        .find(|r| r.run.task == Some(task))
        .unwrap_or_else(|| panic!("no run for {title}"))
        .run
        .id
}

fn leases_of_run(s: &ProjectState, run: RunId) -> Vec<&LeaseRecord> {
    s.leases().filter(|l| l.lease.run == run).collect()
}

fn lead_run(s: &ProjectState, lead: AgentId) -> RunId {
    s.runs()
        .find(|r| r.run.agent == lead)
        .expect("the project lead's run")
        .run
        .id
}

fn set(w: &World, change: SettingChange) {
    w.store
        .log
        .append(Actor::Builder, ProjectEvent::SettingChanged(change))
        .unwrap();
}

async fn told(w: &World, agent: AgentId) -> Vec<String> {
    let seen = std::sync::Mutex::new(Vec::new());
    w.until("the scheduler is told", |s| {
        let notes = job_notes(s, agent);
        let told = !notes.is_empty();
        if told {
            *seen.lock().unwrap() = notes;
        }
        told
    })
    .await;
    seen.into_inner().unwrap()
}

fn job_notes(s: &ProjectState, agent: AgentId) -> Vec<String> {
    s.agent(agent)
        .map(|a| {
            a.items
                .values()
                .filter_map(|i| match i {
                    InboxItem::Job { note, .. } => Some(note.clone()),
                    _ => None,
                })
                .collect()
        })
        .unwrap_or_default()
}

fn listed_session(w: &World, run: RunId) -> String {
    let listed = last_call(w, w.lead, "thread");
    assert!(!listed.refused, "{}", listed.output);
    let rows: serde_json::Value = serde_json::from_str(&listed.output).unwrap();
    rows["passages"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["child_run"]["run"] == run.to_string())
        .and_then(|p| p["child_run"]["session"].as_str())
        .unwrap_or_else(|| panic!("no row for {run}: {rows:#}"))
        .to_owned()
}

async fn two_models() -> World {
    let turns = &SCRIPT[SCRIPT.find("[[turn]]").expect("the script's turns")..];
    let dear = format!("{DEAR}\n{turns}");
    let providers = [dear.as_str()];
    let mut setup = Setup::new(SCRIPT);
    setup.providers = &providers;
    World::new(setup).await
}

async fn handled(w: &World, body: &str) {
    let task = w.send(body).await;
    w.until("the project lead handled it", |s| {
        s.task(task).is_some_and(|t| t.state.report().is_some())
    })
    .await;
}

async fn finished(w: &World, body: &str, title: &str) {
    handled(w, body).await;
    assert!(
        task_titled(&w.state(), title).is_some(),
        "no task {title} was delegated:\n{}",
        w.summary()
    );
    w.until(&format!("{title} is done"), |s| done(s, title))
        .await;
    w.settle().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_reused_run_resumes_its_agents_warm_session_and_a_plain_delegate_mints_a_new_agent() {
    let w = World::new(Setup::new(SCRIPT)).await;
    finished(&w, "Start: first\nName: Dev", "first").await;
    let a = run_of(&w.state(), "first");
    finished(&w, &format!("Reuse: second\nRun: {a}"), "second").await;
    let reply = last_call(&w, w.lead, "delegate");
    assert!(
        reply.output.contains(&format!("\"continues\":\"{a}\"")),
        "{}",
        reply.output
    );
    finished(&w, "Start: third\nName: Eve", "third").await;

    let s = w.state();
    let devs = named(&s, "Dev");
    assert_eq!(devs.len(), 1, "a reuse mints no agent");
    let b = run_of(&s, "second");
    assert_ne!(a, b, "the reuse is a new run");
    assert_eq!(s.run(b).map(|r| r.run.agent), Some(devs[0]));
    let (was, now) = (leases_of_run(&s, a), leases_of_run(&s, b));
    assert_eq!(
        now[0].grant.why,
        LeaseStart::Resumed { from: was[0].lease },
        "the warm session goes on"
    );
    assert_eq!(now[0].session, was[0].session);

    let eve = named(&s, "Eve");
    assert_eq!(eve.len(), 1, "a plain delegate mints an agent");
    assert_ne!(eve[0], devs[0]);
    let fresh = leases_of_run(&s, run_of(&s, "third"));
    assert_eq!(
        fresh[0].grant.why,
        LeaseStart::NewTask {
            task: task_titled(&s, "third").unwrap()
        }
    );
    assert_ne!(fresh[0].session, was[0].session, "and a session of its own");
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_reuse_after_its_session_expired_starts_fresh_names_the_earlier_thread_and_reads_it() {
    let w = World::new(Setup::new(SCRIPT)).await;
    finished(&w, "Start: first\nName: Dev", "first").await;
    let s = w.state();
    let (a, dev) = (run_of(&s, "first"), named(&s, "Dev")[0]);
    w.clock_to(START + 2 * HOUR).await;
    w.settle().await;
    finished(&w, &format!("Reuse: second\nRun: {a}"), "second").await;
    finished(&w, &format!("Start: peek\nName: Sib\nTarget: {a}"), "peek").await;

    let s = w.state();
    let (was, now) = (
        leases_of_run(&s, a),
        leases_of_run(&s, run_of(&s, "second")),
    );
    assert_ne!(
        now[0].session, was[0].session,
        "the expired session is gone"
    );
    let pack = w.start_pack(now[0].lease).expect("the start pack");
    assert!(pack.contains(&format!("Continues: {a}\n")), "{pack}");
    assert!(
        pack.contains(&ThreadKey::run(dev, a).to_string()),
        "the pack names the earlier thread: {pack}"
    );
    let read = last_call(&w, dev, "thread");
    assert!(!read.refused, "{}", read.output);
    assert!(
        read.output.contains("the cache key is blue"),
        "the reused agent reads its earlier run: {}",
        read.output
    );
    let sib = named(&s, "Sib")[0];
    let peek = last_call(&w, sib, "thread");
    let seen: serde_json::Value = serde_json::from_str(&peek.output).unwrap();
    assert_eq!(
        seen["passages"],
        serde_json::json!([]),
        "the sibling's read ran and found nothing it may see: {}",
        peek.output
    );
    assert!(
        !peek.output.contains("the cache key is blue"),
        "a sibling does not read it: {}",
        peek.output
    );
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_reuse_is_refused_while_the_agent_has_an_open_run_and_to_another_delegator() {
    let w = World::new(Setup::new(SCRIPT)).await;
    handled(&w, "Start: hold-a\nName: Dev").await;
    let a = run_of(&w.state(), "hold-a");
    handled(&w, &format!("Reuse: again\nRun: {a}")).await;
    let busy = last_call(&w, w.lead, "delegate");
    assert!(busy.refused, "{}", busy.output);
    assert!(busy.output.starts_with("busy: "), "{}", busy.output);
    assert!(busy.output.contains("still has run"), "{}", busy.output);
    assert!(
        busy.output.contains("a fresh delegation works"),
        "{}",
        busy.output
    );
    assert!(task_titled(&w.state(), "again").is_none(), "nothing queued");

    finished(&w, "Start: first\nName: Ann", "first").await;
    let first = run_of(&w.state(), "first");
    finished(
        &w,
        &format!("Start: steal\nName: Tech\nTarget: {first}"),
        "steal",
    )
    .await;
    let tech = named(&w.state(), "Tech")[0];
    let stolen = last_call(&w, tech, "delegate");
    assert!(stolen.refused, "{}", stolen.output);
    assert!(
        stolen.output.contains("no run of yours delegated it"),
        "{}",
        stolen.output
    );
    finished(&w, &format!("Reuse: mine\nRun: {first}"), "mine").await;
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_reuse_is_refused_for_a_retired_agent_and_a_failed_run() {
    let w = World::new(Setup::new(SCRIPT)).await;
    finished(&w, "Start: first\nName: Ann", "first").await;
    let first = run_of(&w.state(), "first");
    let ann = named(&w.state(), "Ann")[0];
    w.store
        .log
        .append(
            Actor::Daemon,
            ProjectEvent::Agent {
                agent: ann,
                event: AgentEvent::Retired,
            },
        )
        .unwrap();
    handled(&w, &format!("Reuse: after-retiring\nRun: {first}")).await;
    let retired = last_call(&w, w.lead, "delegate");
    assert!(retired.refused, "{}", retired.output);
    assert!(
        retired.output.contains("its agent has retired"),
        "{}",
        retired.output
    );

    handled(&w, "Start: crash-a\nName: Crashy").await;
    w.until("Crashy is held after its connections failed", |s| {
        named(s, "Crashy").first().is_some_and(|c| {
            s.leases()
                .filter(|l| l.run.agent == *c)
                .filter(|l| matches!(l.state, x100_core::run::LeaseState::Failed(_)))
                .count()
                >= 3
        })
    })
    .await;
    let crashed = run_of(&w.state(), "crash-a");
    handled(&w, &format!("Reuse: after-crash\nRun: {crashed}")).await;
    let failed = last_call(&w, w.lead, "delegate");
    assert!(failed.refused, "{}", failed.output);
    assert!(failed.output.contains("it failed"), "{}", failed.output);
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_reused_delegator_lists_and_reads_the_children_of_its_earlier_run() {
    let w = World::new(Setup::new(SCRIPT)).await;
    finished(&w, "Start: parent-work\nName: Dev", "parent-work").await;
    let s = w.state();
    let (a, grand) = (run_of(&s, "parent-work"), run_of(&s, "grand-work"));
    let dev = named(&s, "Dev")[0];
    finished(&w, &format!("Reuse: list-mine\nRun: {a}"), "list-mine").await;
    let listed = last_call(&w, dev, "thread");
    assert!(!listed.refused, "{}", listed.output);
    let rows: serde_json::Value = serde_json::from_str(&listed.output).unwrap();
    let runs: Vec<&str> = rows["passages"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|p| p["child_run"]["run"].as_str())
        .collect();
    assert_eq!(
        runs,
        vec![grand.to_string()],
        "its earlier run's child: {rows:#}"
    );
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_lead_lists_its_child_runs_with_their_state_and_another_agent_lists_none_of_them() {
    let w = World::new(Setup::new(SCRIPT)).await;
    finished(&w, "Start: parent-work\nName: Dev", "parent-work").await;
    handled(&w, "Start: hold-b\nName: Holder").await;
    let s = w.state();
    let (lead_run, dev_run, holder_run, grand) = (
        lead_run(&s, w.lead),
        run_of(&s, "parent-work"),
        run_of(&s, "hold-b"),
        run_of(&s, "grand-work"),
    );
    handled(&w, &format!("List: {lead_run}")).await;
    let listed = last_call(&w, w.lead, "thread");
    assert!(!listed.refused, "{}", listed.output);
    let rows: serde_json::Value = serde_json::from_str(&listed.output).unwrap();
    let rows: Vec<&serde_json::Value> = rows["passages"].as_array().unwrap().iter().collect();
    let row = |run: RunId| {
        rows.iter()
            .find(|p| p["child_run"]["run"] == run.to_string())
            .unwrap_or_else(|| panic!("no row for {run}: {rows:#?}"))
    };
    let order: Vec<&str> = rows
        .iter()
        .filter_map(|p| p["child_run"]["run"].as_str())
        .collect();
    assert_eq!(
        order,
        vec![holder_run.to_string(), dev_run.to_string()],
        "the lead's children, newest first, and not Dev's child"
    );
    assert!(!order.contains(&grand.to_string().as_str()));

    let dev_row = row(dev_run);
    assert_eq!(dev_row["child_run"]["name"], "Dev");
    assert_eq!(dev_row["child_run"]["session"], "resumable");
    assert!(
        dev_row["child_run"].get("reuse_refused").is_none(),
        "{dev_row:#}"
    );
    assert_eq!(dev_row["outcome"], "My child's work is in.");
    assert_eq!(dev_row["model"], "fake-one");
    assert_eq!(dev_row["task_state"], "done");
    assert_eq!(
        dev_row["reference"]["task"],
        task_titled(&s, "parent-work").unwrap().to_string()
    );
    assert!(dev_row["last_active"].is_number(), "{dev_row:#}");
    assert!(dev_row["context_tokens"].is_number(), "{dev_row:#}");

    let holder_row = row(holder_run);
    assert_eq!(holder_row["child_run"]["name"], "Holder");
    assert!(
        holder_row["child_run"]["reuse_refused"]
            .as_str()
            .is_some_and(|w| w.contains("still has run")),
        "{holder_row:#}"
    );

    finished(
        &w,
        &format!("Start: list-other\nName: Nosy\nTarget: {lead_run}"),
        "list-other",
    )
    .await;
    let nosy = named(&w.state(), "Nosy")[0];
    let listed = last_call(&w, nosy, "thread");
    assert!(!listed.refused, "the query runs: {}", listed.output);
    let rows: serde_json::Value = serde_json::from_str(&listed.output).unwrap();
    let theirs: Vec<&serde_json::Value> = rows["passages"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|p| p.get("child_run").is_some())
        .collect();
    assert!(theirs.is_empty(), "no child runs of the lead's: {rows:#}");
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_delegation_four_below_the_lead_is_admitted_and_a_fifth_is_refused_by_its_setting() {
    let w = World::new(Setup::new(SCRIPT)).await;
    handled(&w, "Start: deep-1\nName: Deeper").await;
    w.until("four delegations below the lead", |s| {
        named(s, "Deeper").len() >= 4
    })
    .await;
    w.settle().await;
    let s = w.state();
    let deeper = named(&s, "Deeper");
    assert_eq!(deeper.len(), 4, "the fourth below the lead is admitted");
    let refused: Vec<Call> = deeper
        .iter()
        .flat_map(|a| calls(&w, *a))
        .filter(|c| c.name == "delegate" && c.refused)
        .collect();
    assert_eq!(refused.len(), 1, "only the fifth is refused");
    assert!(
        refused[0]
            .output
            .contains("refused by `max_delegation_depth`, which is 4"),
        "{}",
        refused[0].output
    );
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_seventh_open_child_is_refused_by_its_setting_and_a_closed_child_frees_a_place() {
    let w = World::new(Setup::new(SCRIPT)).await;
    handled(&w, "Many: hold").await;
    let s = w.state();
    let minted: Vec<usize> = (1..=7).map(|n| named(&s, &format!("C{n}")).len()).collect();
    assert_eq!(minted, vec![1, 1, 1, 1, 1, 1, 0], "six are admitted");
    let seventh = last_call(&w, w.lead, "delegate");
    assert!(seventh.refused, "{}", seventh.output);
    assert!(
        seventh
            .output
            .contains("refused by `max_open_children`, which is 6"),
        "{}",
        seventh.output
    );
    let one = task_titled(&s, "hold-1").unwrap();
    handled(&w, &format!("Cancel: {one}")).await;
    let s = w.state();
    assert!(
        s.run(run_of(&s, "hold-1")).is_some_and(|r| !r.is_open()),
        "the cancelled child's run closed"
    );
    assert_eq!(named(&s, "C8").len(), 1, "a closed child does not count");
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn runs_list_says_a_run_is_reusable_exactly_when_delegate_reuses_it() {
    let w = World::new(Setup::new(SCRIPT)).await;
    finished(&w, "Start: first\nName: Ann", "first").await;
    handled(&w, "Start: hold-c\nName: Holder").await;
    let s = w.state();
    let rows = serde_json::to_value(s.run_rows()).unwrap();
    let listed = |run: RunId| {
        rows.as_array()
            .unwrap()
            .iter()
            .find(|r| r["run"]["id"] == run.to_string())
            .map(|r| r.get("reuse_refused").cloned())
            .unwrap_or_else(|| panic!("no row for {run}: {rows:#}"))
    };
    let (free, held) = (run_of(&s, "first"), run_of(&s, "hold-c"));
    assert_eq!(listed(free), None, "runs.list: reusable");
    assert!(
        listed(held).is_some_and(|w| w.get("open").is_some()),
        "runs.list: busy with an open run: {rows:#}"
    );
    handled(&w, &format!("Reuse: second\nRun: {free}")).await;
    assert!(!last_call(&w, w.lead, "delegate").refused);
    handled(&w, &format!("Reuse: third\nRun: {held}")).await;
    assert!(last_call(&w, w.lead, "delegate").refused);
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_scheduled_reuse_continues_the_run_when_it_fires() {
    let w = World::new(Setup::new(SCRIPT)).await;
    finished(&w, "Start: first\nName: Dev", "first").await;
    let a = run_of(&w.state(), "first");
    handled(&w, &format!("Later-reuse: later\nRun: {a}")).await;
    assert!(!last_call(&w, w.lead, "schedule").refused);
    w.clock_to(START + HOUR).await;
    w.until("the scheduled reuse is done", |s| done(s, "later"))
        .await;
    w.settle().await;
    let s = w.state();
    let devs = named(&s, "Dev");
    assert_eq!(devs.len(), 1, "a scheduled reuse mints no agent");
    let later = s.run(run_of(&s, "later")).unwrap();
    assert_eq!(later.run.agent, devs[0]);
    assert_eq!(later.run.continues, Some(a));
    assert!(
        job_notes(&s, w.lead).is_empty(),
        "{:?}",
        job_notes(&s, w.lead)
    );
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_scheduled_reuse_whose_agent_is_busy_when_it_fires_is_refused_and_the_scheduler_told() {
    let w = World::new(Setup::new(SCRIPT)).await;
    finished(&w, "Start: first\nName: Dev", "first").await;
    let a = run_of(&w.state(), "first");
    handled(&w, &format!("Later-reuse: later\nRun: {a}")).await;
    assert!(!last_call(&w, w.lead, "schedule").refused);
    let dev = named(&w.state(), "Dev")[0];
    handled(&w, &format!("Busy: hold-x\nAgent: {dev}")).await;
    assert!(!last_call(&w, w.lead, "reassign_task").refused);
    w.until("Dev holds hold-x", |s| {
        s.open_run(dev, task_titled(s, "hold-x")).is_some()
    })
    .await;
    w.clock_to(START + HOUR).await;
    let notes = told(&w, w.lead).await;
    w.settle().await;
    let s = w.state();
    assert!(task_titled(&s, "later").is_none(), "nothing delegated");
    assert_eq!(s.agents().count(), 3, "no fresh agent took it");
    assert!(
        notes[0].contains("later")
            && notes[0].contains("busy: ")
            && notes[0].contains("still has run"),
        "{notes:?}"
    );
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_run_at_the_depth_limit_cannot_schedule_a_deeper_delegation() {
    let w = World::new(Setup::new(SCRIPT)).await;
    set(&w, SettingChange::MaxDelegationDepth(1));
    finished(&w, "Start: sched-deep\nName: Dev", "sched-deep").await;
    let s = w.state();
    let dev = named(&s, "Dev")[0];
    let refused = last_call(&w, dev, "schedule");
    assert!(refused.refused, "{}", refused.output);
    assert!(
        refused
            .output
            .contains("refused by `max_delegation_depth`, which is 1"),
        "{}",
        refused.output
    );
    assert_eq!(
        s.jobs()
            .filter(|j| matches!(j.job.does, x100_core::job::ProjectJob::Delegate { .. }))
            .count(),
        0
    );
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_fired_delegation_past_max_open_children_is_refused_and_the_scheduler_told() {
    let w = World::new(Setup::new(SCRIPT)).await;
    set(&w, SettingChange::MaxOpenChildren(1));
    handled(&w, "Later-delegate: later\nName: Late").await;
    assert!(
        !last_call(&w, w.lead, "schedule").refused,
        "nothing is open yet"
    );
    handled(&w, "Start: hold-y\nName: Holder").await;
    w.clock_to(START + HOUR).await;
    let notes = told(&w, w.lead).await;
    w.settle().await;
    let s = w.state();
    assert!(task_titled(&s, "later").is_none(), "nothing delegated");
    assert!(named(&s, "Late").is_empty());
    assert!(
        notes[0].contains("later")
            && notes[0].contains("refused by `max_open_children`, which is 1"),
        "{notes:?}"
    );
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_reuse_in_the_turn_that_accepts_its_run_is_refused_while_a_reassigned_task_waits() {
    let w = World::new(Setup::new(SCRIPT)).await;
    handled(&w, "Start: window-work\nName: X").await;
    w.until("X's work waits for review", |s| {
        task_titled(s, "window-work")
            .and_then(|t| s.task(t))
            .is_some_and(|t| matches!(t.state, TaskState::InReview(..)))
    })
    .await;
    w.settle().await;
    let s = w.state();
    let (r1, t1, x) = (
        run_of(&s, "window-work"),
        task_titled(&s, "window-work").unwrap(),
        named(&s, "X")[0],
    );
    handled(
        &w,
        &format!("Window: now\nRun: {r1}\nAccept: {t1}\nAgent: {x}"),
    )
    .await;
    let reuse = last_call(&w, w.lead, "delegate");
    assert!(reuse.refused, "{}", reuse.output);
    let queued = task_titled(&w.state(), "queued-work").expect("the queued task");
    assert!(reuse.output.starts_with("busy: "), "{}", reuse.output);
    assert!(
        reuse.output.contains(&queued.to_string()),
        "the refusal names the queued task: {}",
        reuse.output
    );
    w.until("X does the queued task", |s| done(s, "queued-work"))
        .await;
    w.settle().await;
    let s = w.state();
    assert!(task_titled(&s, "window-reuse").is_none());
    let runs: Vec<_> = s.runs().filter(|r| r.run.agent == x).collect();
    assert_eq!(
        runs.len(),
        2,
        "X ran the reviewed work and the queued task, one at a time"
    );
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn reusing_a_run_that_was_already_continued_is_refused_naming_the_newer_run() {
    let w = World::new(Setup::new(SCRIPT)).await;
    finished(&w, "Start: first\nName: Dev", "first").await;
    let a = run_of(&w.state(), "first");
    finished(&w, &format!("Reuse: second\nRun: {a}"), "second").await;
    let b = run_of(&w.state(), "second");
    handled(&w, &format!("Reuse: third\nRun: {a}")).await;
    let refused = last_call(&w, w.lead, "delegate");
    assert!(refused.refused, "{}", refused.output);
    assert!(
        refused.output.contains(&format!(
            "run {a} cannot be reused, since it was continued by run {b}; reuse run {b}"
        )),
        "{}",
        refused.output
    );
    assert!(task_titled(&w.state(), "third").is_none());
    finished(&w, &format!("Reuse: fourth\nRun: {b}"), "fourth").await;
    let s = w.state();
    assert_eq!(s.run(run_of(&s, "fourth")).unwrap().run.continues, Some(b));
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_child_run_whose_session_window_passed_is_listed_as_gone() {
    let w = World::new(Setup::new(SCRIPT)).await;
    finished(&w, "Start: first\nName: Dev", "first").await;
    let s = w.state();
    let (lead, dev) = (lead_run(&s, w.lead), run_of(&s, "first"));
    handled(&w, &format!("List: {lead}")).await;
    assert_eq!(listed_session(&w, dev), "resumable", "inside its window");
    w.clock_to(START + 2 * HOUR).await;
    w.settle().await;
    handled(&w, &format!("List: {lead}")).await;
    assert_eq!(listed_session(&w, dev), "gone", "after its window passed");
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_reuse_resumes_on_its_sessions_model_where_a_fresh_delegate_takes_the_cheaper_one() {
    let w = two_models().await;
    finished(&w, "Dear: first\nName: Dev", "first").await;
    let a = run_of(&w.state(), "first");
    finished(&w, &format!("Reuse: second\nRun: {a}"), "second").await;
    finished(&w, "Start: third\nName: Eve", "third").await;
    let s = w.state();
    let (was, now, fresh) = (
        leases_of_run(&s, a),
        leases_of_run(&s, run_of(&s, "second")),
        leases_of_run(&s, run_of(&s, "third")),
    );
    assert_eq!(was[0].grant.model.0, "dear");
    assert_eq!(
        fresh[0].grant.model.0, "fake-one",
        "the router's own choice is the cheaper model"
    );
    assert_eq!(
        now[0].grant.model.0, "dear",
        "the reuse keeps its session's model"
    );
    assert_eq!(now[0].grant.why, LeaseStart::Resumed { from: was[0].lease });
    assert_eq!(now[0].session, was[0].session);
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_reuse_whose_model_is_no_longer_allowed_starts_fresh_and_says_why() {
    let w = two_models().await;
    finished(&w, "Dear: first\nName: Dev", "first").await;
    let a = run_of(&w.state(), "first");
    set(
        &w,
        SettingChange::Allow {
            harness: w.harnesses[1],
            allowed: false,
        },
    );
    finished(&w, &format!("Reuse: second\nRun: {a}"), "second").await;
    let s = w.state();
    let now = leases_of_run(&s, run_of(&s, "second"));
    assert_eq!(now[0].grant.model.0, "fake-one");
    assert!(
        matches!(now[0].grant.why, LeaseStart::Continued { from, .. } if from == a),
        "{:?}",
        now[0].grant.why
    );
    let pack = w.start_pack(now[0].lease).expect("the start pack");
    assert!(
        pack.contains("its session ran on dear, and this connection runs on fake-one"),
        "{pack}"
    );
    w.finish().await;
}
