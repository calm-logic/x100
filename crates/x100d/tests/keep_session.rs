mod common;

use std::time::{Duration, Instant};

use common::{DaemonProc, Env, WAIT, create_project};
use x100_client::Client;
use x100_core::action::{ActionState, Request};
use x100_core::comment::Target;
use x100_core::effort::Effort;
use x100_core::event::ProjectEvent;
use x100_core::fold::ProjectState;
use x100_core::id::{AgentId, ProjectId, TaskId};
use x100_core::message::{ChatPick, Route};
use x100_core::run::{BringUnder, ContextFill, Lease, LeaseEvent, OverShare, RunEvent};
use x100_core::task::{TaskEvent, TaskState};
use x100_core::thread::ItemBody as Item;
use x100_core::tool::ToolCall;
use x100_proto::{LogId, LogPage, Page, PostComment, ReadLog};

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
when = { start_pack_contains = "ROLE: Lead\n", input_contains = "\nScenario: KEEP" }
steps = [
  # Open the scenario task.
  { call = { form_team = { team_leads = [{ role = "Tech", charter = "Builds it.", effort = { min = "low", max = "high" }, budget = 5000000 }] } }, save = "team" },
  { call = { delegate = { to = { child = "{{team.Tech}}" }, task = { new = { title = "Build it", ask = "Build it.", attachments = [] } }, effort = "low" } }, save = "story" },
  { call = { wait = { task = "{{requested.task}}", progress = { note = "Waiting on Tech.", done = 10 } } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Lead\n", input_contains = "Report on: " }
repeat = true
steps = [
  { call = { post = { to = "lead", text = "HANDLED IN THE SAME TURN", attachments = [] } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Tech\n", input_contains = "A task for you: Build it" }
steps = [
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Built." } } },
]

# 2. The project lead's comment reaches Tech, busy, on its next tool result.
[[turn]]
when = { start_pack_contains = "ROLE: Lead\n", input_contains = "\nScenario: STEER" }
steps = [
  # Open the scenario task.
  { call = { form_team = { team_leads = [{ role = "Tech", charter = "Builds it.", effort = { min = "low", max = "high" }, budget = 5000000 }] } }, save = "team" },
  { call = { delegate = { to = { child = "{{team.Tech}}" }, task = { new = { title = "Steer me", ask = "Work.", attachments = [] } }, effort = "low" } }, save = "story" },
  { call = { wait = { task = "{{requested.task}}", progress = { note = "Waiting on Tech.", done = 10 } } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Lead\n", input_contains = "READY FOR A STEER" }
steps = [
  { call = { post = { to = "{{story.task}}", text = "STEER THIS WAY" } } },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "Steered Tech.", done = 20 } } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Tech\n", input_contains = "A task for you: Steer me" }
steps = [
  { call = { post = { to = "{{input:Task}}", text = "READY FOR A STEER" } } },
  { sleep_ms = 3000 },
  { call = { update_task = { task = "{{input:Task}}", progress = { note = "Working.", done = 50 } } } },
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Steered." } } },
]

# 2b. The project lead's direct message reaches Tech, busy, on its next tool result.
[[turn]]
when = { start_pack_contains = "ROLE: Lead\n", input_contains = "\nScenario: DIRECT" }
steps = [
  # Open the scenario task.
  { call = { form_team = { team_leads = [{ role = "Tech", charter = "Builds it.", effort = { min = "low", max = "high" }, budget = 5000000 }] } }, save = "team" },
  { call = { delegate = { to = { child = "{{team.Tech}}" }, task = { new = { title = "Message me", ask = "Work.", attachments = [] } }, effort = "low" } }, save = "story" },
  { call = { wait = { task = "{{requested.task}}", progress = { note = "Waiting on Tech.", done = 10 } } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Lead\n", input_contains = "READY FOR A MESSAGE" }
steps = [
  { call = { message = { to = { agent = "{{team.Tech}}" }, body = "MESSAGE THIS WAY", attachments = [] } } },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "Messaged Tech.", done = 20 } } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Tech\n", input_contains = "A task for you: Message me" }
steps = [
  { call = { post = { to = "{{input:Task}}", text = "READY FOR A MESSAGE" } } },
  { sleep_ms = 3000 },
  { call = { update_task = { task = "{{input:Task}}", progress = { note = "Working.", done = 50 } } } },
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Messaged." } } },
]

# 4. Tech's wait outlasts the bound, resumes, and takes the builder's comment.
[[turn]]
when = { start_pack_contains = "ROLE: Lead\n", input_contains = "\nScenario: BOUND" }
steps = [
  # Open the scenario task.
  { call = { form_team = { team_leads = [{ role = "Tech", charter = "Builds it.", effort = { min = "low", max = "high" }, budget = 5000000 }] } }, save = "team" },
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

# 5. The project lead hands its own task on and waits on its report in it.
[[turn]]
when = { start_pack_contains = "ROLE: Lead\n", input_contains = "\nScenario: HELD" }
steps = [
  # Open the scenario task.
  { call = { form_team = { team_leads = [{ role = "Tech", charter = "Builds it.", effort = { min = "low", max = "high" }, budget = 5000000 }] } }, save = "team" },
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
when = { start_pack_contains = "ROLE: Lead\n", input_contains = "\nScenario: IDLE" }
steps = [
  # Open the scenario task.
  { call = { form_team = { team_leads = [{ role = "Tech", charter = "Builds it.", effort = { min = "low", max = "high" }, budget = 5000000 }] } }, save = "team" },
  { call = { delegate = { to = { child = "{{team.Tech}}" }, task = { new = { title = "Idle about", ask = "Work.", attachments = [] } }, effort = "low" } }, save = "story" },
  { call = { wait = { task = "{{requested.task}}", progress = { note = "Waiting on Tech.", done = 10 } } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Tech\n", input_contains = "A task for you: Idle about" }
steps = [{ text = "Thinking about it." }]

# 7. The project lead's context passes half its window inside a held wait: the wait ends the turn, and
# the project lead compacts before the turn Tech's report brings.
[[turn]]
when = { start_pack_contains = "ROLE: Lead\n", input_contains = "\nScenario: FULL" }
steps = [
  # Open the scenario task.
  { call = { form_team = { team_leads = [{ role = "Tech", charter = "Builds it.", effort = { min = "low", max = "high" }, budget = 5000000 }] } }, save = "team" },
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

    async fn brief(&self, brief: &str) -> (ProjectId, AgentId) {
        self.brief_with(brief, None).await
    }

    async fn brief_with(&self, brief: &str, pick: Option<ChatPick>) -> (ProjectId, AgentId) {
        let project = create_project(&self.client, &self.env, "keep").await;
        let lead = self
            .client
            .project(project)
            .unwrap()
            .project()
            .unwrap()
            .lead;
        self.client
            .send_chat_with(project, format!("Scenario: {brief}"), vec![], None, pick)
            .await
            .unwrap();
        (project, lead)
    }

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
                    "timed out waiting until {what} ({e:?}); tasks={:?}; actions={:?}; agents={:?}; connections={:?}",
                    p.tasks()
                        .map(|t| (t.task.title.clone(), t.state.clone()))
                        .collect::<Vec<_>>(),
                    p.actions()
                        .map(|a| (a.action.id, a.state, a.error.clone()))
                        .collect::<Vec<_>>(),
                    p.agents()
                        .map(|a| (a.role.clone(), a.state.clone(), a.inbox.waiting().count()))
                        .collect::<Vec<_>>(),
                    p.leases()
                        .map(|d| (d.run.agent, d.state.clone()))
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

fn leases_of(events: &[ProjectEvent], agent: AgentId) -> Vec<Lease> {
    let mut runs = std::collections::BTreeSet::new();
    events
        .iter()
        .filter_map(|e| match e {
            ProjectEvent::RunOpened(r) if r.agent == agent => {
                runs.insert(r.id);
                None
            }
            ProjectEvent::Run {
                run,
                event: RunEvent::LeaseGranted { generation, .. },
            } if runs.contains(run) => Some(Lease {
                run: *run,
                generation: *generation,
            }),
            _ => None,
        })
        .collect()
}

fn count(events: &[ProjectEvent], lease: Lease, wanted: fn(&LeaseEvent) -> bool) -> usize {
    events
        .iter()
        .filter(|e| matches!(e, ProjectEvent::Lease { lease: d, event } if *d == lease && wanted(event)))
        .count()
}

fn given_kinds(events: &[ProjectEvent], lease: Lease) -> Vec<&'static str> {
    let given: Vec<x100_core::id::InboxItemId> = events
        .iter()
        .filter_map(|e| match e {
            ProjectEvent::Lease {
                lease: d,
                event: LeaseEvent::ItemsGiven { given, .. },
            } if *d == lease => Some(given.clone()),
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

fn agent_named(s: &ProjectState, role: &str) -> Option<AgentId> {
    s.agents().find(|a| a.role == role).map(|a| a.id)
}

fn task_titled(s: &ProjectState, title: &str) -> Option<TaskId> {
    s.tasks().find(|t| t.task.title == title).map(|t| t.task.id)
}

async fn tool_results(client: &Client, project: ProjectId, agent: AgentId) -> Vec<String> {
    x100_client::thread_view::read_agent_items(client, project, agent)
        .await
        .unwrap()
        .into_iter()
        .filter_map(|e| match e.body {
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
async fn a_report_reaching_a_waiting_lead_is_handled_in_the_same_turn() {
    let r = Rig::start().await;
    let (project, lead) = r.brief("KEEP").await;
    r.until(project, "the project lead handles Tech's report", |p| {
        p.messages()
            .any(|m| {
                m.message.route == Route::LeadToBuilder
                    && m.message.body == "HANDLED IN THE SAME TURN"
            })
            .then_some(())
    })
    .await;

    let log = events(&r.client, project).await;
    let project_lead = *leases_of(&log, lead)
        .last()
        .expect("the project lead has a connection");
    assert_eq!(
        count(&log, project_lead, |e| matches!(
            e,
            LeaseEvent::TurnStarted { .. }
        )),
        1,
        "the project lead's task ran in one turn"
    );
    assert_eq!(
        count(&log, project_lead, |e| matches!(
            e,
            LeaseEvent::ItemsGiven {
                via: x100_core::run::Via::Wait,
                ..
            }
        )),
        1,
        "the report was given to the turn that waited, as the answer to its wait"
    );
    assert_eq!(
        given_kinds(&log, project_lead),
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
    let log = events(&r.client, project).await;
    let lease = *leases_of(&log, tech).last().unwrap();
    assert_eq!(
        count(&log, lease, |e| matches!(e, LeaseEvent::TurnStarted { .. })),
        1,
        "the steer came inside the turn"
    );
    assert!(
        count(&log, lease, |e| matches!(
            e,
            LeaseEvent::ItemsGiven {
                via: x100_core::run::Via::Steer,
                ..
            }
        )) >= 1,
        "the log says the comment came as a steer"
    );
    assert!(
        given_kinds(&log, lease).contains(&"comment"),
        "{:?}",
        given_kinds(&log, lease)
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
    let lease = *leases_of(&log, tech).last().unwrap();
    assert_eq!(
        count(&log, lease, |e| matches!(e, LeaseEvent::TurnStarted { .. })),
        1,
        "the message came inside the turn"
    );
    assert!(
        count(&log, lease, |e| matches!(
            e,
            LeaseEvent::ItemsGiven {
                via: x100_core::run::Via::Steer,
                ..
            }
        )) >= 1,
        "the log says the message came as a steer"
    );
    assert!(
        given_kinds(&log, lease).contains(&"message"),
        "{:?}",
        given_kinds(&log, lease)
    );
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

    r.until(project, "Tech's turn ends at the bound", |p| {
        let d = p.agent(tech)?.leases.last().copied()?;
        (p.lease(d)?.state == x100_core::run::LeaseState::Warm).then_some(())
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
    let lease = *leases_of(&log, tech).last().unwrap();
    assert_eq!(
        count(&log, lease, |e| matches!(e, LeaseEvent::TurnStarted { .. })),
        2,
        "one turn waited twice and ended; the comment started the next on the same connection"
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
async fn a_lead_waits_in_a_task_it_handed_on_for_its_report() {
    let r = Rig::start().await;
    let (project, lead) = r.brief("HELD").await;
    r.until(project, "the project lead handles the report", |p| {
        p.messages()
            .any(|m| {
                m.message.route == Route::LeadToBuilder
                    && m.message.body == "HANDLED IN THE SAME TURN"
            })
            .then_some(())
    })
    .await;
    let state = r.client.project(project).unwrap();
    let waited = state.actions().find(|a| {
        a.action.agent == lead
            && matches!(
                &a.action.request,
                Request::Tool {
                    call: ToolCall::Wait { .. },
                    ..
                }
            )
    });
    let waited = waited.expect("the project lead called wait");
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
    r.until(project, "the task is reported failed", |p| {
        matches!(p.task(task).map(|t| &t.state), Some(TaskState::InReview(_, report, _)) if matches!(report.outcome, x100_core::task::Outcome::Failed(_)))
            .then_some(())
    })
    .await;
    drop(r.daemon);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_lead_past_half_its_window_in_a_held_wait_ends_the_turn_and_compacts_before_the_next() {
    let r = Rig::start().await;
    let high = ChatPick {
        model: None,
        effort: Some(Effort::High),
        fix_subagents: false,
    };
    let (project, lead) = r.brief_with("FULL", Some(high)).await;
    let task = r
        .until(project, "the task exists", |p| task_titled(p, "Fill me"))
        .await;
    r.until(
        project,
        "the project lead takes Tech's report in a turn of its own",
        |p| {
            let project_lead = p.agent(lead)?.leases.last().and_then(|d| p.lease(*d))?;
            (reported(p, task) && project_lead.turns >= 2).then_some(())
        },
    )
    .await;

    let log = events(&r.client, project).await;
    let leads = leases_of(&log, lead);
    assert_eq!(
        leads.len(),
        1,
        "the project lead keeps its connection, compacted"
    );
    let project_lead = leads[0];
    assert_eq!(
        count(&log, project_lead, |e| matches!(
            e,
            LeaseEvent::ItemsGiven { .. }
        )),
        0,
        "the report was not given to the held wait past the share"
    );
    let results = tool_results(&r.client, project, lead).await;
    assert!(
        results
            .iter()
            .any(|o| o.contains("Your context is past the share of its window")),
        "the held wait told the project lead to end its turn: {results:#?}"
    );
    let mine: Vec<&LeaseEvent> = log
        .iter()
        .filter_map(|e| match e {
            ProjectEvent::Lease { lease, event } if *lease == project_lead => Some(event),
            _ => None,
        })
        .collect();
    let at = mine
        .iter()
        .position(|e| matches!(e, LeaseEvent::OverShare(_)))
        .unwrap_or_else(|| panic!("the Log shows the forced compaction: {mine:?}"));
    assert_eq!(
        *mine[at],
        LeaseEvent::OverShare(OverShare {
            fill: ContextFill {
                used: 120_000,
                window: 200_000,
            },
            share: x100_core::money::Percent::new(50).unwrap(),
            then: BringUnder::Compact,
        })
    );
    assert_eq!(*mine[at - 1], LeaseEvent::TurnEnded, "{mine:?}");
    assert_eq!(*mine[at + 1], LeaseEvent::CompactionStarted, "{mine:?}");
    let next = mine[at..]
        .iter()
        .position(|e| matches!(e, LeaseEvent::TurnStarted { .. }))
        .map(|i| at + i)
        .expect("the project lead's next turn starts");
    assert!(
        mine[at..next].contains(&&LeaseEvent::Compacted),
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
            if leases_of(&log, tech)
                .iter()
                .any(|d| count(&log, *d, |e| matches!(e, LeaseEvent::TurnInterrupted)) > 0)
            {
                break log;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .expect("the cancelled task's running connection was interrupted");
    let close = log
        .iter()
        .position(
            |e| matches!(e,ProjectEvent::Task{task:t,event:TaskEvent::Cancelled{..}} if *t==task),
        )
        .unwrap();
    assert!(log[close..].iter().any(|e|matches!(e,ProjectEvent::Agent{agent,event:x100_core::agent::AgentEvent::Delivered{what:x100_core::inbox::InboxItem::Task{task:t},..}} if *agent==tech && *t==task)));
}
