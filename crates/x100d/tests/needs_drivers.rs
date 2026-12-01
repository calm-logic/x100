//! What needs the builder when an agent has no driver, through the daemon as a child process on
//! the fake harness and the fake clock. Work that clears by itself is never listed, though a
//! harness the builder disallowed adds its own reason to every wait: a cool-off, a usage window
//! nearly spent, the round's end. What only the builder can clear is listed at once and leaves
//! when it is cleared: a harness whose key is refused or whose program is gone, the chief whose
//! wait for a driver passed its deadline with the builder's message unread, and the chief whose
//! drivers failed three times running.

mod common;
#[path = "handoff/rig.rs"]
mod rig;

use std::time::Duration;

use common::WAIT;
use rig::*;
use x100_client::waiting::{Across, Item, Watch};
use x100_core::agent::{AgentState, Waiting};
use x100_core::driver::{Failure, Incompatible};
use x100_core::fold::{Key, ProjectState, Stuck, WaitingKind};
use x100_core::harness::{Blocked, HarnessKind};
use x100_core::id::HarnessId;
use x100_core::job::{JobState, ProjectJob, ProjectRoutine};
use x100_core::message::Route;
use x100_core::money::Money;
use x100_core::objective::{Direction, Objective};
use x100_core::project::SettingChange;
use x100_proto::{ChangeProjectSetting, SetObjective, TryHarnessAgain};

