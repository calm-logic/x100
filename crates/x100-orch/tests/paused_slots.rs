mod common;

use std::sync::Arc;

use common::*;
use x100_core::agent::{AgentState, Waiting};
use x100_core::event::ProjectEvent;
use x100_core::fold::ProjectState;
use x100_core::id::{AgentId, ProjectId};
use x100_core::party::Actor;
use x100_core::run::{EndReason, Incompatible, LeaseState, RetireReason};
use x100_core::settings::DaemonSettings;
use x100_core::time::Clock;
use x100_jobs::Scheduler;
use x100_store::ProjectStore;

const LOGIN: &str = "/home/builder/.claude";

const SCRIPT: &str = r#"
[harness]
name = "fake-login"

[[model]]
model = "fake"
context_window = 200000
cache_lifetime_secs = 300
efforts = ["low", "medium", "high"]
price = { input = 1.0, output = 5.0 }

[[turn]]
when = { start_pack_contains = "NAME: Lead\n", input_contains = "Start: slow" }
steps = [
  { run = "until [ -e '@GATE@' ]; do sleep 0.02; done" },
  { text = "Slow done." },
]

[[turn]]
when = { start_pack_contains = "NAME: Lead\n", input_contains = "Start: warm" }
steps = [{ text = "Warm." }]

[[turn]]
when = { start_pack_contains = "NAME: Lead\n", input_contains = "Start: other" }
steps = [{ text = "Other started." }]

[[turn]]
when = { start_pack_contains = "NAME: Lead\n", input_contains = "Start: again" }
steps = [{ text = "Again done." }]

[[turn]]
when = { start_pack_contains = "NAME: Lead\n" }
repeat = true
steps = [{ text = "Noted." }]
"#;

fn one_slot(script: &str) -> Setup<'_> {
    const LOGINS: &[(usize, &str)] = &[(0, LOGIN)];
    let mut setup = Setup::new(script);
    setup.logins = LOGINS;
    setup.serial = false;
    setup.settings = DaemonSettings {
        terminal_connections_per_login: 1,
        ..setup.settings
    };
    setup
}

fn script_gated_by(gate: &std::path::Path) -> String {
    SCRIPT.replace("@GATE@", &gate.to_string_lossy())
}

fn said(s: &ProjectState, body: &str) -> bool {
    s.messages().any(|m| m.message.body == body)
}

fn lease_of(s: &ProjectState, agent: AgentId, state: LeaseState) -> bool {
    s.leases().any(|l| l.run.agent == agent && l.state == state)
}

fn gave_its_slot_up(s: &ProjectState, agent: AgentId) -> bool {
    lease_of(
        s,
        agent,
        LeaseState::Ended(EndReason::Retired(RetireReason::SlotNeeded)),
    )
}

fn queued_on_the_login(s: &ProjectState, agent: AgentId) -> bool {
    matches!(
        &s.agent(agent).unwrap().state,
        AgentState::Waiting(Waiting::ForRoom(why))
            if why.iter().any(|w| matches!(w, Incompatible::LoginFull { .. }))
    )
}

struct Other {
    id: ProjectId,
    store: ProjectStore,
    lead: AgentId,
}

impl Other {
    async fn say(&self, w: &World, body: &str) {
        w.orch
            .send_chat(self.id, body.into(), vec![], None)
            .await
            .expect("the message is sent");
    }

    async fn until(&self, what: &str, done: impl Fn(&ProjectState) -> bool) {
        assert!(
            follow_until(&self.store, done).await,
            "timed out waiting until {what}"
        );
    }
}

fn attach_other_project(w: &World) -> Other {
    let id = ProjectId::from_u128(2);
    let clock: Arc<dyn Clock> = Arc::new(w.clock.clone());
    let store = ProjectStore::open(
        &x100_store::project_dir(&w.dir.path().join("data"), id),
        Arc::clone(&clock),
    )
    .expect("a store");
    let lead = x100_orch::new_id(&*clock, AgentId::new);
    let mut settings = w.state().project().expect("a project").settings.clone();
    settings.allowed = w.harnesses.iter().copied().collect();
    let code_dir = w.dir.path().join("projects").join("other");
    x100_store::Git::new(code_dir.clone())
        .prepare()
        .expect("a repository");
    store
        .log
        .append_all(vec![
            (
                Actor::Builder,
                ProjectEvent::Created {
                    name: "Other".into(),
                    lead,
                    settings,
                },
            ),
            (Actor::Builder, ProjectEvent::CodeDirSet { dir: code_dir }),
        ])
        .expect("created");
    w.orch
        .attach(id, store.clone(), Scheduler::new(store.log.clone(), clock));
    Other { id, store, lead }
}

