//! End-to-end daemon tests for Jev (and decision-model) daemon addins:
//!
//! 1. Per-turn effort routing (`OneOffPurpose::RouteTurn`) routes a cold follow-up turn to the
//!    effort chosen by Jev (clamped to the agent's range).
//! 2. Worker comment wake suppression (`OneOffPurpose::TriageComment`) records FYI-only comments
//!    without waking the recipient, while actionable comments still wake.
//! 3. Merge-check failure flake triage (`OneOffPurpose::TriageFailure`) auto-retries a transient
//!    flake once inside `check.rs` and lands the merge cleanly without waking any coding agent.
//! 4. `classify_batch` (`OneOffPurpose::ClassifyBatch`) classifies multiple text items in parallel
//!    through Jev and returns ordered choices and confidences.

mod common;
mod standin;

use std::path::Path;
use std::time::{Duration, Instant};

use common::{DaemonProc, Env, WAIT, create_project, until};
use standin::{Says, StandIn};
use x100_client::Client;
use x100_core::action::AskMeAbout;
use x100_core::decision::DecisionProvider;
use x100_core::effort::{Effort, EffortRange};
use x100_core::event::ProjectEvent;
use x100_core::harness::OneOffPurpose;
use x100_core::id::{AgentId, ProjectId};
use x100_core::project::SettingChange;
use x100_core::review::{CheckCommand, CheckGates, MergeReview};
use x100_core::task::TaskState;
use x100_core::transcript::Item;
use x100_proto::{
    ChangeProjectSetting, LogId, LogPage, Page, ReadLog, ReadTranscript, SetEffortRange,
};

const KEY: &str = "jev-triage-test-key-4f9e2b1a8c0d";

const SCRIPT: &str = r##"
[harness]
name = "fake-anthropic"

[[model]]
model = "fake-fast"
tier = "small"
context_window = 200000
efforts = ["low", "medium"]
price = { input = 0.1, output = 0.5 }

[[model]]
model = "fake-mid"
tier = "mid"
context_window = 200000
efforts = ["low", "medium", "high"]
price = { input = 2.0, output = 10.0 }

[[turn]]
when = { input_contains = "BATCH" }
repeat = true
steps = [
  { call = { classify_batch = { question = "Which subsystem owns this log?", options = [{ name = "auth", description = "Authentication and tokens" }, { name = "db", description = "Database and SQL" }], items = ["JWT expired", "Login token invalid", "Session cookie rejected"] } }, save = "batch" },
  { call = { message = { to = "builder", body = "batch={{batch}}", attachments = [] } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Chief\n", input_contains = "COMMENT TEST" }
steps = [{ call = { write_spec = { spec = "brd", status = "draft", body = "Business requirements\n## Request\nTriage test." } } },
  { call = { raise_task = { title = "COMMENT TEST", ask = "COMMENT TEST", attachments = [], serves = { spec = "brd", section = "Request" } } }, save = "requested" },
  { call = { start_task = { task = "{{requested.task}}" } } },
  { call = { form_team = { leads = [{ role = "Tech", charter = "Leads tech.", effort = { min = "low", max = "high" }, budget = 5000000 }] } }, save = "team" },
  { call = { delegate = { to = { child = "{{team.Tech}}" }, task = { new = { title = "Build feature", ask = "Build it.", attachments = [] } }, effort = "low" } }, save = "story" },
  { call = { wait = { task = "{{requested.task}}", progress = { note = "Waiting on Tech.", done = 10 } } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Tech\n", input_contains = "A task for you: Build feature" }
steps = [
  { call = { delegate = { to = { new_worker = { role = "Worker", charter = "Does work." } }, task = { new = { title = "Subtask", ask = "Post an FYI comment.", attachments = [] } }, effort = "low" } }, save = "sub" },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "Waiting on Worker.", done = 20 } } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Worker\n", input_contains = "A task for you: Subtask" }
steps = [
  { call = { comment = { on = "{{input:Task}}", body = "Thanks, got it!" } } },
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Done subtask." } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Chief\n", input_contains = "FLAKE TEST" }
steps = [{ call = { write_spec = { spec = "brd", status = "draft", body = "Business requirements\n## Request\nFlake test." } } },
  { call = { raise_task = { title = "FLAKE TEST", ask = "FLAKE TEST", attachments = [], serves = { spec = "brd", section = "Request" } } }, save = "requested" },
  { call = { start_task = { task = "{{requested.task}}" } } },
  { call = { form_team = { leads = [{ role = "Tech", charter = "Builds it.", effort = { min = "low", max = "high" }, budget = 5000000 }] } }, save = "team" },
  { call = { delegate = { to = { child = "{{team.Tech}}" }, task = { new = { title = "Flaky task", ask = "Edit file.", attachments = [] } }, effort = "low" } }, save = "story" },
  { call = { wait = { task = "{{requested.task}}", progress = { note = "Waiting on Tech.", done = 10 } } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Tech\n", input_contains = "A task for you: Flaky task" }
steps = [
  { write = "app.txt", content = "ok\n" },
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "Done flaky work." } } },
]

# The chief's accept lands Tech's work on main once its check passes; it reports when told so.
[[turn]]
when = { input_contains = "It landed on main." }
steps = [
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "Merged flaky work.", coverage = [{ spec = "BRD: Request", requirement = "Merge the change", met = true, how = "The check passed on retry and the change landed." }] } } },
]

[[turn]]
when = { input_contains = "Done flaky work." }
steps = [
  { call = { review = { task = "{{input:Report on}}", verdict = "accept" } } },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "Tech's work lands.", done = 80 } } } },
]

