//! R8's check, first part, through the daemon as a child process on the fake harness and the fake
//! clock: each kind of item a run can make appears in the list across projects, as the client
//! makes it from the states it already holds, and leaves when the builder handles it.
//!
//! Two projects run side by side. Alpha asks the builder a question, spends past its budget and
//! is left with nothing allowed; beta's merge into main and a tool call are held for the builder,
//! and beta is paused. The test looks from beta: every one of alpha's items is in the one list
//! with beta's, though nothing about alpha was asked for.

mod common;
#[path = "handoff/rig.rs"]
mod rig;

use common::{WAIT, create_project};
use rig::*;
use x100_client::waiting::{Across, Item};
use x100_core::action::{AskMeAbout, Decision};
use x100_core::fold::{Key, Stuck, WaitingKind};
use x100_core::id::{ActionId, ProjectId};
use x100_core::ledger::BudgetReached;
use x100_core::money::Money;
use x100_core::project::SettingChange;
use x100_proto::{ChangeProjectSetting, DecideAction, PauseProject, ResumeProject};

const TURNS: &str = r##"
[[turn]]
when = { input_contains = "\nSCENARIO ALPHA" }
steps = [
  { call = { write_spec = { spec = "brd", status = "draft", body = "Business requirements\n## Request\nAsks and spends." } } },
  { call = { raise_task = { title = "ALPHA: the work", ask = "ALPHA: the work.", attachments = [], serves = { spec = "brd", section = "Request" } } }, save = "requested" },
  { call = { start_task = { task = "{{requested.task}}" } } },
]

[[turn]]
when = { input_contains = "A task for you: SCENARIO ALPHA" }
steps = [
  { call = { message = { to = "builder", body = "Forest greens or ocean blues?", attachments = [] } }, save = "question" },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "Waiting on the palette.", done = 10 } } } },
]

[[turn]]
when = { input_contains = "\nSPEND" }
repeat = true
steps = [
  { usage = { input = 10, output = 5, cost_micros = 110000000 } },
  { call = { message = { to = "builder", body = "Spent.", attachments = [] } } },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "Spent.", done = 20 } } } },
]

[[turn]]
when = { input_contains = "\nSCENARIO BETA" }
steps = [
  { call = { write_spec = { spec = "brd", status = "draft", body = "Business requirements\n## Request\nMerges and writes." } } },
  { call = { raise_task = { title = "BETA: the work", ask = "BETA: the work.", attachments = [], serves = { spec = "brd", section = "Request" } } }, save = "requested" },
  { call = { start_task = { task = "{{requested.task}}" } } },
]

# Beta's lead writes a file, so its task lands on main when the chief accepts it, and that
# landing waits for the builder. The chief reports once it has landed.
[[turn]]
when = { input_contains = "A task for you: SCENARIO BETA" }
steps = [
  { call = { form_team = { leads = [{ role = "Tech", charter = "Builds beta.", effort = { min = "low", max = "high" }, budget = 5000000 }] } }, save = "team" },
  { call = { delegate = { to = { child = "{{team.Tech}}" }, task = { new = { title = "Beta work", ask = "Write it.", attachments = [] } }, effort = "low" } }, save = "work" },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "With Tech.", done = 10 } } } },
]

[[turn]]
when = { input_contains = "A task for you: Beta work" }
steps = [
  { write = "beta.txt", content = "beta" },
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Beta is built." } } },
]

[[turn]]
when = { input_contains = "Beta is built." }
steps = [
  { call = { review = { task = "{{input:Report on}}", verdict = "accept" } } },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "Beta lands.", done = 80 } } } },
]

[[turn]]
when = { input_contains = "It landed on main." }
steps = [
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "Beta is done." } } },
]

[[turn]]
when = { input_contains = "\nWRITE" }
steps = [
  { call = { write_spec = { spec = "brd", status = "draft", body = "# BRD\nHeld." } } },
  { call = { message = { to = "builder", body = "Wrote it.", attachments = [] } } },
]

# The palette answer, and anything else the builder says, is answered.
[[turn]]
when = { input_contains = "A message from the builder." }
repeat = true
steps = [
  { call = { message = { to = "builder", body = "Heard.", attachments = [] } } },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "Heard.", done = 30 } } } },
]
"##;

fn across(rig: &Rig) -> Vec<Item> {
    rig.client
        .with_state(|s| Across::default().update(&s.projects, &s.daemon))
}

async fn until_listed<T>(rig: &Rig, what: &str, f: impl Fn(&[Item]) -> Option<T>) -> T {
    rig.client
        .wait_for(WAIT, |s| {
            f(&Across::default().update(&s.projects, &s.daemon))
        })
        .await
        .unwrap_or_else(|_| panic!("timed out until {what}: {:#?}", across(rig)))
}

fn find(items: &[Item], project: ProjectId, f: impl Fn(&WaitingKind) -> bool) -> Option<Item> {
    items
        .iter()
        .find(|i| i.project == Some(project) && f(&i.waiting.kind))
        .cloned()
}

async fn gone(rig: &Rig, what: &str, project: ProjectId, key: Key) {
    until_listed(rig, what, |items| {
        (!items
            .iter()
            .any(|i| i.project == Some(project) && i.waiting.key() == key))
        .then_some(())
    })
    .await
}

async fn set(rig: &Rig, project: ProjectId, change: SettingChange) {
    rig.client
        .request(ChangeProjectSetting { project, change })
        .await
        .expect("the setting is changed");
}

async fn approve(rig: &Rig, project: ProjectId, action: ActionId) {
    rig.client
        .request(DecideAction {
            project,
            action,
            decision: Decision::Approved,
        })
        .await
        .expect("approved");
}

