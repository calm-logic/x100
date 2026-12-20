mod common;

use std::collections::BTreeSet;
use std::time::Duration;

use common::real::Program;
use common::{DaemonProc, uncontained_if_no_sandbox};
use x100_client::{Client, Options};
use x100_core::action::AskMeAbout;
use x100_core::fold::ProjectState;
use x100_core::harness::{HarnessModel, ModelName};
use x100_core::id::ProjectId;
use x100_core::inbox::InboxItem;
use x100_core::money::Money;
use x100_core::project::{SettingChange, Settings};
use x100_core::run::{Failure, HandoffCause, Lease, LeaseStart, LeaseState, TakeoverCause};
use x100_core::task::{Outcome, TaskState};
use x100_core::thread::ItemBody as Item;
use x100_proto::CreateProject;

const PATIENCE: Duration = Duration::from_secs(30 * 60);

const BRIEF: &str = "Set this project up as \"Handoff\", for checking that work survives a crash. \
                     The work: write notes/plan.md with three short steps, then write hello.txt \
                     containing the word hello, then report the task done.";

const NOT_PASSED: [&str; 7] = [
    "X100_DATA_DIR",
    "X100_FAKE_SCRIPTS",
    "X100_FAKE_HARNESS",
    "X100_CLAUDE_LOGIN",
    "X100_CODEX_LOGIN",
    "ANTHROPIC_BASE_URL",
    "OPENAI_BASE_URL",
];

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "real model turns on the builder's own logins; see the module docs"]
async fn claude_code_killed_mid_task_is_taken_over_by_codex() {
    kill_test(Program::Claude, Program::Codex).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "real model turns on the builder's own logins; see the module docs"]
async fn codex_killed_mid_task_is_taken_over_by_claude_code() {
    kill_test(Program::Codex, Program::Claude).await;
}

async fn kill_test(first: Program, second: Program) {
    common::available::opted_in("X100_REAL_LOGINS", "runs on the builder's own logins");
    let dir = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).unwrap();
    let data = dir.path().join("data");
    let args = vec![
        "--data-dir".into(),
        data.clone().into_os_string(),
        "--projects-root".into(),
        dir.path().join("projects").into_os_string(),
    ];
    let env: Vec<(String, String)> = std::env::vars()
        .filter(|(k, _)| !NOT_PASSED.contains(&k.as_str()))
        .collect();
    let mut daemon = DaemonProc::spawn_in(args, &env);
    let mut options = Options::new(data.join("x100d.sock"), "handoff-real");
    options.startup_timeout = Duration::from_secs(60);
    let client = Client::connect(options).await.expect("the daemon answers");
    uncontained_if_no_sandbox(&client).await;

    let model = |program: Program| HarnessModel {
        harness: client
            .with_state(|s| {
                s.daemon
                    .harnesses()
                    .find(|h| h.kind == program.kind())
                    .map(|h| h.id)
            })
            .unwrap_or_else(|| panic!("{program:?} is installed and logged in")),
        model: ModelName(program.model().into()),
    };
    let folder = dir.path().join("handoff");
    std::fs::create_dir_all(&folder).unwrap();
    let settings = Settings {
        effort: x100_core::effort::EffortRange::FULL,
        ask_me_about: AskMeAbout::HighRiskOnly,
        budget: Money::from_dollars(5),

        review: Default::default(),
        sandbox: Default::default(),

        remote_repo: false,
        specs: true,
        spec_dir: "specs".into(),
        max_delegation_depth: x100_core::project::MAX_DELEGATION_DEPTH,
        max_open_children: x100_core::project::MAX_OPEN_CHILDREN,
        code_mode: false,
        after_merge: None,
        pipeline: Vec::new(),
        reflection: Default::default(),
        allowed: BTreeSet::from([model(first).harness]),
    };
    let project = client
        .request(CreateProject {
            source: x100_proto::ProjectSource::Local {
                path: folder.display().to_string(),
                name: None,
            },
            settings: Some(settings),
        })
        .await
        .expect("the project is created")
        .project;
    client
        .wait_for(PATIENCE, |s| {
            s.projects.get(&project)?.project().map(|_| ())
        })
        .await
        .unwrap();
    client
        .send_chat(project, BRIEF, vec![], None)
        .await
        .unwrap();

    let task_lease = client
        .wait_for(PATIENCE, |s| working_on_the_task(s.projects.get(&project)?))
        .await
        .expect("the project lead's task is being worked on");
    acted(&client, project, task_lease).await;
    client
        .change_setting(
            project,
            SettingChange::Allow {
                harness: model(second).harness,
                allowed: true,
            },
        )
        .await
        .unwrap();
    kill(&data, task_lease);

    let p = client
        .wait_for(PATIENCE, |s| {
            let p = s.projects.get(&project)?;
            let t = p.tasks().next()?;
            matches!(t.state, TaskState::InReview(..) | TaskState::Done(..)).then(|| p.clone())
        })
        .await
        .expect("the task is reported");
    let task = p.tasks().next().unwrap();
    let report = match &task.state {
        TaskState::InReview(_, r, _) | TaskState::Done(_, r) => r,
        _ => unreachable!(),
    };
    assert_eq!(report.outcome, Outcome::Completed, "{report:?}");
    let lead = p.project().unwrap().lead;
    let leases: Vec<_> = p.agent(lead).unwrap().leases.clone();
    let at = leases.iter().position(|d| *d == task_lease).unwrap();
    let next = p.lease(leases[at + 1]).expect("a connection took over");
    assert_eq!(
        p.lease(task_lease).unwrap().grant.harness,
        model(first).harness
    );
    assert_eq!(
        next.grant.harness,
        model(second).harness,
        "the other program"
    );
    let LeaseStart::Handoff(h) = &next.grant.why else {
        panic!("a takeover: {:?}", next.grant.why)
    };
    assert_eq!(h.replaces, task_lease);
    assert!(matches!(
        h.cause,
        HandoffCause::Takeover(TakeoverCause::Failed(
            Failure::ProcessExited { .. } | Failure::StreamBroke
        ))
    ));
    let worktree = x100_store::Git::new(&folder).worktree_path(lead);
    let hello = std::fs::read_to_string(worktree.join("hello.txt")).unwrap_or_default();
    assert!(hello.to_lowercase().contains("hello"), "{hello:?}");
    daemon.terminate();
}