async fn warm_lead(script: &str) -> World {
    let w = World::new(one_slot(script)).await;
    w.say("Start: warm").await;
    let lead = w.lead;
    w.until("the project lead's connection is warm", |s| {
        lease_of(s, lead, LeaseState::Warm)
    })
    .await;
    w
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_paused_projects_warm_connection_gives_its_slot_to_another_project() {
    let gate = tempfile::tempdir().unwrap();
    let script = script_gated_by(&gate.path().join("go"));
    let w = warm_lead(&script).await;
    let other = attach_other_project(&w);
    w.orch.pause(w.project).await.unwrap();
    let lead = w.lead;
    w.until("the paused project's connection ended", |s| {
        gave_its_slot_up(s, lead)
    })
    .await;
    other.say(&w, "Start: other").await;
    other
        .until("the other project's first turn ran", |s| {
            s.messages().any(|m| m.message.body == "Other started.")
        })
        .await;
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_paused_project_keeps_a_running_turn_and_gives_its_slot_up_when_it_ends() {
    let gate = tempfile::tempdir().unwrap();
    let go = gate.path().join("go");
    let script = script_gated_by(&go);
    let w = World::new(one_slot(&script)).await;
    w.say("Start: slow").await;
    let lead = w.lead;
    w.until("the turn runs", |s| lease_of(s, lead, LeaseState::Running))
        .await;
    let other = attach_other_project(&w);
    w.orch.pause(w.project).await.unwrap();
    other.say(&w, "Start: other").await;
    other
        .until("the other project's lead queues on the full login", |s| {
            queued_on_the_login(s, other.lead)
        })
        .await;
    assert!(
        lease_of(&w.state(), lead, LeaseState::Running),
        "the running turn is not cut short"
    );
    std::fs::write(&go, "").unwrap();
    w.until("the turn ended and its slot was given up", |s| {
        said(s, "Slow done.") && gave_its_slot_up(s, lead)
    })
    .await;
    other
        .until("the other project's turn ran", |s| {
            s.messages().any(|m| m.message.body == "Other started.")
        })
        .await;
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn pausing_and_resuming_quickly_counts_no_slot_twice() {
    let gate = tempfile::tempdir().unwrap();
    let script = script_gated_by(&gate.path().join("go"));
    let w = warm_lead(&script).await;
    let lead = w.lead;
    w.orch.pause(w.project).await.unwrap();
    w.orch.resume(w.project).await.unwrap();
    w.say("Start: again").await;
    w.until("the lead's next turn ran on the one slot", |s| {
        said(s, "Again done.")
    })
    .await;
    w.until("the lead's connection is warm again", |s| {
        s.leases()
            .filter(|l| l.run.agent == lead && l.state == LeaseState::Warm)
            .count()
            == 1
    })
    .await;
    let other = attach_other_project(&w);
    w.orch.pause(w.project).await.unwrap();
    other.say(&w, "Start: other").await;
    other
        .until("the other project's turn ran on the freed slot", |s| {
            s.messages().any(|m| m.message.body == "Other started.")
        })
        .await;
    let live = w.state().leases().filter(|l| l.state.is_live()).count();
    assert_eq!(live, 0, "nothing of the paused project is left live");
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_restart_with_the_project_paused_warms_nothing_for_it() {
    let gate = tempfile::tempdir().unwrap();
    let script = script_gated_by(&gate.path().join("go"));
    let mut w = warm_lead(&script).await;
    w.orch.pause(w.project).await.unwrap();
    let lead = w.lead;
    w.until("the connection ended", |s| gave_its_slot_up(s, lead))
        .await;
    w.restart().await;
    let before = w.starts().len();
    w.say("Start: warm").await;
    w.leases_done().await;
    assert_eq!(w.starts().len(), before, "no connection started");
    assert!(
        w.state().leases().all(|l| !l.state.is_live()),
        "no connection is live"
    );
    w.finish().await;
}