#[tokio::test(flavor = "multi_thread")]
async fn each_kind_a_run_makes_is_in_the_list_across_projects_and_leaves_when_handled() {
    let rig = Rig::start("alpha", TURNS).await;
    let alpha = rig.project;
    let beta = create_project(&rig.client, &rig.env, "beta").await;
    set(
        &rig,
        beta,
        SettingChange::AskMeAbout(AskMeAbout::MediumAndUp),
    )
    .await;

    // Beta: its chief accepts its lead's work, and that landing on main waits for the builder.
    rig.client
        .send_chat(beta, "SCENARIO BETA", vec![], None)
        .await
        .unwrap();
    let merge = until_listed(&rig, "beta's merge is held", |items| {
        find(items, beta, |k| matches!(k, WaitingKind::Merge { .. }))
    })
    .await;
    let WaitingKind::Merge {
        action: merge_action,
        ..
    } = merge.waiting.kind
    else {
        unreachable!()
    };

    // Alpha: a question, from beta's point of view.
    rig.client
        .send_chat(alpha, "SCENARIO ALPHA", vec![], None)
        .await
        .unwrap();
    let question = until_listed(&rig, "alpha's question is listed", |items| {
        find(items, alpha, |k| matches!(k, WaitingKind::Question { .. }))
    })
    .await;
    let WaitingKind::Question { message } = question.waiting.kind else {
        unreachable!()
    };
    assert!(
        find(&across(&rig), beta, |k| matches!(
            k,
            WaitingKind::Merge { .. }
        ))
        .is_some(),
        "one list holds both projects' items"
    );

    // Answering it takes it off.
    rig.client
        .send_chat(alpha, "Ocean blues.", vec![], Some(message))
        .await
        .unwrap();
    gone(
        &rig,
        "the question is answered",
        alpha,
        Key::Question(message),
    )
    .await;

    // Approving the merge takes it off.
    approve(&rig, beta, merge_action).await;
    gone(
        &rig,
        "the merge is approved",
        beta,
        Key::Action(merge_action),
    )
    .await;

    // Alpha spends past its budget of $100.
    rig.client
        .send_chat(alpha, "SPEND", vec![], None)
        .await
        .unwrap();
    let budget = until_listed(&rig, "alpha's budget is reached", |items| {
        find(items, alpha, |k| {
            matches!(
                k,
                WaitingKind::Budget {
                    budget: BudgetReached::Project,
                    ..
                }
            )
        })
    })
    .await;
    let WaitingKind::Budget { spent, limit, .. } = budget.waiting.kind else {
        unreachable!()
    };
    assert!(spent >= limit && limit == Money::from_dollars(100));
    set(&rig, alpha, SettingChange::Budget(Money::from_dollars(500))).await;
    gone(
        &rig,
        "the budget is raised",
        alpha,
        Key::Budget(BudgetReached::Project),
    )
    .await;

    // Nothing alpha's chief may run on is allowed: its next turn is stuck.
    let allowed: Vec<_> = rig
        .client
        .project(alpha)
        .unwrap()
        .project()
        .unwrap()
        .settings
        .allowed
        .iter()
        .cloned()
        .collect();
    assert!(!allowed.is_empty());
    for harness in &allowed {
        set(
            &rig,
            alpha,
            SettingChange::Allow {
                harness: *harness,
                allowed: false,
            },
        )
        .await;
    }
    rig.client
        .send_chat(alpha, "Anything new?", vec![], None)
        .await
        .unwrap();
    let ceo = rig.ceo;
    let stuck = until_listed(&rig, "alpha's chief is stuck", |items| {
        find(items, alpha, |k| {
            matches!(
                k,
                WaitingKind::Stuck {
                    why: Stuck::NoDriver(_),
                    ..
                }
            )
        })
    })
    .await;
    assert_eq!(stuck.waiting.agent(), Some(ceo));
    for harness in allowed {
        set(
            &rig,
            alpha,
            SettingChange::Allow {
                harness,
                allowed: true,
            },
        )
        .await;
    }
    gone(&rig, "the chief finds a driver", alpha, Key::NoDriver(ceo)).await;

    // Beta at every decision: a tool call of its chief's is held.
    set(
        &rig,
        beta,
        SettingChange::AskMeAbout(AskMeAbout::EveryDecision),
    )
    .await;
    rig.client
        .send_chat(beta, "WRITE", vec![], None)
        .await
        .unwrap();
    let held = until_listed(&rig, "beta's write is held", |items| {
        find(items, beta, |k| matches!(k, WaitingKind::Held { .. }))
    })
    .await;
    let WaitingKind::Held { action, .. } = held.waiting.kind else {
        unreachable!()
    };
    approve(&rig, beta, action).await;
    gone(&rig, "the write is approved", beta, Key::Action(action)).await;

    // A paused project is an item until it is resumed.
    rig.client
        .request(PauseProject { project: beta })
        .await
        .unwrap();
    until_listed(&rig, "beta is paused", |items| {
        find(items, beta, |k| *k == WaitingKind::Paused)
    })
    .await;
    rig.client
        .request(ResumeProject { project: beta })
        .await
        .unwrap();
    gone(&rig, "beta is resumed", beta, Key::Paused).await;

    // The app's switch for notifications is the daemon's to keep, in its log.
    rig.client
        .request(x100_proto::SetDaemonSetting {
            setting: x100_core::settings::DaemonSetting::DesktopNotifications(false),
        })
        .await
        .unwrap();
    rig.client
        .wait_for(WAIT, |s| {
            (!s.daemon.settings().desktop_notifications).then_some(())
        })
        .await
        .expect("notifications are off for every window");
    rig.finish().await;
}
