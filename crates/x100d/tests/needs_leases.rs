mod common;
#[path = "handoff/rig.rs"]
mod rig;

use std::time::Duration;

use common::WAIT;
use rig::*;
use x100_client::waiting::{Across, Item, Watch};
use x100_core::agent::{AgentState, Waiting};
use x100_core::event::{DaemonEvent, Envelope};
use x100_core::fold::{Key, ProjectState, Stuck, WaitingKind};
use x100_core::harness::KEY_REFUSED_LIMIT;
use x100_core::harness::{Blocked, HarnessKind};
use x100_core::id::HarnessId;
use x100_core::job::{JobState, ProjectJob, ProjectRoutine};
use x100_core::money::Money;
use x100_core::objective::{Direction, Objective};
use x100_core::party::Actor;
use x100_core::project::SettingChange;
use x100_core::run::{Failure, Incompatible};
use x100_core::time::Timestamp;
use x100_proto::{ChangeProjectSetting, LogId, LogPage, Page, ReadLog, SetObjective};

const ANSWER: &str = r#"
[[turn]]
when = { input_contains = "A message from the builder." }
repeat = true
steps = [
  { call = { post = { to = "lead", text = "Heard.", attachments = [] } } },
]
"#;

fn fail(how: &str) -> String {
    format!(
        r#"
[[turn]]
when = {{ input_contains = "A message from the builder." }}
repeat = true
steps = [{{ fail = "{how}" }}]
"#
    )
}

fn harness_of(rig: &Rig, provider: &str) -> HarnessId {
    rig.client.with_state(|s| {
        s.daemon
            .harnesses()
            .find(|h| {
                h.kind
                    == HarnessKind::Custom {
                        name: provider.into(),
                    }
            })
            .map(|h| h.id)
            .expect("the provider's harness is registered")
    })
}

async fn disallow(rig: &Rig, provider: &str) {
    let harness = harness_of(rig, provider);
    assert!(
        rig.state()
            .project()
            .unwrap()
            .settings
            .allowed
            .contains(&harness)
    );
    rig.client
        .request(ChangeProjectSetting {
            project: rig.project,
            change: SettingChange::Allow {
                harness,
                allowed: false,
            },
        })
        .await
        .unwrap();
}

fn list(s: &x100_proto::Snapshot) -> Vec<Item> {
    Across::default().update(&s.projects, &s.daemon)
}

async fn listed_while(
    rig: &Rig,
    what: &str,
    f: impl Fn(&[Incompatible]) -> bool,
) -> (Vec<Incompatible>, Vec<Item>) {
    let (project, lead) = (rig.project, rig.lead);
    rig.client
        .wait_for(WAIT, |s| {
            let p = s.projects.get(&project)?;
            match &p.agent(lead)?.state {
                AgentState::Waiting(Waiting::ForRoom(why)) if f(why) => {
                    Some((why.clone(), list(s)))
                }
                _ => None,
            }
        })
        .await
        .unwrap_or_else(|_| panic!("timed out until {what}: {:?}", rig.state().agent(lead)))
}

async fn until_listed<T>(rig: &Rig, what: &str, f: impl Fn(&[Item]) -> Option<T>) -> T {
    rig.client
        .wait_for(WAIT, |s| f(&list(s)))
        .await
        .unwrap_or_else(|_| panic!("timed out until {what}: {:#?}", rig.client.with_state(list)))
}

async fn gone(rig: &Rig, what: &str, key: Key) {
    until_listed(rig, what, |items| {
        (!items.iter().any(|i| i.waiting.key() == key)).then_some(())
    })
    .await
}

fn has(why: &[Incompatible], f: impl Fn(&Incompatible) -> bool) -> bool {
    why.iter().any(f)
}

