//! Agents keep their session: on a harness that keeps a tool call open, `wait` is held, and what
//! reaches the agent answers it inside the same turn, with no new turn and no new start pack. A
//! comment from the agent's supervisor or the builder rides on its next tool result as a steer,
//! and a supervisor's comment with `stop` ends its running turn, which starts again with it.
//!
//! Each test is one brief the builder sends, and its word picks the script's entries.

mod common;

use std::time::{Duration, Instant};

use common::{DaemonProc, Env, WAIT, create_project};
use x100_client::Client;
use x100_core::action::{ActionState, Request};
use x100_core::comment::Target;
use x100_core::driver::{BringUnder, ContextFill, DriverEvent, OverShare};
use x100_core::event::ProjectEvent;
use x100_core::fold::ProjectState;
use x100_core::id::{AgentId, DriverId, ProjectId, TaskId};
use x100_core::effort::Effort;
use x100_core::message::{ChatPick, Route};
use x100_core::task::{Progress, TaskEvent, TaskState};
use x100_core::tool::ToolCall;
use x100_core::transcript::Item;
use x100_proto::{LogId, LogPage, Page, PostComment, ReadLog, ReadTranscript};

const OPEN_TASK: &str = r##"  { call = { write_spec = { spec = "brd", status = "draft", body = "Business requirements\n## Request\nKeep the session." } } },
  { call = { raise_task = { title = "{{input:Scenario}}", ask = "{{input:Scenario}}", attachments = [], serves = { spec = "brd", section = "Request" } } }, save = "requested" },
  { call = { start_task = { task = "{{requested.task}}" } } },"##;

const SCRIPT: &str = r##"
[harness]
name = "fake-anthropic"
supports = { holds_calls = true }

[[model]]
model = "fake-small"
context_window = 200000
efforts = ["low", "medium", "high"]
price = { input = 1.0, output = 5.0 }

