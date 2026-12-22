mod common;

use std::collections::BTreeSet;
use std::path::Path;
use std::time::Duration;

use common::*;
use x100_client::Client;
use x100_core::action::AskMeAbout;
use x100_core::fold::{ChatItem, ProjectState};
use x100_core::harness::HarnessKind;
use x100_core::id::{AgentId, ProjectId, TaskId};
use x100_core::job::{JobState, ProjectJob};
use x100_core::message::Route;
use x100_core::money::Money;
use x100_core::party::Party;
use x100_core::project::Settings;
use x100_core::run::{EndReason, LeaseState, RetireReason};
use x100_core::settings::DaemonSetting;
use x100_core::spec::SpecLink;
use x100_core::task::{Outcome, TaskState};
use x100_core::time::Timestamp;
use x100_proto::{
    CancelJob, CreateProject, ErrorCode, GetProject, SendChat, SetClock, SetDaemonSetting,
};

const SCRIPTS: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../x100-orch/tests/scripts");
const START: Timestamp = Timestamp::from_millis(1_794_387_600_000);
const HOUR: Duration = Duration::from_secs(3600);
const DAY: Duration = Duration::from_secs(24 * 3600);
const RUN: Duration = Duration::from_secs(120);
const BRIEF: &str = "# Brief\n\n## Launch\nA waitlist page for Fernleaf, a plant shop.\n";

struct Run {
    env: Env,
    daemon: DaemonProc,
    client: Client,
    project: ProjectId,
}

impl Run {
    async fn start() -> Run {
        let env = Env::new();
        let daemon = DaemonProc::spawn(vec![
            "--data-dir".into(),
            env.data.clone().into(),
            "--projects-root".into(),
            env.projects_root().into(),
            "--scripts-dir".into(),
            SCRIPTS.into(),
            "--fake-harness".into(),
            env!("CARGO_BIN_EXE_x100d-fake-harness").into(),
            "--fake-clock".into(),
            START.as_millis().to_string().into(),
        ]);
        let client = env.client().await;
        client
            .request(SetDaemonSetting {
                setting: DaemonSetting::DefaultWaitDeadline(7 * DAY),
            })
            .await
            .expect("the setting is taken");
        let harness = client.with_state(|s| {
            s.daemon
                .harnesses()
                .find(|h| {
                    h.kind
                        == HarnessKind::Custom {
                            name: "fake-fernleaf".into(),
                        }
                })
                .map(|h| h.id)
                .expect("the script's harness")
        });
        let settings = Settings {
            effort: x100_core::effort::EffortRange::FULL,
            ask_me_about: AskMeAbout::HighRiskOnly,
            budget: Money::from_dollars(50),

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
            allowed: [harness].into(),
        };
        let project = client
            .request(CreateProject {
                source: x100_proto::ProjectSource::New {
                    name: "Fernleaf".into(),
                },
                settings: Some(settings),
            })
            .await
            .expect("the project is created")
            .project;
        let run = Run {
            env,
            daemon,
            client,
            project,
        };
        run.settle().await;
        run
    }

    fn state(&self) -> ProjectState {
        self.client
            .with_state(|s| s.projects.get(&self.project).cloned())
            .expect("the client holds the project")
    }

    async fn settle(&self) {
        let after = self
            .client
            .request(GetProject {
                project: self.project,
            })
            .await
            .expect("the project")
            .seq();
        let project = self.project;
        let settled = self
            .client
            .wait_for(RUN, |s| {
                let p = s.projects.get(&project)?;
                (p.seq() >= after && quiet(p)).then_some(())
            })
            .await;
        if settled.is_err() {
            panic!("the run did not settle\n{}", summary(&self.state()));
        }
    }

    async fn clock_to(&self, at: Timestamp) {
        self.client
            .request(SetClock { at })
            .await
            .expect("the clock moves");
        self.settle().await;
    }
}

fn quiet(s: &ProjectState) -> bool {
    !s.is_settling() && s.agents().all(|a| a.inbox.waiting().next().is_none())
}

fn summary(s: &ProjectState) -> String {
    let mut out = String::new();
    for a in s.agents() {
        out.push_str(&format!(
            "{} {} waits={} tasks={}\n",
            a.name,
            a.state.name(),
            a.waits.len(),
            a.open_tasks.len()
        ));
    }
    let failed: Vec<_> = s.actions().filter_map(|a| a.error.clone()).collect();
    out.push_str(&format!("failed calls: {failed:#?}\n"));
    out
}

fn agent(s: &ProjectState, role: &str) -> AgentId {
    s.agents()
        .filter(|a| a.name == role)
        .min_by_key(|a| (a.joined, a.id))
        .map(|a| a.id)
        .unwrap_or_else(|| panic!("no agent {role}"))
}