fn working_on_the_task(p: &ProjectState) -> Option<Lease> {
    let lead = p.project()?.lead;
    let task = p.tasks().next()?.task.id;
    let a = p.agent(lead)?;
    let (item, _) = a
        .items
        .iter()
        .find(|(_, i)| **i == InboxItem::Task { task })?;
    let given = a.inbox.unhandled().any(|u| u == *item) && !a.inbox.waiting().any(|w| w == *item);
    let d = p.acting_lease(lead)?;
    (given && p.lease(d)?.state == LeaseState::Running).then_some(d)
}

async fn acted(client: &Client, project: ProjectId, lease: Lease) {
    let lead = client
        .project(project)
        .and_then(|p| p.project().map(|p| p.lead))
        .unwrap();
    let until = std::time::Instant::now() + PATIENCE;
    loop {
        let page = x100_client::thread_view::read_agent_items(client, project, lead)
            .await
            .unwrap();
        let acted = page
            .iter()
            .any(|e| e.lease == Some(lease) && matches!(e.body, Item::ToolCall { .. }));
        if acted {
            return;
        }
        assert!(std::time::Instant::now() < until, "{lease} never acted");
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
}

fn kill(data: &std::path::Path, lease: Lease) {
    let text =
        std::fs::read_to_string(data.join("connections.json")).expect("the connections on record");
    let map: serde_json::Value = serde_json::from_str(&text).unwrap();
    let entries = map[lease.to_string()]
        .as_array()
        .cloned()
        .unwrap_or_default();
    assert!(!entries.is_empty(), "{lease} has a process on record");
    for e in entries {
        let pid = nix::unistd::Pid::from_raw(e["pid"].as_u64().unwrap() as i32);
        let _ = nix::sys::signal::killpg(pid, nix::sys::signal::Signal::SIGKILL);
    }
}