#[tokio::test(flavor = "multi_thread")]
async fn work_that_clears_by_itself_is_not_listed_though_a_harness_is_disallowed() {
    let rig = Rig::start_on("queued", &fail("rate_limited"), ANSWER, args).await;
    disallow(&rig, DEAR).await;
    let mut watch = Watch::default();
    watch.added(&rig.client.with_state(list));

    rig.client
        .send_chat(rig.project, "Hello.", vec![], None)
        .await
        .unwrap();
    let (why, items) = listed_while(&rig, "the project lead waits on a cool-off", |why| {
        has(why, |w| matches!(w, Incompatible::CoolingOff(_)))
    })
    .await;
    assert!(has(&why, |w| *w == Incompatible::NothingAllowed), "{why:?}");
    assert!(items.is_empty(), "a cool-off clears by itself: {items:#?}");
    assert!(watch.added(&items).is_empty(), "nothing to notify");

    write_turns(
        &rig.env,
        CHEAP,
        r#"
[[turn]]
when = { input_contains = "A message from the builder." }
repeat = true
steps = [
  { windows = [{ name = "5-hour", used = 98, resets_in_secs = 3600 }] },
  { call = { post = { to = "lead", text = "Heard.", attachments = [] } } },
]
"#,
    );
    rig.clock_to(START + Duration::from_secs(11 * 60)).await;
    rig.until("the project lead's turn ends", |p| {
        (p.agent(rig.lead)?.state == AgentState::Idle && chat_says_any(p, "Heard.")).then_some(())
    })
    .await;
    rig.client
        .send_chat(rig.project, "Again.", vec![], None)
        .await
        .unwrap();
    let (why, items) = listed_while(&rig, "the project lead waits on the window", |why| {
        has(why, |w| matches!(w, Incompatible::Allowance { .. }))
    })
    .await;
    assert!(has(&why, |w| *w == Incompatible::NothingAllowed), "{why:?}");
    assert!(items.is_empty(), "a window resets by itself: {items:#?}");
    assert!(watch.added(&items).is_empty(), "nothing to notify");
    rig.finish().await;
}

fn chat_says_any(p: &ProjectState, words: &str) -> bool {
    p.messages().any(|m| m.message.body.contains(words))
}

const ROUND: &str = r#"
[[turn]]
when = { input_contains = "\nSCENARIO ROUND" }
steps = [
  { call = { write_spec = { spec = "brd", status = "draft", body = "Business requirements\n## Request\nScore." } } },
  { call = { raise_task = { title = "ROUND: the work", ask = "ROUND: the work.", attachments = [], serves = { spec = "brd", section = "Request" } } }, save = "requested" },
  { call = { start_task = { task = "{{requested.task}}" } } },
  { call = { report = { task = "{{requested.task}}", outcome = "completed", summary = "Set up.", coverage = [{ requirement = "Record the request", spec = "BRD: Request", met = true, how = "Read the request back from the draft BRD." }] } } },
]

[[turn]]
when = { input_contains = "A task for you: Round 1 of the objective" }
steps = [
  { usage = { input = 10, output = 5, cost_micros = 2000000 } },
  { text = "Spent the round." },
]

[[turn]]
when = { input_contains = "A message from the builder." }
repeat = true
steps = [
  { call = { post = { to = "lead", text = "Heard.", attachments = [] } } },
]
"#;

#[tokio::test(flavor = "multi_thread")]
async fn the_rounds_end_is_not_listed_though_a_harness_is_disallowed() {
    let rig = Rig::start_on("round", ROUND, ROUND, args).await;
    rig.client
        .send_chat(rig.project, "SCENARIO ROUND", vec![], None)
        .await
        .unwrap();
    rig.until("the builder's task is reported", |p| {
        let reported = p
            .tasks()
            .all(|t| !matches!(t.state, x100_core::task::TaskState::InProgress(_)));
        (p.project()?.code_dir.is_some() && reported && p.tasks().count() > 0).then_some(())
    })
    .await;
    disallow(&rig, DEAR).await;
    rig.client
        .request(SetObjective {
            project: rig.project,
            objective: Some(Objective {
                command: "sleep 15; echo 1".into(),
                dir: "".into(),
                direction: Direction::Higher,
                eval_limit: Duration::from_secs(60),
                round_budget: Money::from_dollars(1),
                round_time: None,
                network: false,
            }),
        })
        .await
        .unwrap();
    rig.until("round 1 ends", |p| {
        p.latest_round()
            .filter(|r| !matches!(r.state, x100_core::objective::RoundState::Open))
            .map(|_| ())
    })
    .await;
    rig.client
        .send_chat(rig.project, "Anything new?", vec![], None)
        .await
        .unwrap();
    listed_while(
        &rig,
        "the project lead's warm connection waits on the round",
        |why| has(why, |w| matches!(w, Incompatible::RoundOver(_))),
    )
    .await;
    rig.clock_to(START + Duration::from_secs(60 * 60)).await;
    let (_, items) = listed_while(&rig, "the project lead waits on the round", |why| {
        has(why, |w| matches!(w, Incompatible::RoundOver(_)))
            && has(why, |w| *w == Incompatible::NothingAllowed)
    })
    .await;
    assert!(items.is_empty(), "the round ends by itself: {items:#?}");
    rig.finish().await;
}

