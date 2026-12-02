//! R17: continuous driver sessions and prompt caching.
//!
//! Checks session resume after warm-slot eviction (and fallback to cold start when resume fails,
//! or fresh start once the prompt cache expires), observed one-hour prompt cache TTL extension,
//! and static/volatile start pack separation end to end through the orchestrator.

mod common;

use std::time::Duration;

use common::*;
use x100_core::driver::{DriverState, EndReason, RetireReason, StartReason};
use x100_core::event::DaemonEvent;
use x100_core::fold::{DriverRecord, ProjectState};
use x100_core::id::AgentId;
use x100_core::party::Actor;
use x100_core::task::TaskState;

fn agent(s: &ProjectState, role: &str) -> AgentId {
    s.agents()
        .find(|a| a.role == role)
        .unwrap_or_else(|| panic!("no agent {role}"))
        .id
}

fn drivers(s: &ProjectState, of: AgentId) -> Vec<&DriverRecord> {
    s.agent(of)
        .unwrap()
        .drivers
        .iter()
        .filter_map(|id| s.driver(*id))
        .collect()
}

fn done(s: &ProjectState, title: &str) -> bool {
    s.tasks()
        .any(|t| t.task.title == title && matches!(t.state, TaskState::Done(..)))
}

/// A script where the chief forms a Dev lead, delegates a task, waits on its report, reviews it
/// and reports the builder's task,
/// distinguishing resumed from fresh starts via `when.resumed`.
fn resume_script(fail_resume: bool) -> String {
    format!(
        r#"
[harness]
name = "fake-resume"
fail_resume = {fail_resume}

[[model]]
model = "small"
context_window = 200000
cache_lifetime_secs = 300
efforts = ["low", "medium", "high"]
price = {{ input = 1.0, output = 5.0, cache_read = 0.1 }}

[[turn]]
when = {{ system_pack_contains = "ROLE: Chief\n", initial_context_contains = "YOUR MEMORY:", input_contains = "Start: ", resumed = false }}
steps = [
  {{ usage = {{ input = 1000, output = 100, cache_write_short = 500 }} }},
  {{ call = {{ form_team = {{ leads = [{{ role = "Dev", charter = "Builds.", effort = {{ min = "low", max = "high" }}, budget = 1000000 }}] }} }}, save = "team" }},
  {{ call = {{ delegate = {{ to = {{ child = "{{{{team.Dev}}}}" }}, task = {{ new = {{ title = "{{{{input:Start}}}}", ask = "Build it.", attachments = [] }} }}, effort = "low" }} }}, save = "dev" }},
  {{ call = {{ wait = {{ on = {{ report = "{{{{dev.task}}}}" }}, task = "{{{{input:Current task}}}}", progress = {{ note = "With Dev.", done = 10 }} }} }} }},
]

[[turn]]
when = {{ system_pack_contains = "ROLE: Chief\n", input_contains = "Report on: ", resumed = true }}
repeat = true
steps = [
  {{ usage = {{ input = 100, output = 50, cache_read = 1400 }} }},
  {{ call = {{ review = {{ task = "{{{{input:Report on}}}}", verdict = "accept" }} }} }},
  {{ call = {{ report = {{ task = "{{{{input:Current task}}}}", outcome = "completed", summary = "Built." }} }} }},
]

[[turn]]
when = {{ system_pack_contains = "ROLE: Chief\n", input_contains = "Report on: ", resumed = false }}
repeat = true
steps = [
  {{ usage = {{ input = 1200, output = 50, cache_read = 0 }} }},
  {{ call = {{ review = {{ task = "{{{{input:Report on}}}}", verdict = "accept" }} }} }},
  {{ call = {{ report = {{ task = "{{{{input:Current task}}}}", outcome = "completed", summary = "Built." }} }} }},
]

[[turn]]
when = {{ system_pack_contains = "ROLE: Dev\n" }}
repeat = true
steps = [
  {{ usage = {{ input = 800, output = 100, cache_read = 200 }} }},
  {{ call = {{ report = {{ task = "{{{{input:Task}}}}", outcome = "completed", summary = "Built." }} }} }},
]
"#
    )
}

