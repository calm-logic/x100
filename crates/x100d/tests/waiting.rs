mod common;
#[path = "handoff/rig.rs"]
mod rig;

use common::cards::{cards, lead_rows, need, until_card, until_settled};
use common::{WAIT, create_project};
use rig::*;
use x100_core::action::{AskMeAbout, Decision};
use x100_core::fold::{Key, Stuck, Waiting, WaitingKind};
use x100_core::id::{ActionId, ProjectId};
use x100_core::money::Money;
use x100_core::need::How;
use x100_core::party::Actor;
use x100_core::project::SettingChange;
use x100_core::thread::{ItemBody, ThreadItem};
use x100_proto::{ChangeProjectSetting, DecideAction, OpenNeeds, PauseProject, ResumeProject};

const TURNS: &str = r##"
[[turn]]
when = { input_contains = "\nSCENARIO ALPHA" }
steps = [
  { call = { task = { raise = { title = "ALPHA: the work", ask = "ALPHA: the work.", attachments = [], specs = ["specs/request.md#request"] } } }, save = "requested" },
  { call = { ask = { text = "Forest greens or ocean blues?", header = "Palette", options = [{ label = "Forest greens", description = "Go with forest greens." }, { label = "Ocean blues", description = "Go with ocean blues." }] } } },
  { call = { wait = { task = "{{requested.task}}", progress = { note = "Waiting on the palette.", done = 10 } } } },
]

[[turn]]
when = { input_contains = "\nSPEND" }
repeat = true
steps = [
  { usage = { input = 10, output = 5, cost_micros = 110000000 } },
  { text = "Spent." },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "Spent.", done = 20 } } } },
]

[[turn]]
when = { input_contains = "\nSCENARIO BETA" }
steps = [
  { call = { task = { raise = { title = "BETA: the work", ask = "BETA: the work.", attachments = [], specs = ["specs/request.md#request"] } } }, save = "requested" },
  { call = { delegate = { name = "Tech", task = { new = { title = "Beta work", ask = "Write it.", attachments = [] } }, effort = "low" } }, save = "work" },
  { text = "On it." },
  { call = { wait = { task = "{{requested.task}}", progress = { note = "With Tech.", done = 10 } } } },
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
  { call = { schedule = { when = { once = { at = 1900000000000 } }, does = { wake = { agent = "{{pack:Your id}}", note = "Look at beta again." } } } } },
  { text = "Wrote it." },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "Wrote it.", done = 90 } } } },
]

# The palette answer, and anything else the builder says, is answered.
[[turn]]
when = { input_contains = "A message from the builder." }
repeat = true
steps = [
  { text = "Heard." },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "Heard.", done = 30 } } } },
]
"##;

fn open(rig: &Rig, project: ProjectId) -> Vec<Waiting> {
    rig.client
        .with_state(|s| x100_client::waiting::open(&s.projects[&project], &s.daemon))
}

async fn until_open<T>(
    rig: &Rig,
    what: &str,
    project: ProjectId,
    f: impl Fn(&WaitingKind) -> Option<T>,
) -> T {
    rig.client
        .wait_for(WAIT, |s| {
            x100_client::waiting::open(s.projects.get(&project)?, &s.daemon)
                .iter()
                .find_map(|w| f(&w.kind))
        })
        .await
        .unwrap_or_else(|_| panic!("timed out until {what}: {:#?}", open(rig, project)))
}