/// The builder's message is answered, and the chief waits for the next.
const ANSWER: &str = r#"
[[turn]]
when = { input_contains = "A message from the builder." }
repeat = true
steps = [
  { call = { message = { to = "builder", body = "Heard.", attachments = [] } } },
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

/// Stops allowing `provider`'s harness in the project.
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

/// The list as it was when the chief waited for a driver for reasons `f` accepts, read from the
/// same state, so nothing can come between the two.
async fn listed_while(
    rig: &Rig,
    what: &str,
    f: impl Fn(&[Incompatible]) -> bool,
) -> (Vec<Incompatible>, Vec<Item>) {
    let (project, ceo) = (rig.project, rig.ceo);
    rig.client
        .wait_for(WAIT, |s| {
            let p = s.projects.get(&project)?;
            match &p.agent(ceo)?.state {
                AgentState::Waiting(Waiting::ForDriver(why)) if f(why) => {
                    Some((why.clone(), list(s)))
                }
                _ => None,
            }
        })
        .await
        .unwrap_or_else(|_| panic!("timed out until {what}: {:?}", rig.state().agent(ceo)))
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

fn chat_says(p: &ProjectState, words: &str) -> bool {
    p.messages()
        .any(|m| m.message.route == Route::DaemonToBuilder && m.message.body.contains(words))
}

#[tokio::test(flavor = "multi_thread")]
async fn work_that_clears_by_itself_is_not_listed_though_a_harness_is_disallowed() {
    // The cheaper provider is rate limited at once; once that is over, it reports its login's
    // window all but spent.
    let rig = Rig::start_on("queued", &fail("rate_limited"), ANSWER, args).await;
    disallow(&rig, DEAR).await;
    let mut watch = Watch::default();
    watch.added(&rig.client.with_state(list));

    rig.client
        .send_chat(rig.project, "Hello.", vec![], None)
        .await
        .unwrap();
    let (why, items) = listed_while(&rig, "the chief waits on a cool-off", |why| {
        has(why, |w| matches!(w, Incompatible::CoolingOff(_)))
    })
    .await;
    assert!(has(&why, |w| *w == Incompatible::NothingAllowed), "{why:?}");
    assert!(items.is_empty(), "a cool-off clears by itself: {items:#?}");
    assert!(watch.added(&items).is_empty(), "nothing to notify");

    // The cool-off ends; the driver's turn reports a window of its login 98% used, past where
    // the chief's turns stop.
    write_turns(
        &rig.env,
        CHEAP,
        r#"
[[turn]]
when = { input_contains = "A message from the builder." }
repeat = true
steps = [
  { windows = [{ name = "5-hour", used = 98, resets_in_secs = 3600 }] },
  { call = { message = { to = "builder", body = "Heard.", attachments = [] } } },
]
"#,
    );
    rig.clock_to(START + Duration::from_secs(11 * 60)).await;
    rig.until("the chief's turn ends", |p| {
        (p.agent(rig.ceo)?.state == AgentState::Idle && chat_says_any(p, "Heard.")).then_some(())
    })
    .await;
    rig.client
        .send_chat(rig.project, "Again.", vec![], None)
        .await
        .unwrap();
    let (why, items) = listed_while(&rig, "the chief waits on the window", |why| {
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
  { call = { set_up_project = { name = "Round", intent = "Score.", brief = "ROUND: the work." } } },
]

[[turn]]
when = { input_contains = "A task for you: SCENARIO ROUND" }
steps = [
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Set up." } } },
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
  { call = { message = { to = "builder", body = "Heard.", attachments = [] } } },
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
        (p.project()?.is_set_up() && reported && p.tasks().count() > 0).then_some(())
    })
    .await;
    disallow(&rig, DEAR).await;
    // The chief's turn on round 1 spends past the round's budget; the eval then takes a while.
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
    listed_while(&rig, "the chief's warm driver waits on the round", |why| {
        has(why, |w| matches!(w, Incompatible::RoundOver(_)))
    })
    .await;
    // Its warm driver's period ends, so its turn needs a new driver, which the disallowed harness
    // gives a reason against.
    rig.clock_to(START + Duration::from_secs(60 * 60)).await;
    let (_, items) = listed_while(&rig, "the chief waits on the round", |why| {
        has(why, |w| matches!(w, Incompatible::RoundOver(_)))
            && has(why, |w| *w == Incompatible::NothingAllowed)
    })
    .await;
    assert!(items.is_empty(), "the round ends by itself: {items:#?}");
    rig.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_refused_key_is_listed_at_once_and_the_chief_waiting_past_its_deadline_until_it_reads() {
    let refused = fail("key_refused");
    let rig = Rig::start_on("refused", &refused, &refused, args).await;
    let (cheap, dear) = (harness_of(&rig, CHEAP), harness_of(&rig, DEAR));
    rig.client
        .send_chat(rig.project, "Hello.", vec![], None)
        .await
        .unwrap();

    // Each provider refuses its key once, and is listed as itself, in no one project.
    let harnesses = until_listed(&rig, "both harnesses are blocked", |items| {
        let h: Vec<_> = items
            .iter()
            .filter_map(|i| match i.waiting.kind {
                WaitingKind::Harness { harness, why } => Some((i.project, harness, why)),
                _ => None,
            })
            .collect();
        (h.len() == 2).then_some(h)
    })
    .await;
    assert!(harnesses.contains(&(None, cheap, Blocked::KeyRefused)));
    assert!(harnesses.contains(&(None, dear, Blocked::KeyRefused)));
    let (why, items) = listed_while(&rig, "the chief waits on the blocked harnesses", |why| {
        why.iter()
            .all(|w| matches!(w, Incompatible::HarnessBlocked(_)))
    })
    .await;
    assert_eq!(why.len(), 2, "{why:?}");
    assert!(
        !items
            .iter()
            .any(|i| i.waiting.key() == Key::NoDriver(rig.ceo)),
        "the harnesses are the items, not the chief: {items:#?}"
    );
    let drivers = rig.drivers_of(rig.ceo).len();
    assert_eq!(drivers, 2, "a blocked harness is not tried again by itself");

    // A day on, its wait passes its deadline: nothing is given up, the message is still unread,
    // and the builder is told.
    rig.clock_to(START + Duration::from_secs(25 * 3600)).await;
    let late = until_listed(&rig, "the chief waited too long", |items| {
        items
            .iter()
            .find(|i| i.waiting.key() == Key::WaitedTooLong(rig.ceo))
            .cloned()
    })
    .await;
    assert_eq!(late.project, Some(rig.project));
    let WaitingKind::Stuck {
        why: Stuck::WaitedTooLong { why },
        ..
    } = late.waiting.kind
    else {
        unreachable!()
    };
    assert!(
        why.iter()
            .all(|w| matches!(w, Incompatible::HarnessBlocked(_)))
    );
    let p = rig.state();
    assert!(
        matches!(
            p.agent(rig.ceo).unwrap().state,
            AgentState::Waiting(Waiting::ForDriver(_))
        ),
        "it goes on waiting"
    );
    assert!(p.agent(rig.ceo).unwrap().inbox.waiting().next().is_some());
    assert!(
        chat_says(&p, "The chief has waited for a driver past its deadline"),
        "the chat says so"
    );
    // Each harness by its name, as the list names it, not by its id.
    let said: Vec<&str> = p
        .messages()
        .filter(|m| m.message.route == Route::DaemonToBuilder)
        .map(|m| m.message.body.as_str())
        .filter(|b| b.starts_with("The chief has waited for a driver past its deadline"))
        .collect();
    assert_eq!(said.len(), 1, "{said:?}");
    for name in [CHEAP, DEAR] {
        assert!(
            said[0].contains(&format!(
                "{name} cannot be used until the builder acts on it"
            )),
            "{said:?}"
        );
    }
    assert!(!said[0].contains("hns_"), "{said:?}");

    // The builder fixes the cheaper provider's key and says to try it again.
    write_turns(&rig.env, CHEAP, ANSWER);
    rig.client
        .request(TryHarnessAgain { harness: cheap })
        .await
        .unwrap();
    gone(&rig, "the fixed harness leaves", Key::Harness(cheap)).await;
    rig.until("the chief reads the message and answers", |p| {
        chat_says_any(p, "Heard.").then_some(())
    })
    .await;
    gone(
        &rig,
        "the chief found a driver",
        Key::WaitedTooLong(rig.ceo),
    )
    .await;
    assert!(
        rig.client
            .with_state(list)
            .iter()
            .any(|i| i.waiting.key() == Key::Harness(dear)),
        "the other is still blocked"
    );
    // Trying a harness that is not blocked is refused.
    let refused = rig
        .client
        .request(TryHarnessAgain { harness: cheap })
        .await
        .unwrap_err();
    assert!(refused.to_string().contains("not blocked"), "{refused}");
    rig.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_chief_whose_drivers_failed_three_times_is_listed_until_a_turn_of_its_ends() {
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
    // Listed once the daemon holds it, with when it tries again by itself.
    let item = until_listed(&rig, "the chief's drivers failed three times", |items| {
        items
            .iter()
            .find(|i| {
                matches!(&i.waiting.kind, WaitingKind::Stuck {
                    agent,
                    why: Stuck::DriversFailed { retry_at: Some(_), .. },
                } if *agent == rig.ceo)
            })
            .cloned()
    })
    .await;
    let (task, retry_at) = rig
        .until("the chief's retry is scheduled", |p| {
            let due = p.jobs().find_map(|j| match (&j.job.does, j.state) {
                (
                    ProjectJob::Routine(ProjectRoutine::RetryDrivers { agent }),
                    JobState::Scheduled { due, .. },
                ) if *agent == rig.ceo => Some(due),
                _ => None,
            })?;
            Some((p.current_task(rig.ceo).map(|t| t.task.id), due))
        })
        .await;
    assert_eq!(
        item.waiting.kind,
        WaitingKind::Stuck {
            agent: rig.ceo,
            why: Stuck::DriversFailed {
                failures: 3,
                task,
                last: Failure::ProcessExited { code: Some(3) },
                retry_at: Some(retry_at),
            }
        }
    );
    assert_eq!(rig.drivers_of(rig.ceo).len(), 3, "the daemon holds it");

    // The harness is mended; the builder writes again, and the chief's turn goes through.
    write_turns(&rig.env, CHEAP, ANSWER);
    rig.client
        .send_chat(rig.project, "Try again.", vec![], None)
        .await
        .unwrap();
    gone(
        &rig,
        "a turn of the chief's ended",
        Key::DriversFailed(rig.ceo),
    )
    .await;
    rig.until("the chief answers", |p| {
        chat_says_any(p, "Heard.").then_some(())
    })
    .await;
    rig.finish().await;
}