async fn daemon_log(rig: &Rig) -> Vec<Envelope<DaemonEvent>> {
    match rig
        .client
        .request(ReadLog {
            log: LogId::Daemon,
            page: Page::OldestFirst {
                after: None,
                limit: 10_000,
            },
        })
        .await
        .unwrap()
    {
        LogPage::Daemon { events } => events,
        LogPage::Project { .. } => unreachable!(),
    }
}

async fn told(rig: &Rig, harness: HarnessId) -> (usize, usize, Vec<Actor>) {
    let log = daemon_log(rig).await;
    let blocked = log
        .iter()
        .filter(
            |e| matches!(e.event, DaemonEvent::HarnessBlocked { harness: h, .. } if h == harness),
        )
        .count();
    let still = log
        .iter()
        .filter(
            |e| matches!(e.event, DaemonEvent::HarnessStillBlocked { harness: h } if h == harness),
        )
        .count();
    let unblocked = log
        .iter()
        .filter(|e| matches!(e.event, DaemonEvent::HarnessUnblocked { harness: h } if h == harness))
        .map(|e| e.by)
        .collect();
    (blocked, still, unblocked)
}

fn blocked_since(rig: &Rig, harness: HarnessId) -> Timestamp {
    rig.client
        .with_state(|s| s.daemon.is_blocked(harness).map(|b| b.since))
        .expect("blocked")
}