fn task(s: &ProjectState, title: &str) -> TaskId {
    s.tasks()
        .find(|t| t.task.title == title)
        .map(|t| t.task.id)
        .unwrap_or_else(|| panic!("no task {title}"))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn fernleaf_runs_through_the_daemon() {
    let mut run = Run::start().await;
    let project = run.project;
    commit_files(
        &run.env.projects_root().join("fernleaf"),
        &[("specs/brief.md", BRIEF)],
        "The brief",
    );
    run.client
        .change_setting(project, x100_core::project::SettingChange::CodeMode(true))
        .await
        .expect("the builder turns Code Mode on");
    run.client
        .wait_for(WAIT, |s| {
            s.projects
                .get(&project)?
                .project()?
                .settings
                .code_mode
                .then_some(())
        })
        .await
        .expect("Code Mode reaches the client");
    run.client
        .send_chat(
            project,
            "Launch Fernleaf\nA landing page for Fernleaf, a plant shop, with a waitlist.",
            vec![],
            None,
        )
        .await
        .expect("the first message is sent");
    run.settle().await;

    let s = run.state();
    let question = s
        .open_questions()
        .next()
        .expect("the project lead asked the builder")
        .message
        .id;
    assert!(matches!(
        s.task(task(&s, "Build the site")).unwrap().state,
        TaskState::Done(..)
    ));
    run.client
        .request(SendChat {
            target: None,
            project,
            body: "Forest greens.".into(),
            attachments: vec![],
            in_reply_to: Some(question),
            pick: None,
        })
        .await
        .expect("the answer is sent");
    run.settle().await;

    run.clock_to(START + HOUR).await;
    run.clock_to(START + 2 * HOUR).await;
    run.clock_to(START + 2 * HOUR + DAY).await;
    let smoke = run
        .state()
        .jobs()
        .find(|j| matches!(j.job.does, ProjectJob::Delegate { .. }))
        .map(|j| j.job.id)
        .expect("the daily job");
    run.client
        .request(CancelJob {
            project,
            job: smoke,
        })
        .await
        .expect("the builder cancels it");
    run.settle().await;

    let back = run.client.request(SetClock { at: START }).await;
    assert!(
        matches!(back, Err(x100_client::ClientError::Rpc(ref e)) if e.code == ErrorCode::Rejected),
        "{back:?}"
    );

    let s = run.state();
    let lead = s.project().unwrap().lead;
    let role = |r: &str| agent(&s, r);
    let (tech, product, marketing) = (role("Tech"), role("Product"), role("Marketing"));

    let delegated_by = |a: AgentId| -> BTreeSet<AgentId> {
        s.agents()
            .filter(|c| c.id != a && s.parent_of(c.id) == Some(a))
            .filter(|c| !c.name.starts_with("Review of "))
            .map(|c| c.id)
            .collect()
    };
    let smoke_techs: BTreeSet<AgentId> = s
        .tasks()
        .filter(|t| t.task.title == "Run the smoke tests")
        .filter_map(|t| t.state.assignment().map(|a| a.assignee))
        .collect();
    assert_eq!(
        smoke_techs.len(),
        2,
        "each day's delegate mints its own agent"
    );
    assert!(!smoke_techs.contains(&tech));
    let mut want = BTreeSet::from([tech, product, marketing]);
    want.extend(&smoke_techs);
    assert_eq!(delegated_by(lead), want);
    let under = |a: AgentId| -> BTreeSet<String> {
        delegated_by(a)
            .into_iter()
            .map(|c| s.agent(c).unwrap().name.clone())
            .collect()
    };
    assert_eq!(
        under(tech),
        ["Backend", "Frontend"].map(String::from).into()
    );
    assert_eq!(under(product), ["Research"].map(String::from).into());
    assert_eq!(
        under(role("Backend")),
        ["Migrations"].map(String::from).into()
    );
    assert_eq!(under(marketing), ["Copywriter"].map(String::from).into());

    let launch = s
        .tasks()
        .find(|t| t.task.title == "Launch Fernleaf")
        .expect("the epic");
    assert_eq!(
        launch.task.specs,
        [SpecLink::parse("specs/brief.md#launch").unwrap()]
    );
    assert_eq!(launch.task.raised_by, Party::Agent(lead));

    let asked = s
        .messages()
        .find(|m| m.message.route == Route::LeadToBuilder && m.message.is_builder_question())
        .expect("a question to the builder");
    let answer = s.message(asked.reply.expect("answered")).unwrap();
    assert_eq!(answer.message.route, Route::BuilderToLead);

    let brief = task(&s, "Launch Fernleaf");
    let TaskState::Done(asg, report) = &s.task(brief).unwrap().state else {
        panic!("the brief is not done");
    };
    assert_eq!(
        (asg.delegator, &report.outcome),
        (Party::Builder, &Outcome::Completed)
    );
    assert!(s.chat().iter().any(|c| matches!(
        &c.item,
        ChatItem::Report { task, .. } if *task == brief
    )));
    for t in s.tasks() {
        assert!(
            matches!(t.state, TaskState::Done(..)),
            "{} is {}",
            t.task.title,
            t.state.name()
        );
    }
    let smoke = s.job(smoke).unwrap();
    assert_eq!((smoke.fired, smoke.state), (2, JobState::Cancelled));

    assert_eq!(s.project().unwrap().name(), "Fernleaf");
    let dir = run.env.projects_root().join("fernleaf");
    assert_eq!(
        s.project().unwrap().code_dir.as_deref(),
        Some(dir.as_path())
    );
    assert_eq!(
        std::fs::read_to_string(dir.join("specs/brief.md")).unwrap(),
        BRIEF,
        "the builder's spec file is as it was committed"
    );
    for file in [
        "site/index.html",
        "site/mobile.css",
        "api/waitlist.ts",
        "migrations/0001.sql",
        "copy/launch.md",
    ] {
        assert!(Path::new(&dir).join(file).exists(), "{file} is not on main");
    }

    let research = &s.agent(role("Research")).unwrap().leases;
    assert_eq!(
        s.lease(research[0]).unwrap().state,
        LeaseState::Ended(EndReason::Retired(RetireReason::WarmTooLong))
    );
    let pack = common::initial_context(&run.client, project, research[1])
        .await
        .expect("a start pack");
    assert!(pack.contains("Three found; pricing to recheck."), "{pack}");

    run.daemon.terminate();
    let left = run.env.recorded_pids();
    assert!(left.is_empty(), "connections left: {left:?}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn runs_list_gives_each_run_under_the_run_that_delegated_it() {
    let mut run = Run::start().await;
    let project = run.project;
    commit_files(
        &run.env.projects_root().join("fernleaf"),
        &[("specs/brief.md", BRIEF)],
        "The brief",
    );
    run.client
        .send_chat(
            project,
            "Launch Fernleaf\nA landing page for Fernleaf, a plant shop, with a waitlist.",
            vec![],
            None,
        )
        .await
        .expect("the first message is sent");
    run.settle().await;

    let s = run.state();
    let runs = run.client.runs(project).await.expect("runs.list answers");
    assert_eq!(runs, s.run_rows(), "the daemon's list is the client's fold");
    let lead = s.project().unwrap().lead;
    let first = &runs[0];
    assert_eq!((first.run.agent, first.run.parent), (lead, None));
    assert_eq!(first.title, s.project().unwrap().identity.name);
    let by_id: std::collections::BTreeMap<_, _> = runs.iter().map(|r| (r.run.id, r)).collect();
    for (i, r) in runs.iter().enumerate().skip(1) {
        let parent = r
            .run
            .parent
            .and_then(|p| by_id.get(&p))
            .unwrap_or_else(|| panic!("{} ({}) has no listed parent", r.title, r.name));
        assert!(
            runs[..i].iter().any(|e| e.run.id == parent.run.id),
            "{} is listed before its parent",
            r.title
        );
        let task = s
            .task(r.run.task.expect("a delegated run holds a task"))
            .unwrap();
        assert_eq!(r.title, task.task.title);
        assert_eq!(r.name, s.agent(r.run.agent).unwrap().name);
        assert_eq!(
            task.state.assignment().map(|a| a.delegator),
            Some(Party::Agent(parent.run.agent)),
            "{}",
            r.title
        );
    }
    let depth = |r: &x100_core::fold::RunRow| {
        std::iter::successors(Some(r), |r| {
            r.run.parent.and_then(|p| by_id.get(&p).copied())
        })
        .count()
            - 1
    };
    let migrations = runs
        .iter()
        .find(|r| r.name == "Migrations")
        .expect("Migrations ran");
    assert_eq!(depth(migrations), 3, "lead, Tech, Backend, Migrations");

    let unknown = run.client.runs(ProjectId::from_u128(999)).await;
    assert!(
        matches!(unknown, Err(x100_client::ClientError::Rpc(ref e)) if e.code == ErrorCode::NotFound),
        "{unknown:?}"
    );
    run.daemon.terminate();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_daemon_on_the_real_clock_refuses_to_move_it() {
    let env = Env::new();
    let mut daemon = env.spawn();
    let client = env.client().await;
    let moved = client.request(SetClock { at: START + DAY }).await;
    assert!(
        matches!(moved, Err(x100_client::ClientError::Rpc(ref e)) if e.code == ErrorCode::WrongState),
        "{moved:?}"
    );
    daemon.terminate();
}