async fn gone(rig: &Rig, what: &str, project: ProjectId, key: Key) {
    rig.client
        .wait_for(WAIT, |s| {
            let p = s.projects.get(&project)?;
            (!x100_client::waiting::open(p, &s.daemon)
                .iter()
                .any(|w| w.key() == key))
            .then_some(())
        })
        .await
        .unwrap_or_else(|_| panic!("timed out until {what}: {:#?}", open(rig, project)));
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

async fn no_card_for(rig: &Rig, project: ProjectId, key: Key) {
    assert!(
        !cards(&rig.client, project)
            .await
            .iter()
            .filter_map(need)
            .any(|n| n.key() == key),
        "{key:?} waits in the dock, not as a card"
    );
}

async fn only_card(rig: &Rig, project: ProjectId, key: Key) -> ThreadItem {
    let rows = cards(&rig.client, project).await;
    let of: Vec<_> = rows
        .iter()
        .filter(|r| need(r).is_some_and(|n| n.key() == key))
        .collect();
    assert_eq!(of.len(), 1, "one card for {key:?}: {rows:#?}");
    of[0].clone()
}

async fn open_needs(rig: &Rig, project: ProjectId) -> Vec<String> {
    let list = rig.client.request(OpenNeeds { project }).await.unwrap();
    list.needs.into_iter().map(|r| r.item_id).collect()
}

fn written_after(card: &ThreadItem, rows: &[ThreadItem], text: &str) {
    let said = rows
        .iter()
        .find(|r| matches!(&r.body, ItemBody::LeadMessage { text: t, .. } if t == text))
        .unwrap_or_else(|| panic!("{text:?} is in the lead thread"));
    assert!(
        card.position > said.position,
        "the card comes after {text:?}, in time order"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn each_need_is_one_card_in_its_projects_lead_thread_and_settles_in_place() {
    let rig = Rig::start("alpha", TURNS).await;
    let alpha = rig.project;
    let beta = create_project(&rig.client, &rig.env, "beta").await;
    set(
        &rig,
        beta,
        SettingChange::AskMeAbout(AskMeAbout::MediumAndUp),
    )
    .await;

    rig.client
        .send_chat(beta, "SCENARIO BETA", vec![], None)
        .await
        .unwrap();
    let merge_action = until_open(&rig, "beta's merge is held", beta, |k| match k {
        WaitingKind::Merge { action, .. } => Some(*action),
        _ => None,
    })
    .await;
    no_card_for(&rig, beta, Key::Action(merge_action)).await;

    rig.client
        .send_chat(alpha, "SCENARIO ALPHA", vec![], None)
        .await
        .unwrap();
    let message = until_open(&rig, "alpha's question waits", alpha, |k| match k {
        WaitingKind::Question { message } => Some(*message),
        _ => None,
    })
    .await;
    no_card_for(&rig, alpha, Key::Question(message)).await;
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
    approve(&rig, beta, merge_action).await;
    gone(
        &rig,
        "the merge is approved",
        beta,
        Key::Action(merge_action),
    )
    .await;

    rig.client
        .send_chat(alpha, "SPEND", vec![], None)
        .await
        .unwrap();
    let budget = until_card(&rig.client, alpha, "alpha's budget card", |n| {
        n.is_open() && n.key() == Key::Budget
    })
    .await;
    let WaitingKind::Budget { spent, limit } = need(&budget).unwrap().waiting.kind else {
        unreachable!()
    };
    assert!(spent >= limit && limit == Money::from_dollars(100));
    written_after(&budget, &lead_rows(&rig.client, alpha).await, "SPEND");
    rig.client
        .send_chat(alpha, "SPEND", vec![], None)
        .await
        .unwrap();
    assert_eq!(
        only_card(&rig, alpha, Key::Budget).await.item_id,
        budget.item_id,
        "no second card while one is open"
    );
    set(&rig, alpha, SettingChange::Budget(Money::from_dollars(500))).await;
    let settled = until_settled(&rig.client, alpha, &budget).await;
    let how = need(&settled).unwrap().settled.unwrap();
    assert_eq!((how.by, how.how), (Actor::Builder, How::BudgetRaised));
    let lead = rig.lead;
    rig.client
        .wait_for(WAIT, |s| {
            let p = s.projects.get(&alpha)?;
            let spent = p.messages().filter(|m| m.message.body == "Spent.").count();
            (spent == 2 && !p.agent(lead)?.waits.is_empty()).then_some(())
        })
        .await
        .expect("both SPENDs are answered and the project lead waits");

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
    let stuck = until_card(&rig.client, alpha, "alpha's project lead is stuck", |n| {
        n.is_open() && n.key() == Key::NoRoom(lead)
    })
    .await;
    assert!(matches!(
        need(&stuck).unwrap().waiting.kind,
        WaitingKind::Stuck {
            why: Stuck::NoRoom(_),
            agent,
        } if agent == lead
    ));
    written_after(
        &stuck,
        &lead_rows(&rig.client, alpha).await,
        "Anything new?",
    );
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
    let settled = until_settled(&rig.client, alpha, &stuck).await;
    assert_eq!(need(&settled).unwrap().settled.unwrap().how, How::Cleared);
    only_card(&rig, alpha, Key::NoRoom(lead)).await;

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
    let action = until_open(&rig, "beta's write is held", beta, |k| match k {
        WaitingKind::Held { action, .. } => Some(*action),
        _ => None,
    })
    .await;
    no_card_for(&rig, beta, Key::Action(action)).await;
    approve(&rig, beta, action).await;
    gone(&rig, "the write is approved", beta, Key::Action(action)).await;

    rig.client
        .request(PauseProject { project: beta })
        .await
        .unwrap();
    let paused = until_card(&rig.client, beta, "beta's pause card", |n| {
        n.is_open() && n.key() == Key::Paused
    })
    .await;
    assert_eq!(open_needs(&rig, beta).await, vec![paused.item_id.clone()]);
    rig.client
        .request(ResumeProject { project: beta })
        .await
        .unwrap();
    let settled = until_settled(&rig.client, beta, &paused).await;
    assert_eq!(open_needs(&rig, beta).await, Vec::<String>::new());
    let how = need(&settled).unwrap().settled.unwrap();
    assert_eq!((how.by, how.how), (Actor::Builder, How::Resumed));
    assert!(
        cards(&rig.client, alpha)
            .await
            .iter()
            .all(|r| need(r).is_some_and(|n| n.key() != Key::Paused)),
        "a project's card is in its own lead thread only"
    );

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