/// The same, with the chief's context past the daemon's share of its window as it waits: its
/// evicted session is not resumed, since the resumed turn would start past the share.
#[tokio::test(flavor = "multi_thread")]
async fn a_warm_driver_past_the_share_evicted_on_slot_pressure_starts_fresh() {
    let first = "{ usage = { input = 1000, output = 100, cache_write_short = 500 } },";
    let script =
        resume_script(false).replacen(first, &format!("{first} {{ context = 120000 }},"), 1);
    let w = World::new(Setup::new(&script)).await;
    w.daemon
        .append(
            Actor::Builder,
            DaemonEvent::MachineCapSet {
                machine: MACHINE,
                cap: 1,
            },
        )
        .unwrap();

    w.send("Start: first").await;
    w.until("first task is done", |s| done(s, "first")).await;
    w.settle().await;

    let s = w.state();
    let ceo_ds = drivers(&s, s.project().unwrap().ceo);
    assert_eq!(ceo_ds.len(), 2, "chief evicted, then started again");
    assert_eq!(
        ceo_ds[0].state,
        DriverState::Ended(EndReason::Retired(RetireReason::SlotNeeded)),
    );
    assert!(
        !matches!(ceo_ds[1].driver.why, StartReason::Resumed { .. }),
        "{:?}",
        ceo_ds[1].driver.why
    );
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn warm_driver_is_evicted_on_slot_pressure_and_resumes_before_cache_expiry() {
    let script = resume_script(false);
    let w = World::new(Setup::new(&script)).await;
    w.daemon
        .append(
            Actor::Builder,
            DaemonEvent::MachineCapSet {
                machine: MACHINE,
                cap: 1,
            },
        )
        .unwrap();

    w.send("Start: first").await;
    w.until("first task is done", |s| done(s, "first")).await;
    w.settle().await;

    let s = w.state();
    let ceo = s.project().unwrap().ceo;
    let dev = agent(&s, "Dev");
    let ceo_ds = drivers(&s, ceo);
    let dev_ds = drivers(&s, dev);
    assert_eq!(ceo_ds.len(), 2, "chief evicted then resumed");
    assert_eq!(
        ceo_ds[0].state,
        DriverState::Ended(EndReason::Retired(RetireReason::SlotNeeded)),
    );
    assert_eq!(
        ceo_ds[1].driver.why,
        StartReason::Resumed {
            from: ceo_ds[0].driver.id,
        }
    );
    // The resumed turn matched `resumed = true` and emitted 1400 cache_read tokens.
    assert_eq!(ceo_ds[1].spent.usage.cache_read, 1400);
    assert_eq!(
        dev_ds[0].state,
        DriverState::Ended(EndReason::Retired(RetireReason::SlotNeeded)),
    );
    // BudgetView.cache reflects both cold and resumed starts plus hit rate.
    let cache = s.budget().unwrap().cache;
    assert_eq!(cache.resumed_starts, 1);
    assert_eq!(cache.cold_starts, 2);
    assert!(cache.hit_rate.is_some());
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn failed_session_resume_falls_back_to_fresh_cold_start() {
    let script = resume_script(true);
    let w = World::new(Setup::new(&script)).await;
    w.daemon
        .append(
            Actor::Builder,
            DaemonEvent::MachineCapSet {
                machine: MACHINE,
                cap: 1,
            },
        )
        .unwrap();

    w.send("Start: fallback").await;
    w.until("fallback task finishes despite resume error", |s| {
        done(s, "fallback")
    })
    .await;
    w.settle().await;

    let s = w.state();
    let ceo = s.project().unwrap().ceo;
    let ceo_ds = drivers(&s, ceo);
    assert_eq!(ceo_ds.len(), 2);
    // The fallback ran with `resumed = false` so it emitted 0 cache_read tokens and succeeded.
    assert_eq!(ceo_ds[1].spent.usage.cache_read, 0);
    assert_eq!(ceo_ds[1].spent.usage.input, 1200);
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn evicted_session_starts_fresh_once_cache_expires() {
    // Dev takes no immediate report so we can advance the clock past the 5m cache TTL before
    // the chief wakes again.
    let script = r#"
[harness]
name = "fake-expire"

[[model]]
model = "small"
context_window = 200000
cache_lifetime_secs = 300
efforts = ["low", "medium", "high"]
price = { input = 1.0, output = 5.0 }

[[turn]]
when = { system_pack_contains = "ROLE: Chief\n", input_contains = "Start: ", resumed = false }
steps = [
  { call = { form_team = { leads = [{ role = "Dev", charter = "Builds.", effort = { min = "low", max = "high" }, budget = 1000000 }] } }, save = "team" },
  { call = { delegate = { to = { child = "{{team.Dev}}" }, task = { new = { title = "{{input:Start}}", ask = "Build it.", attachments = [] } }, effort = "low" } }, save = "dev" },
  { call = { wait = { on = { report = "{{dev.task}}" }, task = "{{input:Current task}}", progress = { note = "With Dev.", done = 10 } } } },
]

[[turn]]
when = { system_pack_contains = "ROLE: Chief\n", input_contains = "Ping", resumed = false }
repeat = true
steps = [{ text = "Fresh start." }]

[[turn]]
when = { system_pack_contains = "ROLE: Dev\n" }
repeat = true
steps = [
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Done." } } },
]

[[turn]]
when = { system_pack_contains = "ROLE: Chief\n", input_contains = "Report on: " }
repeat = true
steps = [
  { call = { review = { task = "{{input:Report on}}", verdict = "accept" } } },
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "Built." } } },
]
"#;
    let w = World::new(Setup::new(script)).await;
    w.daemon
        .append(
            Actor::Builder,
            DaemonEvent::MachineCapSet {
                machine: MACHINE,
                cap: 1,
            },
        )
        .unwrap();

    w.send("Start: first").await;
    w.until("first task is done", |s| done(s, "first")).await;
    w.settle().await;
    // Advance past the 5m cache lifetime so the chief's warm driver expires rather than resuming.
    w.clock_to(START + Duration::from_secs(600)).await;
    let ceo = w.state().project().unwrap().ceo;
    w.until("chief's warm driver retires after cache expires", |s| {
        drivers(s, ceo).last().is_some_and(|d| {
            d.state == DriverState::Ended(EndReason::Retired(RetireReason::WarmTooLong))
        })
    })
    .await;
    w.say("Ping").await;
    w.until("chief starts a fresh third driver", |s| {
        drivers(s, ceo).len() >= 3 && drivers(s, ceo)[2].state == DriverState::Warm
    })
    .await;
    let s = w.state();
    assert!(
        !matches!(drivers(&s, ceo)[2].driver.why, StartReason::Resumed { .. }),
        "expired cache starts fresh, not resumed: {:?}",
        drivers(&s, ceo)[2].driver.why
    );
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn observed_long_cache_write_extends_warm_lifetime_to_one_hour() {
    let script = r#"
[harness]
name = "fake-long-cache"

[[model]]
model = "small"
context_window = 200000
cache_lifetime_secs = 300
efforts = ["low", "medium", "high"]
price = { input = 1.0, output = 5.0, cache_read = 0.1, cache_write_long = 2.0 }

[[turn]]
when = { system_pack_contains = "ROLE: Chief\n" }
repeat = true
steps = [
  { usage = { input = 500, output = 50, cache_write_long = 1000 } },
  { call = { message = { to = "builder", body = "pong", attachments = [] } } },
]
"#;
    let w = World::new(Setup::new(script)).await;
    let ceo = w.state().project().unwrap().ceo;

    w.say("First ping").await;
    w.until("chief finishes turn 1", |s| {
        drivers(s, ceo)
            .first()
            .is_some_and(|d| d.state == DriverState::Warm && d.turns == 1)
    })
    .await;

    // 15 minutes is past the 5m published cache lifetime, yet well within the observed 1h TTL.
    w.clock_to(START + Duration::from_secs(15 * 60)).await;
    w.settle().await;
    assert_eq!(
        drivers(&w.state(), ceo)[0].state,
        DriverState::Warm,
        "driver stays warm past 5m after reporting cache_write_long"
    );

    w.say("Second ping").await;
    w.until("chief reuses the same warm driver on turn 2", |s| {
        let ds = drivers(s, ceo);
        ds.len() == 1 && ds[0].state == DriverState::Warm && ds[0].turns == 2
    })
    .await;

    // Advance past 60m from the second turn (15m + 61m = 76m): now it retires WarmTooLong.
    w.clock_to(START + Duration::from_secs(76 * 60)).await;
    w.until("driver retires once 1h cache expires", |s| {
        drivers(s, ceo)[0].state
            == DriverState::Ended(EndReason::Retired(RetireReason::WarmTooLong))
    })
    .await;
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn chief_keeps_builder_selected_model_and_effort_across_followup_turns() {
    use x100_core::effort::Effort;
    use x100_core::harness::ModelName;

    let turns = r#"
[[turn]]
when = { system_pack_contains = "ROLE: Chief\n", input_contains = "Start: " }
steps = [
  { call = { form_team = { leads = [{ role = "Dev", charter = "Builds.", effort = { min = "low", max = "high" }, budget = 1000000 }] } }, save = "team" },
  { call = { delegate = { to = { child = "{{team.Dev}}" }, task = { new = { title = "{{input:Start}}", ask = "Build it.", attachments = [] } }, effort = "low" } }, save = "dev" },
  { call = { wait = { on = { report = "{{dev.task}}" }, task = "{{input:Current task}}", progress = { note = "With Dev.", done = 10 } } } },
]

[[turn]]
when = { system_pack_contains = "ROLE: Chief\n", input_contains = "Report on: " }
repeat = true
steps = [
  { call = { review = { task = "{{input:Report on}}", verdict = "accept" } } },
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "Built." } } },
]