[[turn]]
when = { input_contains = "A message from the builder." }
repeat = true
steps = [
  { call = { message = { to = "builder", body = "ok", attachments = [], in_reply_to = "{{input:Message}}" } } },
]

[[turn]]
repeat = true
steps = [{ text = "noted" }]
"##;

struct Rig {
    env: Env,
    standin: StandIn,
    daemon: DaemonProc,
    client: Client,
}

impl Rig {
    async fn start() -> Rig {
        let env = Env::new();
        std::fs::write(env.scripts.join("fake.toml"), SCRIPT).unwrap();
        let standin = StandIn::start(env.dir.path()).await;
        let mut args = env.daemon_args(Path::new(env!("CARGO_BIN_EXE_x100d-fake-harness")));
        args.extend(["--fake-clock".into(), "1794000000000".into()]);
        let resolve: Vec<String> = DecisionProvider::ALL
            .iter()
            .map(|p| format!("{}=127.0.0.1:{}", p.host(), standin.port))
            .collect();
        let daemon = DaemonProc::spawn_adding(
            args,
            &[
                (x100d::PROXY_RESOLVE_ENV, resolve.join(",")),
                (
                    x100d::PROXY_UPSTREAM_CA_ENV,
                    standin.ca.display().to_string(),
                ),
            ],
        );
        let client = env.client().await;
        common::uncontained_if_no_sandbox(&client).await;
        client
            .connect_decision_model(DecisionProvider::Jev, KEY)
            .await
            .expect("connect Jev");
        Rig {
            env,
            standin,
            daemon,
            client,
        }
    }
}