async fn tried(rig: &Rig, n: usize) {
    rig.until(&format!("the project lead had {n} connections"), |p| {
        let leases: Vec<_> = p.leases().filter(|d| d.run.agent == rig.lead).collect();
        (leases.len() == n && leases.iter().all(|d| !d.state.is_live())).then_some(())
    })
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_key_refused_once_is_tried_again_and_cleared_with_no_one_and_the_lead_starts() {
    let refused = fail("key_refused");
    let rig = Rig::start_on("refused-once", &refused, &refused, args).await;
    let (cheap, dear) = (harness_of(&rig, CHEAP), harness_of(&rig, DEAR));
    let mut watch = Watch::default();
    watch.added(&rig.client.with_state(list));
    rig.client
        .send_chat(rig.project, "Hello.", vec![], None)
        .await
        .unwrap();
    let (why, items) = listed_while(&rig, "the project lead waits on both harnesses", |why| {
        why.len() == 2
            && why
                .iter()
                .all(|w| matches!(w, Incompatible::HarnessBlocked(_)))
    })
    .await;
    assert_eq!(why.len(), 2, "{why:?}");
    assert!(
        items.is_empty(),
        "a refused key needs no one yet: {items:#?}"
    );
    assert!(watch.added(&items).is_empty(), "nothing to notify");
    assert_eq!(rig.leases_of(rig.lead).len(), 2, "each refused once");

    write_turns(&rig.env, CHEAP, ANSWER);
    let since = blocked_since(&rig, cheap);
    rig.clock_to(since + Duration::from_secs(9)).await;
    assert_eq!(rig.leases_of(rig.lead).len(), 2, "no try before it is due");
    rig.clock_to(since + Duration::from_secs(10)).await;
    rig.until("the project lead reads the message and answers", |p| {
        chat_says_any(p, "Heard.").then_some(())
    })
    .await;
    rig.client
        .wait_for(WAIT, |s| s.daemon.is_blocked(cheap).is_none().then_some(()))
        .await
        .expect("the daemon clears the block");
    assert_eq!(told(&rig, cheap).await, (1, 0, vec![Actor::Daemon]));
    let items = rig.client.with_state(list);
    assert!(items.is_empty(), "{items:#?}");
    assert!(watch.added(&items).is_empty(), "nothing was ever notified");
    assert!(
        rig.client
            .with_state(|s| s.daemon.is_blocked(dear).is_some())
    );
    rig.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_refusal_that_persists_reaches_the_builder_after_the_limit_and_clears_by_itself() {
    let refused = fail("key_refused");
    let rig = Rig::start_on("refused", &refused, &refused, args).await;
    let (cheap, dear) = (harness_of(&rig, CHEAP), harness_of(&rig, DEAR));
    let mut watch = Watch::default();
    watch.added(&rig.client.with_state(list));
    rig.client
        .send_chat(rig.project, "Hello.", vec![], None)
        .await
        .unwrap();
    tried(&rig, 2).await;
    let since = blocked_since(&rig, cheap);
    assert_eq!(blocked_since(&rig, dear), since);

    let mut n = 2;
    for at in [10, 30, 70] {
        rig.clock_to(since + Duration::from_secs(at)).await;
        n += 2;
        tried(&rig, n).await;
    }
    let items = rig.client.with_state(list);
    assert!(
        items.is_empty(),
        "within the limit no one is needed: {items:#?}"
    );
    assert_eq!(told(&rig, cheap).await, (1, 0, vec![]), "no line per try");

    rig.clock_to(since + KEY_REFUSED_LIMIT).await;
    let items = until_listed(&rig, "both harnesses are listed", |items| {
        (items.len() == 2).then(|| items.to_vec())
    })
    .await;
    let added = watch.added(&items);
    assert_eq!(added.len(), 2, "each is notified: {added:#?}");
    for harness in [cheap, dear] {
        let item = items
            .iter()
            .find(|i| i.waiting.key() == Key::Harness(harness))
            .expect("listed");
        assert_eq!(item.project, None);
        assert_eq!(
            item.waiting.kind,
            WaitingKind::Harness {
                harness,
                why: Blocked::KeyRefused
            }
        );
        assert!(item.waiting.acts().is_empty(), "nothing to press");
    }
    let said = rig
        .client
        .with_state(|s| x100_client::waiting::notification(None, &s.daemon, &items[0]));
    assert!(said.1.contains("still refuses its key"), "{said:?}");
    assert!(said.1.contains("The daemon keeps trying it"), "{said:?}");
    assert_eq!(told(&rig, cheap).await, (1, 1, vec![]));

    write_turns(&rig.env, CHEAP, ANSWER);
    rig.clock_to(since + KEY_REFUSED_LIMIT + Duration::from_secs(5 * 60))
        .await;
    rig.until("the project lead reads the message and answers", |p| {
        chat_says_any(p, "Heard.").then_some(())
    })
    .await;
    gone(&rig, "the mended harness leaves", Key::Harness(cheap)).await;
    assert_eq!(told(&rig, cheap).await, (1, 1, vec![Actor::Daemon]));
    assert!(
        rig.client
            .with_state(list)
            .iter()
            .any(|i| i.waiting.key() == Key::Harness(dear)),
        "the other is still refused, and still listed"
    );
    rig.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_lead_whose_connections_failed_three_times_is_listed_until_a_turn_of_its_ends() {
    let crash = r#"
[[turn]]
when = { input_contains = "A message from the builder." }
repeat = true
steps = [{ crash = 3 }]
"#;
    let rig = Rig::start_on("crashes", crash, crash, args).await;
    disallow(&rig, DEAR).await;
    rig.client
        .send_chat(rig.project, "Hello.", vec![], None)
        .await
        .unwrap();
    let item = until_listed(
        &rig,
        "the project lead's connections failed three times",
        |items| {
            items
                .iter()
                .find(|i| {
                    matches!(&i.waiting.kind, WaitingKind::Stuck {
                    agent,
                    why: Stuck::ConnectionsFailed { retry_at: Some(_), .. },
                } if *agent == rig.lead)
                })
                .cloned()
        },
    )
    .await;
    let (task, retry_at) = rig
        .until("the project lead's retry is scheduled", |p| {
            let due = p.jobs().find_map(|j| match (&j.job.does, j.state) {
                (
                    ProjectJob::Routine(ProjectRoutine::RetryHeld { agent }),
                    JobState::Scheduled { due, .. },
                ) if *agent == rig.lead => Some(due),
                _ => None,
            })?;
            Some((p.current_task(rig.lead).map(|t| t.task.id), due))
        })
        .await;
    assert_eq!(
        item.waiting.kind,
        WaitingKind::Stuck {
            agent: rig.lead,
            why: Stuck::ConnectionsFailed {
                failures: 3,
                task,
                last: Failure::ProcessExited { code: Some(3) },
                retry_at: Some(retry_at),
            }
        }
    );
    assert_eq!(rig.leases_of(rig.lead).len(), 3, "the daemon holds it");

    write_turns(&rig.env, CHEAP, ANSWER);
    rig.client
        .send_chat(rig.project, "Try again.", vec![], None)
        .await
        .unwrap();
    gone(
        &rig,
        "a turn of the project lead's ended",
        Key::ConnectionsFailed(rig.lead),
    )
    .await;
    rig.until("the project lead answers", |p| {
        chat_says_any(p, "Heard.").then_some(())
    })
    .await;
    rig.finish().await;
}