[[turn]]
when = { start_pack_contains = "ROLE: Chief\n", input_contains = "\nScenario: KEEP" }
steps = [
  # Open the scenario task.
  { call = { form_team = { leads = [{ role = "Tech", charter = "Builds it.", effort = { min = "low", max = "high" }, budget = 5000000 }] } }, save = "team" },
  { call = { delegate = { to = { child = "{{team.Tech}}" }, task = { new = { title = "Build it", ask = "Build it.", attachments = [] } }, effort = "low" } }, save = "story" },
  { call = { wait = { task = "{{requested.task}}", progress = { note = "Waiting on Tech.", done = 10 } } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Chief\n", input_contains = "Report on: " }
repeat = true
steps = [
  { call = { message = { to = "builder", body = "HANDLED IN THE SAME TURN", attachments = [] } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Tech\n", input_contains = "A task for you: Build it" }
steps = [
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Built." } } },
]

# 2. The chief's comment reaches Tech, busy, on its next tool result.
[[turn]]
when = { start_pack_contains = "ROLE: Chief\n", input_contains = "\nScenario: STEER" }
steps = [
  # Open the scenario task.
  { call = { form_team = { leads = [{ role = "Tech", charter = "Builds it.", effort = { min = "low", max = "high" }, budget = 5000000 }] } }, save = "team" },
  { call = { delegate = { to = { child = "{{team.Tech}}" }, task = { new = { title = "Steer me", ask = "Work.", attachments = [] } }, effort = "low" } }, save = "story" },
  { call = { wait = { task = "{{requested.task}}", progress = { note = "Waiting on Tech.", done = 10 } } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Chief\n", input_contains = "READY FOR A STEER" }
steps = [
  { call = { comment = { on = "{{story.task}}", body = "STEER THIS WAY" } } },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "Steered Tech.", done = 20 } } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Tech\n", input_contains = "A task for you: Steer me" }
steps = [
  { call = { comment = { on = "{{input:Task}}", body = "READY FOR A STEER" } } },
  { sleep_ms = 3000 },
  { call = { update_task = { task = "{{input:Task}}", progress = { note = "Working.", done = 50 } } } },
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Steered." } } },
]

# 2b. The chief's direct message reaches Tech, busy, on its next tool result.
[[turn]]
when = { start_pack_contains = "ROLE: Chief\n", input_contains = "\nScenario: DIRECT" }
steps = [
  # Open the scenario task.
  { call = { form_team = { leads = [{ role = "Tech", charter = "Builds it.", effort = { min = "low", max = "high" }, budget = 5000000 }] } }, save = "team" },
  { call = { delegate = { to = { child = "{{team.Tech}}" }, task = { new = { title = "Message me", ask = "Work.", attachments = [] } }, effort = "low" } }, save = "story" },
  { call = { wait = { task = "{{requested.task}}", progress = { note = "Waiting on Tech.", done = 10 } } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Chief\n", input_contains = "READY FOR A MESSAGE" }
steps = [
  { call = { message = { to = { agent = "{{team.Tech}}" }, body = "MESSAGE THIS WAY", attachments = [] } } },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "Messaged Tech.", done = 20 } } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Tech\n", input_contains = "A task for you: Message me" }
steps = [
  { call = { comment = { on = "{{input:Task}}", body = "READY FOR A MESSAGE" } } },
  { sleep_ms = 3000 },
  { call = { update_task = { task = "{{input:Task}}", progress = { note = "Working.", done = 50 } } } },
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Messaged." } } },
]

# 3. The chief stops Tech's turn, and Tech's next turn starts with the comment.
[[turn]]
when = { start_pack_contains = "ROLE: Chief\n", input_contains = "\nScenario: STOP" }
steps = [
  # Open the scenario task.
  { call = { form_team = { leads = [{ role = "Tech", charter = "Builds it.", effort = { min = "low", max = "high" }, budget = 5000000 }] } }, save = "team" },
  { call = { delegate = { to = { child = "{{team.Tech}}" }, task = { new = { title = "Stop me", ask = "Work.", attachments = [] } }, effort = "low" } }, save = "story" },
  { call = { wait = { task = "{{requested.task}}", progress = { note = "Waiting on Tech.", done = 10 } } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Chief\n", input_contains = "READY TO BE STOPPED" }
steps = [
  { call = { comment = { on = "{{story.task}}", body = "STOP NOW", stop = true } } },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "Stopped Tech.", done = 20 } } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Tech\n", input_contains = "A task for you: Stop me" }
steps = [
  { call = { schedule = { when = { once = { at = 4102444800000 } }, does = { wake = { agent = "{{pack:Your id}}", note = "Later." } } } }, save = "later" },
  { call = { comment = { on = "{{input:Task}}", body = "READY TO BE STOPPED" } } },
  { call = { wait = { task = "{{input:Task}}", progress = { note = "Waiting.", done = 30 } } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Tech\n", input_contains = "STOP NOW" }
steps = [
  { call = { update_task = { task = "{{input:Current task}}", progress = { note = "RESTARTED AFTER STOP", done = 60 } } } },
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "Stopped and done." } } },
]

# 4. Tech's wait outlasts the bound, resumes, and takes the builder's comment.
[[turn]]
when = { start_pack_contains = "ROLE: Chief\n", input_contains = "\nScenario: BOUND" }
steps = [
  # Open the scenario task.
  { call = { form_team = { leads = [{ role = "Tech", charter = "Builds it.", effort = { min = "low", max = "high" }, budget = 5000000 }] } }, save = "team" },
  { call = { delegate = { to = { child = "{{team.Tech}}" }, task = { new = { title = "Bound me", ask = "Work.", attachments = [] } }, effort = "low" } }, save = "story" },
  { call = { wait = { task = "{{requested.task}}", progress = { note = "Waiting on Tech.", done = 10 } } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Tech\n", input_contains = "A task for you: Bound me" }
steps = [
  { call = { schedule = { when = { once = { at = 4102444800000 } }, does = { wake = { agent = "{{pack:Your id}}", note = "Later." } } } }, save = "later" },
  { call = { wait = { task = "{{input:Task}}", progress = { note = "First wait.", done = 30 } } } },
  { call = { wait = { task = "{{input:Task}}", progress = { note = "Second wait.", done = 30 } } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Tech\n", input_contains = "BUILDER SAYS GO" }
steps = [
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "Went." } } },
]

# 5. The chief hands its own task on and waits on its report in it.
[[turn]]
when = { start_pack_contains = "ROLE: Chief\n", input_contains = "\nScenario: HELD" }
steps = [
  # Open the scenario task.
  { call = { form_team = { leads = [{ role = "Tech", charter = "Builds it.", effort = { min = "low", max = "high" }, budget = 5000000 }] } }, save = "team" },
  { call = { delegate = { to = { child = "{{team.Tech}}" }, task = { held = "{{requested.task}}" }, effort = "low" } } },
  { call = { wait = { task = "{{requested.task}}", progress = { note = "Handed on to Tech.", done = 10 } } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Tech\n", input_contains = "A task for you: HELD" }
steps = [
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Held work done." } } },
]

# 6. A turn that neither reports nor waits is still nudged and, at the limit, fails its task.
[[turn]]
when = { start_pack_contains = "ROLE: Chief\n", input_contains = "\nScenario: IDLE" }
steps = [
  # Open the scenario task.
  { call = { form_team = { leads = [{ role = "Tech", charter = "Builds it.", effort = { min = "low", max = "high" }, budget = 5000000 }] } }, save = "team" },
  { call = { delegate = { to = { child = "{{team.Tech}}" }, task = { new = { title = "Idle about", ask = "Work.", attachments = [] } }, effort = "low" } }, save = "story" },
  { call = { wait = { task = "{{requested.task}}", progress = { note = "Waiting on Tech.", done = 10 } } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Tech\n", input_contains = "A task for you: Idle about" }
steps = [{ text = "Thinking about it." }]

# 7. The chief's context passes half its window inside a held wait: the wait ends the turn, and
# the chief compacts before the turn Tech's report brings.
[[turn]]
when = { start_pack_contains = "ROLE: Chief\n", input_contains = "\nScenario: FULL" }
steps = [
  # Open the scenario task.
  { call = { form_team = { leads = [{ role = "Tech", charter = "Builds it.", effort = { min = "low", max = "high" }, budget = 5000000 }] } }, save = "team" },
  { call = { delegate = { to = { child = "{{team.Tech}}" }, task = { new = { title = "Fill me", ask = "Work.", attachments = [] } }, effort = "low" } }, save = "story" },
  { context = 120000 },
  { call = { wait = { task = "{{requested.task}}", progress = { note = "Waiting on Tech.", done = 10 } } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Tech\n", input_contains = "A task for you: Fill me" }
steps = [
  { sleep_ms = 3000 },
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Filled." } } },
]

[[turn]]
repeat = true
steps = [{ text = "noted" }]
"##;

struct Rig {
    env: Env,
    daemon: DaemonProc,
    client: Client,
}

impl Rig {
    async fn start() -> Rig {
        Rig::with(Vec::new()).await
    }

    /// A daemon whose held `wait`s answer after `secs` instead of four minutes.
    async fn holding_for(secs: u64) -> Rig {
        Rig::with(vec!["--wait-hold-secs".into(), secs.to_string().into()]).await
    }

    async fn with(extra: Vec<std::ffi::OsString>) -> Rig {
        let env = Env::new();
        std::fs::write(
            env.scripts.join("fake.toml"),
            SCRIPT.replace("  # Open the scenario task.", OPEN_TASK),
        )
        .unwrap();
        let mut args = env.daemon_args(std::path::Path::new(env!(
            "CARGO_BIN_EXE_x100d-fake-harness"
        )));
        args.extend(extra);
        let daemon = DaemonProc::spawn(args);
        let client = env.client().await;
        Rig {
            env,
            daemon,
            client,
        }
    }

    /// A project whose builder sent `brief`, which the chief sets up and starts on.
    async fn brief(&self, brief: &str) -> (ProjectId, AgentId) {
        self.brief_with(brief, None).await
    }

    /// As [`Rig::brief`], with the builder's pick for the chief.
    async fn brief_with(&self, brief: &str, pick: Option<ChatPick>) -> (ProjectId, AgentId) {
        let project = create_project(&self.client, &self.env, "keep").await;
        let ceo = self.client.project(project).unwrap().project().unwrap().ceo;
        self.client
            .send_chat_with(project, format!("Scenario: {brief}"), vec![], None, pick)
            .await
            .unwrap();
        (project, ceo)
    }

    /// Waits until `f` holds of the project, saying what it waited for if it never does.
    async fn until<T>(
        &self,
        project: ProjectId,
        what: &str,
        f: impl Fn(&ProjectState) -> Option<T>,
    ) -> T {
        self.client
            .wait_for(WAIT, |s| f(s.projects.get(&project)?))
            .await
            .unwrap_or_else(|e| {
                let p = self.client.project(project).unwrap();
                panic!(
                    "timed out waiting until {what} ({e:?}); tasks={:?}; actions={:?}; agents={:?}; drivers={:?}",
                    p.tasks()
                        .map(|t| (t.task.title.clone(), t.state.clone()))
                        .collect::<Vec<_>>(),
                    p.actions()
                        .map(|a| (a.action.id, a.state, a.error.clone()))
                        .collect::<Vec<_>>(),
                    p.agents()
                        .map(|a| (a.role.clone(), a.state.clone(), a.inbox.waiting().count()))
                        .collect::<Vec<_>>(),
                    p.drivers()
                        .map(|d| (d.driver.agent, d.state.clone()))
                        .collect::<Vec<_>>(),
                )
            })
    }
}

async fn events(client: &Client, project: ProjectId) -> Vec<ProjectEvent> {
    let LogPage::Project { events } = client
        .request(ReadLog {
            log: LogId::Project(project),
            page: Page::OldestFirst {
                after: None,
                limit: 10_000,
            },
        })
        .await
        .unwrap()
    else {
        unreachable!()
    };
    events.into_iter().map(|e| e.event).collect()
}

/// The drivers of `agent`, in the log's order.
fn drivers_of(events: &[ProjectEvent], agent: AgentId) -> Vec<DriverId> {
    events
        .iter()
        .filter_map(|e| match e {
            ProjectEvent::DriverStarted(d) if d.agent == agent => Some(d.id),
            _ => None,
        })
        .collect()
}

fn count(events: &[ProjectEvent], driver: DriverId, wanted: fn(&DriverEvent) -> bool) -> usize {
    events
        .iter()
        .filter(|e| matches!(e, ProjectEvent::Driver { driver: d, event } if *d == driver && wanted(event)))
        .count()
}

/// The kind of each item given to `driver`'s running turns, from its `Delivered` event, in the
/// names the inbox's items take in the log: what a count of items handled inside a turn reads.
fn given_kinds(events: &[ProjectEvent], driver: DriverId) -> Vec<&'static str> {
    let given: Vec<x100_core::id::InboxItemId> = events
        .iter()
        .filter_map(|e| match e {
            ProjectEvent::Driver {
                driver: d,
                event: DriverEvent::ItemsGiven { given, .. },
            } if *d == driver => Some(given.clone()),
            _ => None,
        })
        .flatten()
        .collect();
    events
        .iter()
        .filter_map(|e| match e {
            ProjectEvent::Agent {
                event: x100_core::agent::AgentEvent::Delivered { item, what },
                ..
            } if given.contains(item) => Some(match what {
                x100_core::inbox::InboxItem::Report { .. } => "report",
                x100_core::inbox::InboxItem::Comment { .. } => "comment",
                x100_core::inbox::InboxItem::Message { .. } => "message",
                x100_core::inbox::InboxItem::Task { .. } => "task",
                _ => "other",
            }),
            _ => None,
        })
        .collect()
}

/// The agent whose role is `role`.
fn agent_named(s: &ProjectState, role: &str) -> Option<AgentId> {
    s.agents().find(|a| a.role == role).map(|a| a.id)
}

/// The task titled `title`.
fn task_titled(s: &ProjectState, title: &str) -> Option<TaskId> {
    s.tasks().find(|t| t.task.title == title).map(|t| t.task.id)
}

/// The tool results in `agent`'s transcript.
async fn tool_results(client: &Client, project: ProjectId, agent: AgentId) -> Vec<String> {
    client
        .request(ReadTranscript {
            project,
            agent,
            after: None,
            limit: 10_000,
        })
        .await
        .unwrap()
        .entries
        .into_iter()
        .filter_map(|e| match e.entry.item {
            Item::ToolResult { output, .. } => Some(output),
            _ => None,
        })
        .collect()
}

fn reported(s: &ProjectState, task: TaskId) -> bool {
    matches!(
        s.task(task).map(|t| &t.state),
        Some(TaskState::InReview(..) | TaskState::Done(..))
    )
}

#[tokio::test(flavor = "multi_thread")]
async fn a_report_reaching_a_waiting_chief_is_handled_in_the_same_turn() {
    let r = Rig::start().await;
    let (project, ceo) = r.brief("KEEP").await;
    r.until(project, "the chief handles Tech's report", |p| {
        p.messages()
            .any(|m| {
                m.message.route == Route::CeoToBuilder
                    && m.message.body == "HANDLED IN THE SAME TURN"
            })
            .then_some(())
    })
    .await;

    let log = events(&r.client, project).await;
    // The chief's driver in the worktree took its task, waited, and was given Tech's report as the
    // answer to its wait: one turn. Tech's report went through while the chief's call was held,
    // so nothing was locked across the wait.
    let chief = *drivers_of(&log, ceo)
        .last()
        .expect("the chief has a driver");
    assert_eq!(
        count(&log, chief, |e| matches!(
            e,
            DriverEvent::TurnStarted { .. }
        )),
        1,
        "the chief's task ran in one turn"
    );
    assert_eq!(
        count(&log, chief, |e| matches!(
            e,
            DriverEvent::ItemsGiven {
                via: x100_core::driver::Via::Wait,
                ..
            }
        )),
        1,
        "the report was given to the turn that waited, as the answer to its wait"
    );
    assert_eq!(
        given_kinds(&log, chief),
        ["report"],
        "the log says what was given, as for a turn's first items"
    );
    drop(r.daemon);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_supervisors_comment_reaches_a_busy_worker_on_its_next_tool_result_as_a_steer() {
    let r = Rig::start().await;
    let (project, _) = r.brief("STEER").await;
    let tech = r
        .until(project, "Tech exists", |p| agent_named(p, "Tech"))
        .await;
    let task = r
        .until(project, "the task exists", |p| task_titled(p, "Steer me"))
        .await;
    r.until(project, "Tech reports", |p| reported(p, task).then_some(()))
        .await;

    let results = tool_results(&r.client, project, tech).await;
    let steered = results
        .iter()
        .find(|o| o.contains("STEER (act on this now):"))
        .unwrap_or_else(|| panic!("no tool result carried a steer: {results:#?}"));
    assert!(steered.contains("STEER THIS WAY"), "{steered}");
    // On the update that followed the chief's comment, inside the turn that took the task.
    let log = events(&r.client, project).await;
    let driver = *drivers_of(&log, tech).last().unwrap();
    assert_eq!(
        count(&log, driver, |e| matches!(
            e,
            DriverEvent::TurnStarted { .. }
        )),
        1,
        "the steer came inside the turn"
    );
    assert!(
        count(&log, driver, |e| matches!(
            e,
            DriverEvent::ItemsGiven {
                via: x100_core::driver::Via::Steer,
                ..
            }
        )) >= 1,
        "the log says the comment came as a steer"
    );
    assert!(
        given_kinds(&log, driver).contains(&"comment"),
        "{:?}",
        given_kinds(&log, driver)
    );
    drop(r.daemon);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_managers_direct_message_reaches_a_busy_worker_on_its_next_tool_result_as_a_steer() {
    let r = Rig::start().await;
    let (project, _) = r.brief("DIRECT").await;
    let tech = r
        .until(project, "Tech exists", |p| agent_named(p, "Tech"))
        .await;
    let task = r
        .until(project, "the task exists", |p| task_titled(p, "Message me"))
        .await;
    r.until(project, "Tech reports", |p| reported(p, task).then_some(()))
        .await;

    let results = tool_results(&r.client, project, tech).await;
    let steered = results
        .iter()
        .find(|o| o.contains("STEER (act on this now):") && o.contains("MESSAGE THIS WAY"))
        .unwrap_or_else(|| panic!("no tool result carried the message: {results:#?}"));
    assert!(steered.contains("MESSAGE THIS WAY"), "{steered}");
    let log = events(&r.client, project).await;
    let driver = *drivers_of(&log, tech).last().unwrap();
    assert_eq!(
        count(&log, driver, |e| matches!(
            e,
            DriverEvent::TurnStarted { .. }
        )),
        1,
        "the message came inside the turn"
    );
    assert!(
        count(&log, driver, |e| matches!(
            e,
            DriverEvent::ItemsGiven {
                via: x100_core::driver::Via::Steer,
                ..
            }
        )) >= 1,
        "the log says the message came as a steer"
    );
    assert!(
        given_kinds(&log, driver).contains(&"message"),
        "{:?}",
        given_kinds(&log, driver)
    );
    drop(r.daemon);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_supervisors_stop_ends_the_turn_and_the_comment_starts_the_next() {
    let r = Rig::start().await;
    let (project, _) = r.brief("STOP").await;
    let tech = r
        .until(project, "Tech exists", |p| agent_named(p, "Tech"))
        .await;
    let task = r
        .until(project, "the task exists", |p| task_titled(p, "Stop me"))
        .await;
    r.until(project, "Tech reports after its stop", |p| {
        reported(p, task).then_some(())
    })
    .await;

    let log = events(&r.client, project).await;
    let drivers = drivers_of(&log, tech);
    assert_eq!(drivers.len(), 1, "the stop kept Tech's driver");
    let driver = drivers[0];
    assert_eq!(
        count(&log, driver, |e| matches!(e, DriverEvent::TurnInterrupted)),
        1,
        "the turn was stopped"
    );
    assert_eq!(
        count(&log, driver, |e| matches!(
            e,
            DriverEvent::TurnStarted { .. }
        )),
        2,
        "the comment started the next turn"
    );
    let restarted = log.iter().any(|e| {
        matches!(e, ProjectEvent::Task { task: t, event: TaskEvent::ProgressNoted(Progress { note, .. }) }
            if *t == task && note == "RESTARTED AFTER STOP")
    });
    assert!(restarted, "the next turn played the stop's comment");
    drop(r.daemon);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_wait_past_the_bound_says_nothing_yet_and_the_next_wait_resumes_it() {
    let r = Rig::holding_for(2).await;
    let (project, _) = r.brief("BOUND").await;
    let tech = r
        .until(project, "Tech exists", |p| agent_named(p, "Tech"))
        .await;
    let task = r
        .until(project, "the task exists", |p| task_titled(p, "Bound me"))
        .await;

    // Past the bound: the held call says nothing came, and Tech's `wait` again resumes it.
    let until = Instant::now() + WAIT;
    loop {
        let results = tool_results(&r.client, project, tech).await;
        if results.iter().any(|o| o.contains("\"resumed\":true")) {
            assert!(
                results
                    .iter()
                    .any(|o| o.contains("Nothing has reached your inbox yet")),
                "{results:#?}"
            );
            break;
        }
        assert!(
            Instant::now() < until,
            "Tech's wait never answered: {results:#?}"
        );
        tokio::time::sleep(Duration::from_millis(200)).await;
    }

    // Nothing came in its second hold either, so the turn ended with its wait open; what the
    // builder says then starts the next turn, as after any turn that waited.
    r.until(project, "Tech's turn ends at the bound", |p| {
        let d = p.agent(tech)?.drivers.last().copied()?;
        (p.driver(d)?.state == x100_core::driver::DriverState::Warm).then_some(())
    })
    .await;
    r.client
        .request(PostComment {
            project,
            on: Target::Task(task),
            body: "BUILDER SAYS GO".into(),
            in_reply_to: None,
            at: None,
            evidence: Vec::new(),
        })
        .await
        .expect("the comment is taken");
    r.until(project, "Tech reports", |p| reported(p, task).then_some(()))
        .await;
    let log = events(&r.client, project).await;
    let driver = *drivers_of(&log, tech).last().unwrap();
    assert_eq!(
        count(&log, driver, |e| matches!(
            e,
            DriverEvent::TurnStarted { .. }
        )),
        2,
        "one turn waited twice and ended; the comment started the next on the same driver"
    );
    let opened = log
        .iter()
        .filter(|e| {
            matches!(e, ProjectEvent::Agent { agent, event: x100_core::agent::AgentEvent::WaitOpened(_) } if *agent == tech)
        })
        .count();
    assert_eq!(opened, 1, "the second wait resumed the first, opening none");
    drop(r.daemon);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_chief_waits_in_a_task_it_handed_on_for_its_report() {
    let r = Rig::start().await;
    let (project, ceo) = r.brief("HELD").await;
    r.until(project, "the chief handles the report", |p| {
        p.messages()
            .any(|m| {
                m.message.route == Route::CeoToBuilder
                    && m.message.body == "HANDLED IN THE SAME TURN"
            })
            .then_some(())
    })
    .await;
    let state = r.client.project(project).unwrap();
    let waited = state.actions().find(|a| {
        a.action.agent == ceo
            && matches!(
                &a.action.request,
                Request::Tool {
                    call: ToolCall::Wait { .. },
                    ..
                }
            )
    });
    let waited = waited.expect("the chief called wait");
    assert_eq!(
        waited.state,
        ActionState::CarriedOut,
        "the wait in a task handed on was taken: {:?}",
        waited.error
    );
    drop(r.daemon);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_turn_that_neither_reports_nor_waits_still_fails_its_task() {
    let r = Rig::start().await;
    let (project, _) = r.brief("IDLE").await;
    let task = r
        .until(project, "the task exists", |p| task_titled(p, "Idle about"))
        .await;
    // `create_project` sets the limit to one turn without progress.
    r.until(project, "the task is reported failed", |p| {
        matches!(p.task(task).map(|t| &t.state), Some(TaskState::InReview(_, report, _)) if matches!(report.outcome, x100_core::task::Outcome::Failed(_)))
            .then_some(())
    })
    .await;
    drop(r.daemon);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_chief_past_half_its_window_in_a_held_wait_ends_the_turn_and_compacts_before_the_next() {
    let r = Rig::start().await;
    // The chief takes the builder's task at high effort, and a driver at another effort is
    // replaced when it does. The pick starts it at that effort, so the one driver that takes the
    // brief is the one that compacts.
    let high = ChatPick {
        model: None,
        effort: Some(Effort::High),
        fix_subagents: false,
    };
    let (project, ceo) = r.brief_with("FULL", Some(high)).await;
    let task = r
        .until(project, "the task exists", |p| task_titled(p, "Fill me"))
        .await;
    r.until(
        project,
        "the chief takes Tech's report in a turn of its own",
        |p| {
            let chief = p.agent(ceo)?.drivers.last().and_then(|d| p.driver(*d))?;
            (reported(p, task) && chief.turns >= 2).then_some(())
        },
    )
    .await;

    let log = events(&r.client, project).await;
    let chiefs = drivers_of(&log, ceo);
    assert_eq!(chiefs.len(), 1, "the chief keeps its driver, compacted");
    let chief = chiefs[0];
    assert_eq!(
        count(&log, chief, |e| matches!(e, DriverEvent::ItemsGiven { .. })),
        0,
        "the report was not given to the held wait past the share"
    );
    let results = tool_results(&r.client, project, ceo).await;
    assert!(
        results
            .iter()
            .any(|o| o.contains("Your context is past the share of its window")),
        "the held wait told the chief to end its turn: {results:#?}"
    );
    let mine: Vec<&DriverEvent> = log
        .iter()
        .filter_map(|e| match e {
            ProjectEvent::Driver { driver, event } if *driver == chief => Some(event),
            _ => None,
        })
        .collect();
    let at = mine
        .iter()
        .position(|e| matches!(e, DriverEvent::OverShare(_)))
        .unwrap_or_else(|| panic!("the Log shows the forced compaction: {mine:?}"));
    assert_eq!(
        *mine[at],
        DriverEvent::OverShare(OverShare {
            fill: ContextFill {
                used: 120_000,
                window: 200_000,
            },
            share: x100_core::money::Percent::new(50).unwrap(),
            then: BringUnder::Compact,
        })
    );
    assert_eq!(*mine[at - 1], DriverEvent::TurnEnded, "{mine:?}");
    assert_eq!(*mine[at + 1], DriverEvent::CompactionStarted, "{mine:?}");
    let next = mine[at..]
        .iter()
        .position(|e| matches!(e, DriverEvent::TurnStarted { .. }))
        .map(|i| at + i)
        .expect("the chief's next turn starts");
    assert!(
        mine[at..next].contains(&&DriverEvent::Compacted),
        "compacted before the next turn: {mine:?}"
    );
    drop(r.daemon);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_paused_held_wait_keeps_the_builder_edit_until_resumed() {
    let r = Rig::holding_for(60).await;
    let (project, _) = r.brief("BOUND").await;
    let (tech, task) = r
        .until(project, "Tech is in its first wait", |s| {
            let tech = agent_named(s, "Tech")?;
            let task = task_titled(s, "Bound me")?;
            (!s.agent(tech)?.waits.is_empty()).then_some((tech, task))
        })
        .await;
    r.client
        .request(x100_proto::PauseProject { project })
        .await
        .unwrap();
    let rows = r
        .client
        .request(x100_proto::UpdateTasks {
            project,
            items: vec![serde_json::json!({"task":task,"ask":"New instructions"})],
        })
        .await
        .unwrap();
    assert!(matches!(rows[..], [x100_proto::TaskEditResult::Applied(_)]));
    let item=r.until(project,"worker notice is queued",|s|s.agent(tech)?.items.iter().find_map(|(id,what)|matches!(what,x100_core::inbox::InboxItem::Comment{on:Target::Task(t),..} if *t==task).then_some(*id))).await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    let state = r
        .client
        .request(x100_proto::GetProject { project })
        .await
        .unwrap();
    assert!(
        state
            .agent(tech)
            .unwrap()
            .inbox
            .waiting()
            .any(|i| i == item)
    );
    assert!(!state.agent(tech).unwrap().waits.is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_builder_cancel_interrupts_the_worker_and_cascades_its_planned_children() {
    use x100_proto::{CreateTasks, TaskEditResult, UpdateTasks};
    let r = Rig::start().await;
    let (project, _) = r.brief("BOUND").await;
    let (tech, task) = r
        .until(project, "Tech waits on its assigned task", |s| {
            let tech = agent_named(s, "Tech")?;
            let task = task_titled(s, "Bound me")?;
            (!s.agent(tech)?.waits.is_empty()).then_some((tech, task))
        })
        .await;
    let parent = r
        .client
        .project(project)
        .unwrap()
        .task(task)
        .unwrap()
        .task
        .parent
        .unwrap();
    let close = |task| UpdateTasks {
        project,
        items: vec![
            serde_json::json!({"task":task,"state":"cancel","reason":"Requirements changed"}),
        ],
    };
    let result = r.client.request(close(parent)).await.unwrap();
    assert!(
        matches!(&result[..],[TaskEditResult::Refused{reason,..}] if reason.contains("cancel it first")),
        "{result:?}"
    );
    let result = r
        .client
        .request(CreateTasks {
            project,
            items: vec![
                serde_json::json!({"request_id":"child","title":"Planned follow-up","parent":task}),
            ],
        })
        .await
        .unwrap();
    let [TaskEditResult::Applied(child)] = &result[..] else {
        panic!("child creation: {result:?}")
    };
    let result = r.client.request(close(task)).await.unwrap();
    assert!(
        matches!(result[..], [TaskEditResult::Applied(_)]),
        "{result:?}"
    );
    let state = r
        .client
        .request(x100_proto::GetProject { project })
        .await
        .unwrap();
    assert!(state.task(child.task).unwrap().state.is_finished());
    let log = tokio::time::timeout(WAIT, async {
        loop {
            let log = events(&r.client, project).await;
            if drivers_of(&log, tech)
                .iter()
                .any(|d| count(&log, *d, |e| matches!(e, DriverEvent::TurnInterrupted)) > 0)
            {
                break log;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .expect("the cancelled task's running driver was interrupted");
    let close = log
        .iter()
        .position(
            |e| matches!(e,ProjectEvent::Task{task:t,event:TaskEvent::Cancelled{..}} if *t==task),
        )
        .unwrap();
    assert!(log[close..].iter().any(|e|matches!(e,ProjectEvent::Agent{agent,event:x100_core::agent::AgentEvent::Delivered{what:x100_core::inbox::InboxItem::Task{task:t},..}} if *agent==tech && *t==task)));
}
