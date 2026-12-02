//! A prompt longer than the model's context window is the run's problem, not the provider's or
//! the login's: it holds no usage window and cools nothing off. The next driver prefers a model
//! with a larger window. With none, it is given a shorter prompt, so the same model never gets the
//! same prompt again, and after three refusals in a row the agent is held, its task still with it.
//!
//! The same bound holds for a usage limit whose hold does not keep its pair out, and a turn's
//! inbox items are held to a share of the window, the rest waiting for the next turn.

mod common;

use common::*;
use x100_core::capacity::{Account, UsageWindow};
use x100_core::driver::{DriverState, Failure};
use x100_core::event::DaemonEvent;
use x100_core::fold::{DriverRecord, ProjectState, Stuck, WaitingKind};
use x100_core::harness::Login;
use x100_core::harness::ProviderFailure;
use x100_core::id::{AgentId, TaskId};
use x100_core::job::{JobState, ProjectJob, ProjectRoutine};
use x100_core::money::Percent;
use x100_core::party::Actor;
use x100_core::task::{Outcome, TaskEvent, TaskState};
use x100_core::time::Clock;
use x100_core::transcript::Item;

const LOGIN: &str = "/home/builder/.claude";
const REFUSED: &str = "Prompt is too long";

/// A subscription harness whose only model, "narrow", refuses Dev's every prompt as too long.
fn narrow() -> String {
    format!(
        r#"
[harness]
name = "fake-subscription"

[[model]]
model = "narrow"
tier = "mid"
context_window = 100000
efforts = ["low", "medium", "high"]
price = {{ input = 1.0, output = 5.0 }}

[[turn]]
when = {{ start_pack_contains = "ROLE: Dev\n" }}
repeat = true
steps = [{{ fail = "prompt_too_long", detail = "{REFUSED}" }}]
{TURNS}"#
    )
}

/// Another harness with a model of the same window, cheaper than one with a window four times
/// as large. Either finishes Dev's work.
const OTHERS: &str = r#"
[harness]
name = "fake-others"

[[model]]
model = "same-window"
tier = "mid"
context_window = 100000
efforts = ["low", "medium", "high"]
price = { input = 2.0, output = 6.0 }

[[model]]
model = "wide"
tier = "mid"
context_window = 400000
efforts = ["low", "medium", "high"]
price = { input = 6.0, output = 20.0 }