[[turn]]
when = { system_pack_contains = "ROLE: Chief\n", input_contains = "Auto ping" }
repeat = true
steps = [
  { call = { message = { to = "builder", body = "Back on auto.", attachments = [] } } },
]

[[turn]]
when = { system_pack_contains = "ROLE: Dev\n" }
repeat = true
steps = [
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Built." } } },
]
"#;
    let cheap = format!(
        r#"
[harness]
name = "fake-cheap"

[[model]]
model = "cheap"
context_window = 200000
cache_lifetime_secs = 300
efforts = ["low", "medium", "high"]
price = {{ input = 1.0, output = 5.0 }}
{turns}"#
    );
    let dear = format!(
        r#"
[harness]
name = "fake-dear"

[[model]]
model = "dear"
context_window = 200000
cache_lifetime_secs = 300
efforts = ["low", "medium", "high"]
price = {{ input = 5.0, output = 25.0 }}
{turns}"#
    );

    let providers = [dear.as_str()];
    let mut setup = Setup::new(&cheap);
    setup.providers = &providers;
    let w = World::new(setup).await;
    // Cap to 1 warm driver so Chief is evicted while Dev works and must start a fresh driver for
    // the non-message Report turn.
    w.daemon
        .append(
            Actor::Builder,
            DaemonEvent::MachineCapSet {
                machine: MACHINE,
                cap: 1,
            },
        )
        .unwrap();

    // Open a builder task and send the chat message with an explicit model and effort.
    let task = x100_core::id::TaskId::new(x100_core::id::Ulid::from_parts(
        START.as_millis(),
        0x571c_cafe,
    ));
    let ceo = w.state().project().unwrap().ceo;
    w.store
        .log
        .append(
            Actor::Agent(ceo),
            x100_core::event::ProjectEvent::TaskOpened {
                task: x100_core::task::Task {
                    id: task,
                    title: "Start: sticky".into(),
                    ask: "Start: sticky".into(),
                    part: None,
                    raised_by: x100_core::party::Party::Agent(ceo),
                    attachments: vec![],
                    parent: None,
                    serves: None,
                    also_serves: vec![],
                    spec_ids: vec![],
                    codebases: vec![],
                },
                opening: x100_core::task::Opening::Delegated(x100_core::task::Assignment {
                    delegator: x100_core::party::Party::Builder,
                    assignee: ceo,
                    effort: Effort::High,
                    models: vec![],
                    parent_tier: None,
                    handed_from: None,
                }),
            },
        )
        .unwrap();
    w.orch
        .send_chat_with(
            w.project,
            "Start: sticky".into(),
            vec![],
            None,
            Some(x100_core::message::ChatPick {
                model: Some(ModelName("dear".into())),
                effort: Some(Effort::High),
                fix_subagents: false,
            }),
        )
        .await
        .expect("message sent with explicit model");
    // The project keeps the pick, for every client to read.
    assert_eq!(
        w.state().project().unwrap().chat_pick,
        Some(x100_core::message::ChatPick {
            model: Some(ModelName("dear".into())),
            effort: Some(Effort::High),
            fix_subagents: false,
        })
    );

    w.until("sticky task finishes", |s| done(s, "sticky")).await;
    w.settle().await;

    let s = w.state();
    let ceo_ds = drivers(&s, ceo);
    assert!(
        ceo_ds.len() >= 2,
        "chief ran both initial message turn and followup report turn: {ceo_ds:?}"
    );
    for d in &ceo_ds {
        assert_eq!(
            d.driver.model,
            ModelName("dear".into()),
            "chief must keep the builder's chosen model on followup turns"
        );
        assert_eq!(
            d.driver.effort,
            Effort::High,
            "chief must keep the builder's chosen effort on followup turns"
        );
    }

    // Switching back to Auto (model = None, effort = None) allows routing to pick cheap again.
    w.clock_to(START + Duration::from_secs(600)).await;
    w.orch
        .send_chat_with(
            w.project,
            "Auto ping".into(),
            vec![],
            None,
            Some(Default::default()),
        )
        .await
        .expect("auto message sent");
    w.until("chief answers on auto", |s| {
        s.messages()
            .any(|m| m.message.body.contains("Back on auto."))
    })
    .await;
    let s = w.state();
    let last = drivers(&s, ceo)
        .last()
        .copied()
        .expect("latest chief driver");
    assert_eq!(
        last.driver.model,
        ModelName("cheap".into()),
        "selecting Auto restores cheapest routing"
    );
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn chief_session_persists_while_tasks_are_active_and_closes_when_all_tasks_are_idle() {
    let wake_at = START.as_millis() + 600_000;
    let script = format!(
        r#"
[harness]
name = "fake-persist"

[[model]]
model = "small"
context_window = 200000
cache_lifetime_secs = 300
efforts = ["low", "medium", "high"]
price = {{ input = 1.0, output = 5.0 }}

[[turn]]
when = {{ system_pack_contains = "ROLE: Chief\n", input_contains = "Start: " }}
steps = [
  {{ call = {{ form_team = {{ leads = [{{ role = "Dev", charter = "Builds.", effort = {{ min = "low", max = "high" }}, budget = 1000000 }}] }} }}, save = "team" }},
  {{ call = {{ delegate = {{ to = {{ child = "{{{{team.Dev}}}}" }}, task = {{ new = {{ title = "{{{{input:Start}}}}", ask = "Build it.", attachments = [] }} }}, effort = "low" }} }}, save = "dev" }},
  {{ call = {{ wait = {{ on = {{ report = "{{{{dev.task}}}}" }}, task = "{{{{input:Current task}}}}", progress = {{ note = "With Dev.", done = 10 }} }} }} }},
]

[[turn]]
when = {{ system_pack_contains = "ROLE: Dev\n", input_contains = "A task for you:" }}
steps = [
  {{ call = {{ schedule = {{ when = {{ once = {{ at = {wake_at} }} }}, does = {{ wake = {{ agent = "{{{{pack:Your id}}}}", note = "Finish now." }} }} }} }}, save = "j" }},
  {{ call = {{ wait = {{ on = {{ job = "{{{{j.job}}}}" }}, task = "{{{{input:Task}}}}", progress = {{ note = "Waiting.", done = 20 }} }} }} }},
]

[[turn]]
when = {{ system_pack_contains = "ROLE: Dev\n", input_contains = "Finish now." }}
steps = [
  {{ call = {{ report = {{ task = "{{{{input:Current task}}}}", outcome = "completed", summary = "Finished after wait." }} }} }},
]

[[turn]]
when = {{ system_pack_contains = "ROLE: Chief\n", input_contains = "Report on: " }}
repeat = true
steps = [
  {{ call = {{ review = {{ task = "{{{{input:Report on}}}}", verdict = "accept" }} }} }},
  {{ call = {{ report = {{ task = "{{{{input:Current task}}}}", outcome = "completed", summary = "Built." }} }} }},
]
"#
    );

    let w = World::new(Setup::new(&script)).await;
    let ceo = w.state().project().unwrap().ceo;

    w.send("Start: long-work").await;
    w.until("Dev is waiting on its scheduled job", |s| {
        s.agents()
            .find(|a| a.role == "Dev")
            .is_some_and(|a| !a.waits.is_empty())
    })
    .await;
    w.settle().await;

    // Advance past the 5m cache lifetime while Dev's task is still active.
    w.clock_to(START + Duration::from_secs(400)).await;
    w.settle().await;
    assert_eq!(
        drivers(&w.state(), ceo)[0].state,
        DriverState::Warm,
        "chief session remains warm while project tasks are active"
    );

    // Fire Dev's scheduled job so Dev finishes and Chief accepts the final report on its same
    // persistent session; once all tasks are idle, the warm period retires the session cleanly.
    w.clock_to(START + Duration::from_secs(600)).await;
    w.until("long-work task is done", |s| done(s, "long-work"))
        .await;
    w.settle().await;
    assert_eq!(
        drivers(&w.state(), ceo).len(),
        1,
        "chief handled the report on its same persistent session"
    );

    w.clock_to(START + Duration::from_secs(950)).await;
    w.until("chief session closes once all tasks are idle", |s| {
        drivers(s, ceo)[0].state
            == DriverState::Ended(EndReason::Retired(RetireReason::WarmTooLong))
    })
    .await;
    w.finish().await;
}