async fn project_events(client: &Client, project: ProjectId) -> Vec<ProjectEvent> {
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

async fn saw_in_transcript(
    client: &Client,
    project: ProjectId,
    agent: AgentId,
    needle: &str,
) -> String {
    let hung = Instant::now() + common::HUNG;
    loop {
        // Looked at before the transcript: a turn writes its entries before it ends.
        let working = common::working(&common::caught_up(client, project).await);
        let entries = client
            .request(ReadTranscript {
                project,
                agent,
                after: None,
                limit: 10_000,
            })
            .await
            .unwrap()
            .entries;
        if let Some(hit) = entries.into_iter().find_map(|e| match e.entry.item {
            Item::Text { text } if text.contains(needle) => Some(text),
            Item::ToolResult { output, .. } if output.contains(needle) => Some(output),
            _ => None,
        }) {
            return hit;
        }
        assert!(working, "nothing is left working, and never saw {needle:?}");
        assert!(Instant::now() < hung, "hung: never saw {needle:?}");
        tokio::time::sleep(Duration::from_millis(40)).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn jev_routes_follow_up_turn_effort_and_runs_classify_batch() {
    let mut r = Rig::start().await;
    let project = create_project(&r.client, &r.env, "jev-route").await;
    let ceo = r.client.project(project).unwrap().project().unwrap().ceo;

    // 1. Widen the chief's effort range so `route_turn` has a real choice between Low and High.
    r.client
        .request(SetEffortRange {
            project,
            agent: ceo,
            range: EffortRange::new(Effort::Low, Effort::High).unwrap(),
        })
        .await
        .unwrap();

    // First message gets rated by R5 (leaves chief's range alone since builder set it above).
    r.standin.rate(Says::Rating {
        difficulty: "medium",
        confidence: 0.9,
    });
    r.client
        .send_chat(project, "hello", vec![], None)
        .await
        .unwrap();
    until(&r.client, project, "the chief says ok", |p| {
        p.messages().any(|m| m.message.body == "ok").then_some(())
    })
    .await;
    // The message comes mid-turn. A daemon stopped before the turn ends gives its items to a new
    // driver as it starts again, which is then warm for the next message, so no route is asked.
    until(&r.client, project, "the turn that said ok ends", |p| {
        (!common::working(p)).then_some(())
    })
    .await;

    // Restart so the next turn is cold (triggers `triage::route_turn`).
    r.daemon.terminate();
    let mut args = r
        .env
        .daemon_args(Path::new(env!("CARGO_BIN_EXE_x100d-fake-harness")));
    args.extend(["--fake-clock".into(), "1794000000000".into()]);
    let resolve: Vec<String> = DecisionProvider::ALL
        .iter()
        .map(|p| format!("{}=127.0.0.1:{}", p.host(), r.standin.port))
        .collect();
    r.daemon = DaemonProc::spawn_adding(
        args,
        &[
            (x100d::PROXY_RESOLVE_ENV, resolve.join(",")),
            (
                x100d::PROXY_UPSTREAM_CA_ENV,
                r.standin.ca.display().to_string(),
            ),
        ],
    );
    r.client = r.env.client().await;

    // Tell Jev to route this follow-up turn to High effort (upgrading from the default Low).
    let before_drivers = r
        .client
        .project(project)
        .unwrap()
        .drivers()
        .filter(|d| d.driver.agent == ceo)
        .count();
    r.standin.set_triage(Says::TurnRoute {
        effort: "high",
        intent: "new_work",
        confidence: 0.95,
    });
    r.client
        .send_chat(
            project,
            "design a distributed consensus protocol",
            vec![],
            None,
        )
        .await
        .unwrap();
    until(&r.client, project, "a High driver for the chief", |p| {
        let ceo_drivers: Vec<_> = p.drivers().filter(|d| d.driver.agent == ceo).collect();
        (ceo_drivers.len() > before_drivers
            && ceo_drivers.iter().any(|d| d.driver.effort == Effort::High))
        .then_some(())
    })
    .await;
    let events = project_events(&r.client, project).await;
    assert!(
        events.iter().any(|e| matches!(
            e,
            ProjectEvent::OneOffCalled(c) if c.purpose == OneOffPurpose::RouteTurn { agent: ceo }
        )),
        "expected OneOffPurpose::RouteTurn in project log"
    );

    // 2. Now call `classify_batch` through the warm driver (3 items classified in parallel via Jev).
    r.standin.set_triage(Says::BatchChoice {
        choice: "auth",
        confidence: 0.94,
    });
    r.client
        .send_chat(project, "BATCH", vec![], None)
        .await
        .unwrap();
    let out = saw_in_transcript(&r.client, project, ceo, "\"choice\":\"auth\"").await;
    assert!(
        out.contains("\"index\":0") && out.contains("\"index\":2"),
        "{out}"
    );
    let events = project_events(&r.client, project).await;
    let batch_calls = events
        .iter()
        .filter(|e| {
            matches!(
                e,
                ProjectEvent::OneOffCalled(c) if c.purpose == OneOffPurpose::ClassifyBatch { agent: ceo }
            )
        })
        .count();
    assert_eq!(batch_calls, 3, "3 parallel Jev calls recorded");
    r.daemon.terminate();
}

#[tokio::test(flavor = "multi_thread")]
async fn jev_suppresses_fyi_worker_comment_wake() {
    let mut r = Rig::start().await;
    let project = create_project(&r.client, &r.env, "jev-comment").await;
    r.client
        .request(ChangeProjectSetting {
            project,
            change: SettingChange::AskMeAbout(AskMeAbout::Nothing),
        })
        .await
        .unwrap();

    // Jev classifies worker's "Thanks, got it!" as fyi_only with high confidence.
    r.standin.set_triage(Says::CommentWake {
        wake: "fyi_only",
        confidence: 0.92,
    });
    r.client
        .send_chat(project, "COMMENT TEST", vec![], None)
        .await
        .unwrap();

    // Wait until Worker's comment is recorded in the project log.
    r.client
        .wait_for(WAIT, |s| {
            let p = s.projects.get(&project)?;
            p.tasks()
                .flat_map(|t| t.thread.iter().filter_map(|e| e.comment()))
                .any(|c| c.body == "Thanks, got it!")
                .then_some(())
        })
        .await
        .unwrap_or_else(|e| {
            let p = r.client.project(project).unwrap();
            panic!(
                "comment never appeared ({e:?}); tasks={:?}; actions={:?}",
                p.tasks()
                    .map(|t| (t.task.title.clone(), t.state.clone()))
                    .collect::<Vec<_>>(),
                p.actions()
                    .map(|a| (a.action.id, a.state, a.error.clone()))
                    .collect::<Vec<_>>(),
            );
        });

    // Verify `OneOffPurpose::TriageComment` was recorded AND Tech received NO InboxItem::Comment!
    let events = project_events(&r.client, project).await;
    assert!(
        events.iter().any(|e| matches!(
            e,
            ProjectEvent::OneOffCalled(c) if matches!(c.purpose, OneOffPurpose::TriageComment { .. })
        )),
        "expected OneOffPurpose::TriageComment"
    );
    let comment_wakes = events
        .iter()
        .filter(|e| {
            matches!(
                e,
                ProjectEvent::Agent {
                    event: x100_core::agent::AgentEvent::Delivered {
                        what: x100_core::inbox::InboxItem::Comment { .. },
                        ..
                    },
                    ..
                }
            )
        })
        .count();
    assert_eq!(
        comment_wakes, 0,
        "FYI-only worker comment should not deliver a wake"
    );
    r.daemon.terminate();
}

#[tokio::test(flavor = "multi_thread")]
async fn jev_auto_retries_flaky_merge_check_once_and_lands() {
    let mut r = Rig::start().await;
    let project = create_project(&r.client, &r.env, "jev-flake").await;
    let marker = r.env.dir.path().join("flake-attempt");
    // Allow check to see marker dir via sandbox or run without sandbox (already uncontained if needed).
    r.client
        .request(x100_proto::SetDaemonSetting {
            setting: x100_core::settings::DaemonSetting::RunWithoutSandbox(true),
        })
        .await
        .unwrap();
    r.client
        .request(ChangeProjectSetting {
            project,
            change: SettingChange::AskMeAbout(AskMeAbout::Nothing),
        })
        .await
        .unwrap();
    r.client
        .request(ChangeProjectSetting {
            project,
            change: SettingChange::MergeReview(Some(MergeReview::None)),
        })
        .await
        .unwrap();
    let cmd = format!(
        "if [ ! -f '{}' ]; then touch '{}'; echo 'error: 503 Service Unavailable'; exit 1; fi; echo 'all green'",
        marker.display(),
        marker.display()
    );
    r.client
        .request(ChangeProjectSetting {
            project,
            change: SettingChange::Check(Some(CheckCommand {
                command: cmd,
                dir: Default::default(),
                limit: Duration::from_secs(30),
                network: false,
                gates: CheckGates::Main,
            })),
        })
        .await
        .unwrap();

    // Jev classifies the first 503 failure as a high-confidence transient flake.
    r.standin.set_triage(Says::FailureCause {
        cause: "transient_flake",
        confidence: 0.95,
    });
    r.client
        .send_chat(project, "FLAKE TEST", vec![], None)
        .await
        .unwrap();

    // Wait until Tech's work lands on main on the automatic retry and the builder's task closes.
    until(
        &r.client,
        project,
        "the builder's task merges on the retry",
        |p| {
            p.tasks()
                .any(|t| t.task.title == "FLAKE TEST" && matches!(t.state, TaskState::Done(..)))
                .then_some(())
        },
    )
    .await;

    let events = project_events(&r.client, project).await;
    assert!(
        events.iter().any(|e| matches!(
            e,
            ProjectEvent::OneOffCalled(c) if matches!(c.purpose, OneOffPurpose::TriageFailure { .. })
        )),
        "expected OneOffPurpose::TriageFailure"
    );
    r.daemon.terminate();
}