[[turn]]
when = { start_pack_contains = "ROLE: Dev\n", input_contains = "A task for you" }
repeat = true
steps = [{ call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Done." } } }]

[[turn]]
when = { start_pack_contains = "ROLE: Dev\n", input_contains = "Read this too." }
repeat = true
steps = [{ text = "The comment came on my next turn." }]
"#;

const TURNS: &str = r#"
[[turn]]
when = { start_pack_contains = "ROLE: Chief\n", input_contains = "Start: " }
steps = [
  { call = { form_team = { leads = [{ role = "Dev", charter = "Does the work.", effort = { min = "low", max = "high" }, budget = 1000000 }] } }, save = "team" },
  { call = { delegate = { to = { child = "{{team.Dev}}" }, task = { new = { title = "{{input:Start}}", ask = "As named.", attachments = [] } }, effort = "low" } }, save = "dev" },
  { call = { wait = { on = { report = "{{dev.task}}" }, task = "{{input:Current task}}", progress = { note = "Handed to Dev.", done = 10 } } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Chief\n" }
repeat = true
steps = [{ text = "Noted." }]
"#;

async fn world(others: bool) -> World {
    let script = narrow();
    let key = format!("{OTHERS}{TURNS}");
    let providers = [key.as_str()];
    let mut setup = Setup::new(&script);
    setup.logins = &[(0, LOGIN)];
    let only_narrow = [0];
    if others {
        setup.providers = &providers;
    } else {
        setup.allowed = Some(&only_narrow);
    }
    World::new(setup).await
}

fn devs(s: &ProjectState) -> Vec<&DriverRecord> {
    let dev = s.agents().find(|a| a.role == "Dev").unwrap();
    dev.drivers.iter().filter_map(|d| s.driver(*d)).collect()
}

/// Dev, once the daemon holds it, with the task it is on: its retry is in the log.
fn held_dev(s: &ProjectState) -> Option<(AgentId, TaskId)> {
    let dev = s.agents().find(|a| a.role == "Dev")?.id;
    s.jobs().find(|j| {
        matches!((&j.job.does, j.state), (
            ProjectJob::Routine(ProjectRoutine::RetryDrivers { agent }),
            JobState::Scheduled { .. },
        ) if *agent == dev)
    })?;
    Some((dev, s.current_task(dev)?.task.id))
}

/// Dev is listed as held with `failures` failures and `last`, and its task stays in progress.
fn listed_held(w: &World, failures: u32, last: Failure) {
    let s = w.state();
    let (dev, task) = held_dev(&s).expect("Dev is held");
    assert!(
        !w.log().iter().any(|e| matches!(&e.event,
            x100_core::event::ProjectEvent::Task { task: t, event: TaskEvent::Reported(_) } if *t == task)),
        "a driver failing reports nothing"
    );
    // Its driver never got through a turn: the task stays with Dev, started or not.
    assert!(matches!(&s.task(task).unwrap().state,
        TaskState::Pending(a) | TaskState::InProgress(a) if a.assignee == dev));
    let listed: Vec<_> = s
        .waiting()
        .into_iter()
        .filter(|i| i.agent() == Some(dev))
        .map(|i| i.kind)
        .collect();
    let retry_at = s.jobs().find_map(|j| match (&j.job.does, j.state) {
        (
            ProjectJob::Routine(ProjectRoutine::RetryDrivers { .. }),
            JobState::Scheduled { due, .. },
        ) => Some(due),
        _ => None,
    });
    assert_eq!(
        listed,
        vec![WaitingKind::Stuck {
            agent: dev,
            why: Stuck::DriversFailed {
                failures,
                task: Some(task),
                last,
                retry_at,
            },
        }]
    );
}

fn refused(d: &DriverRecord) -> bool {
    matches!(&d.state, DriverState::Failed(Failure::PromptTooLong { detail }) if detail == REFUSED)
}

/// Nothing about the provider or the login failed, so nothing of either is held.
fn nothing_held(w: &World) {
    w.daemon.with_state(|d| {
        assert!(
            d.windows(&Account::Login(Login(LOGIN.into()))).is_empty(),
            "no usage window is recorded for the login"
        );
        assert!(d.cool_offs().is_empty(), "nothing cools off");
        assert!(d.blocked().next().is_none(), "no harness is blocked");
    });
}

#[tokio::test(flavor = "multi_thread")]
async fn a_prompt_too_long_holds_nothing_and_the_next_driver_has_a_wider_window() {
    let w = world(true).await;
    w.send("Start: big-prompt").await;
    w.until("Dev reports its task completed", |s| {
        s.tasks().any(|t| {
            t.task.title == "big-prompt"
                && matches!(&t.state, TaskState::InReview(_, r, _) if r.outcome == Outcome::Completed)
        })
    })
    .await;
    w.settle().await;
    let s = w.state();
    let ds = devs(&s);
    assert_eq!(ds.len(), 2, "one driver refused, one took over");
    assert_eq!(ds[0].driver.model.0, "narrow");
    assert!(refused(ds[0]), "{:?}", ds[0].state);
    // The cheaper model has the same window as the one that refused, so the wider one is taken.
    assert_eq!(ds[1].driver.harness, w.harnesses[1]);
    assert_eq!(ds[1].driver.model.0, "wide");
    nothing_held(&w);
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn with_no_wider_model_each_driver_gets_less_and_the_third_refusal_holds_the_agent() {
    let w = world(false).await;
    w.send("Start: too-big").await;
    w.until("Dev is held", |s| held_dev(s).is_some()).await;
    // Asked once the hold is in the log, the loop answers after it acted on the third refusal.
    w.orch.drivers_running(w.project).await;
    let s = w.state();
    let ds = devs(&s);
    assert_eq!(ds.len(), 3, "three refusals, and no fourth driver");
    assert!(ds.iter().all(|d| refused(d)), "every driver was refused");
    assert!(ds.iter().all(|d| d.driver.model.0 == "narrow"));
    let DriverState::Failed(last) = ds[2].state.clone() else {
        panic!("{:?}", ds[2].state);
    };
    assert!(last.is_prompt_too_long(), "{last:?}");
    // Its task stays with it, and the builder's list shows it held with the last refusal.
    listed_held(&w, 3, last);

    // The same model is never given the same prompt: each start pack is shorter than the last.
    let dev = s.agents().find(|a| a.role == "Dev").unwrap().id;
    let packs: Vec<usize> = w
        .store
        .transcripts
        .read(dev, None, 1_000)
        .unwrap()
        .into_iter()
        .filter_map(|(_, e)| match e.item {
            Item::StartPack { text } => Some(text.len()),
            _ => None,
        })
        .collect();
    assert_eq!(packs.len(), 3, "{packs:?}");
    assert!(
        packs.windows(2).all(|p| p[1] < p[0]),
        "each pack is shorter than the one before: {packs:?}"
    );
    nothing_held(&w);
    w.finish().await;
}

/// A subscription harness whose only model stops Dev's every turn on a usage limit.
fn limited() -> String {
    format!(
        r#"
[harness]
name = "fake-subscription"

[[model]]
model = "narrow"
tier = "mid"
context_window = 100000
efforts = ["low", "medium", "high"]
price = {{ input = 1.0, output = 5.0 }}

[[turn]]
when = {{ start_pack_contains = "ROLE: Dev\n" }}
repeat = true
steps = [{{ fail = "usage_limit", detail = "You've hit your 5-hour limit \u00b7 resets in 5 hours" }}]
{TURNS}"#
    )
}

#[tokio::test(flavor = "multi_thread")]
async fn a_limit_whose_hold_did_not_keep_its_pair_out_counts_and_holds_the_agent() {
    let script = limited();
    let only = [0];
    let mut setup = Setup::new(&script);
    setup.logins = &[(0, LOGIN)];
    setup.allowed = Some(&only);
    let w = World::new(setup).await;
    w.send("Start: held").await;
    // Each time the limit holds the login, a report of the account's real usage replaces it, as
    // another driver's status line did on 2026-11-30, and the same pair is let back in.
    for n in 1..=4 {
        w.until("Dev's next driver stopped on the limit", |s| {
            s.agents()
                .find(|a| a.role == "Dev")
                .is_some_and(|a| a.drivers.len() == n)
                && devs(s)
                    .iter()
                    .all(|d| matches!(d.state, DriverState::Failed(_)))
        })
        .await;
        if n == 4 {
            break;
        }
        w.daemon
            .append(
                Actor::Daemon,
                DaemonEvent::UsageReported {
                    account: Account::Login(Login(LOGIN.into())),
                    windows: vec![UsageWindow {
                        name: "5-hour".into(),
                        used: Percent::new(40).unwrap(),
                        resets_at: Some(w.clock.now() + std::time::Duration::from_secs(5 * 3600)),
                        models: None,
                    }],
                    limit: None,
                    backoff: None,
                },
            )
            .unwrap();
        w.orch.reconsider();
    }
    w.until("Dev is held", |s| held_dev(s).is_some()).await;
    w.orch.drivers_running(w.project).await;
    let s = w.state();
    // The first limit held as a limit should; the three after it came while its hold was
    // supposed to last, so they counted, and the third of them held Dev.
    let ds = devs(&s);
    assert_eq!(ds.len(), 4, "no fifth driver");
    let limits: Vec<Failure> = ds
        .iter()
        .map(|d| match &d.state {
            DriverState::Failed(f) => f.clone(),
            other => panic!("{other:?}"),
        })
        .collect();
    assert!(
        limits.iter().all(|f| matches!(
            f,
            Failure::Error {
                provider: Some(ProviderFailure::UsageLimit { .. }),
                ..
            }
        )),
        "{limits:?}"
    );
    // Held, it is listed with all four and the last limit, and its task stays with it.
    listed_held(&w, 4, limits[3].clone());
    w.finish().await;
}

/// A model with a window so small that Dev's task, or the chief's comment on it, fills a turn's
/// share of it. The chief stops at the gate once Dev is on the team, so the test can hold Dev's
/// first turn until both have reached it: the task and the comment go to its one driver for the
/// task.
const SMALL: &str = r#"
[harness]
name = "fake-small"

[[model]]
model = "small-window"
tier = "mid"
context_window = 2000
efforts = ["low", "medium", "high"]
price = { input = 1.0, output = 5.0 }

[[turn]]
when = { start_pack_contains = "ROLE: Dev\n", input_contains = "did not fit in this turn" }
repeat = true
steps = [
  { text = "One waits for my next turn." },
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Done." } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Dev\n", input_contains = "A task for you" }
repeat = true
steps = [{ call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Done." } } }]

[[turn]]
when = { start_pack_contains = "ROLE: Dev\n", input_contains = "Read this too." }
repeat = true
steps = [{ text = "The comment came on my next turn." }]

[[turn]]
when = { start_pack_contains = "ROLE: Chief\n", input_contains = "Start: " }
steps = [
  { call = { form_team = { leads = [{ role = "Dev", charter = "Does the work.", effort = { min = "low", max = "high" }, budget = 1000000 }] } }, save = "team" },
  { run = "until [ -e '@GATE@' ]; do sleep 0.02; done" },
  { call = { delegate = { to = { child = "{{team.Dev}}" }, task = { new = { title = "first", ask = "ASK", attachments = [] } }, effort = "low" } }, save = "one" },
  { call = { comment = { on = "{{one.task}}", body = "Read this too. ASK" } } },
  { call = { wait = { on = { report = "{{one.task}}" }, task = "{{input:Current task}}", progress = { note = "Handed to Dev.", done = 10 } } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Chief\n" }
repeat = true
steps = [{ text = "Noted." }]
"#;

#[tokio::test(flavor = "multi_thread")]
async fn an_item_that_does_not_fit_in_a_turn_waits_for_the_next_and_is_not_lost() {
    // The task's ask alone, and the comment on it alone, is longer than a quarter of the
    // 2,000-token window.
    let gates = tempfile::tempdir().unwrap();
    let gate = gates.path().join("gate");
    let script = SMALL
        .replace("ASK", &"Read the whole of it. ".repeat(120))
        .replace("@GATE@", &gate.to_string_lossy());
    let w = World::new(Setup::new(&script)).await;
    w.send("Start: two").await;
    w.until("Dev is on the team", |s| {
        s.agents().any(|a| a.role == "Dev")
    })
    .await;
    // Paused, Dev starts no turn while the chief's running turn hands it the task and comments.
    w.orch.pause(w.project).await.expect("paused");
    std::fs::write(&gate, "").unwrap();
    w.until("the task and the comment wait for Dev", |s| {
        s.agents()
            .find(|a| a.role == "Dev")
            .is_some_and(|a| a.inbox.waiting().count() == 2)
    })
    .await;
    w.orch.resume(w.project).await.expect("resumed");
    // Given the state the wait holds, which it must not take again.
    let dev_said = |s: &ProjectState, what: &str| {
        let Some(dev) = s.agents().find(|a| a.role == "Dev").map(|a| a.id) else {
            return false;
        };
        w.store
            .transcripts
            .read(dev, None, 1_000)
            .unwrap()
            .into_iter()
            .any(|(_, e)| matches!(e.item, Item::Text { text } if text == what))
    };
    w.until("Dev reports the task and reads the comment", |s| {
        s.tasks().any(|t| {
            t.task.title == "first"
                && matches!(&t.state, TaskState::InReview(_, r, _) if r.outcome == Outcome::Completed)
        }) && dev_said(s, "The comment came on my next turn.")
    })
    .await;
    let s = w.state();
    let dev = s.agents().find(|a| a.role == "Dev").unwrap().id;
    let said: Vec<String> = w
        .store
        .transcripts
        .read(dev, None, 1_000)
        .unwrap()
        .into_iter()
        .filter_map(|(_, e)| match e.item {
            Item::Text { text } => Some(text),
            _ => None,
        })
        .collect();
    assert!(
        said.iter().any(|t| t == "One waits for my next turn."),
        "the first turn said an item waited: {said:?}"
    );
    w.finish().await;
}