/// PRD-83 and T-005: the builder's pick in the chat pins the chief and the project keeps it;
/// switching to Auto keeps the picked model while its driver is warm, and only once that driver's
/// warm period is over does the router choose.
#[tokio::test(flavor = "multi_thread")]
async fn auto_keeps_the_picked_model_until_its_drivers_warm_period_ends() {
    use x100_core::driver::Chosen;
    use x100_core::effort::Effort;
    use x100_core::harness::ModelName;
    use x100_core::message::ChatPick;

    let turns = r#"
[[turn]]
when = { system_pack_contains = "ROLE: Chief\n", input_contains = "ping" }
repeat = true
steps = [
  { call = { message = { to = "builder", body = "Pong.", attachments = [] } } },
]
"#;
    let model = |name: &str, price: &str| {
        format!(
            r#"
[harness]
name = "fake-{name}"

[[model]]
model = "{name}"
context_window = 200000
cache_lifetime_secs = 300
efforts = ["low", "medium", "high"]
price = {price}
{turns}"#
        )
    };
    let cheap = model("cheap", "{ input = 1.0, output = 5.0 }");
    let dear = model("dear", "{ input = 5.0, output = 25.0 }");
    let providers = [dear.as_str()];
    let mut setup = Setup::new(&cheap);
    setup.providers = &providers;
    let w = World::new(setup).await;
    let ceo = w.ceo;
    let pongs = |n: usize| {
        move |s: &ProjectState| s.messages().filter(|m| m.message.body == "Pong.").count() >= n
    };
    let dear_high = ChatPick {
        model: Some(ModelName("dear".into())),
        effort: Some(Effort::High),
        fix_subagents: false,
    };
    w.orch
        .send_chat_with(
            w.project,
            "ping one".into(),
            vec![],
            None,
            Some(dear_high.clone()),
        )
        .await
        .unwrap();
    w.until("the chief answers on its pick", pongs(1)).await;
    w.settle().await;
    let s = w.state();
    let first = drivers(&s, ceo);
    assert_eq!(first.len(), 1);
    assert_eq!(first[0].driver.model, ModelName("dear".into()));
    assert_eq!(first[0].driver.effort, Effort::High);
    assert_eq!(first[0].driver.chosen, Chosen::Pick);

    // Auto while the picked driver is warm: the same driver takes the turn.
    w.clock_to(START + Duration::from_secs(30)).await;
    w.orch
        .send_chat_with(
            w.project,
            "ping two".into(),
            vec![],
            None,
            Some(ChatPick::default()),
        )
        .await
        .unwrap();
    w.until("the chief answers on Auto", pongs(2)).await;
    w.settle().await;
    let s = w.state();
    assert_eq!(
        s.project().unwrap().chat_pick,
        None,
        "the project is on Auto"
    );
    assert_eq!(
        drivers(&s, ceo).len(),
        1,
        "the warm picked driver kept the turn"
    );

    // Its warm period over, the router chooses: the cheapest.
    w.clock_to(START + Duration::from_secs(3 * 3600)).await;
    w.settle().await;
    w.orch
        .send_chat_with(w.project, "ping three".into(), vec![], None, None)
        .await
        .unwrap();
    w.until("the chief answers on the router's choice", pongs(3))
        .await;
    w.settle().await;
    let s = w.state();
    let all = drivers(&s, ceo);
    assert_eq!(all.len(), 2, "{all:?}");
    assert_eq!(all[1].driver.model, ModelName("cheap".into()));
    assert_eq!(all[1].driver.chosen, Chosen::Router);
    // The log holds each change of the pick, by the builder.
    let picks: Vec<_> = w
        .store
        .log
        .read_after(None, usize::MAX >> 1)
        .unwrap()
        .into_iter()
        .filter_map(|e| match e.event {
            x100_core::event::ProjectEvent::ChatPickSet(p) => Some((e.by, p)),
            _ => None,
        })
        .collect();
    assert_eq!(
        picks,
        vec![
            (x100_core::party::Actor::Builder, Some(dear_high)),
            (x100_core::party::Actor::Builder, None),
        ]
    );
    w.finish().await;
}
