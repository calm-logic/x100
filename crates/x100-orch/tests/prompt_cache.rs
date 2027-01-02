mod common;

use std::time::Duration;

use common::*;
use x100_core::event::{DaemonEvent, ProjectEvent};
use x100_core::fold::{LeaseRecord, ProjectState};
use x100_core::id::AgentId;
use x100_core::party::Actor;
use x100_core::run::{EndReason, Lease, LeaseEvent, LeaseStart, LeaseState, RetireReason};
use x100_core::thread::ItemBody;
use x100_core::time::Clock;

fn agent(s: &ProjectState, role: &str) -> AgentId {
    s.agents()
        .find(|a| a.name == role)
        .unwrap_or_else(|| panic!("no agent {role}"))
        .id
}

fn leases(s: &ProjectState, of: AgentId) -> Vec<&LeaseRecord> {
    s.agent(of)
        .unwrap()
        .leases
        .iter()
        .filter_map(|id| s.lease(*id))
        .collect()
}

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
when = {{ system_pack_contains = "NAME: Lead\n", initial_context_contains = "WHY THIS LEASE IS STARTING:", input_contains = "Start: ", resumed = false }}
steps = [
  {{ usage = {{ input = 1000, output = 100, cache_write_short = 500 }} }},
  {{ call = {{ delegate = {{ name = "Dev", task = {{ new = {{ title = "{{{{input:Start}}}}", ask = "Build it.", attachments = [] }} }}, effort = "low" }} }}, save = "dev" }},
  {{ call = {{ wait = {{ task = "{{{{input:Current task}}}}", progress = {{ note = "With Dev.", done = 10 }} }} }} }},
]

[[turn]]
when = {{ system_pack_contains = "NAME: Lead\n", input_contains = "Reviewed: ", resumed = true }}
repeat = true
steps = [
  {{ usage = {{ input = 100, output = 50, cache_read = 1400 }} }},
  {{ call = {{ report = {{ task = "{{{{input:Current task}}}}", outcome = "completed", summary = "Built." }} }} }},
]

[[turn]]
when = {{ system_pack_contains = "NAME: Lead\n", input_contains = "Reviewed: ", resumed = false }}
repeat = true
steps = [
  {{ usage = {{ input = 1200, output = 50, cache_read = 0 }} }},
  {{ call = {{ report = {{ task = "{{{{input:Current task}}}}", outcome = "completed", summary = "Built." }} }} }},
]

[[turn]]
when = {{ system_pack_contains = "NAME: Dev\n" }}
repeat = true
steps = [
  {{ usage = {{ input = 800, output = 100, cache_read = 200 }} }},
  {{ call = {{ report = {{ task = "{{{{input:Task}}}}", outcome = "completed", summary = "Built." }} }} }},
]
"#
    )
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_warm_connection_past_the_share_evicted_on_slot_pressure_starts_fresh() {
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

    let parent = w.send("Start: first").await;
    w.until("first task is done", |s| {
        both_reports_in(s, parent, "first")
    })
    .await;
    w.settle().await;

    let s = w.state();
    let lead_ds = leases(&s, s.project().unwrap().lead);
    assert_eq!(lead_ds.len(), 2, "project lead evicted, then started again");
    assert_eq!(
        lead_ds[0].state,
        LeaseState::Ended(EndReason::Retired(RetireReason::SlotNeeded)),
    );
    assert!(
        !matches!(lead_ds[1].grant.why, LeaseStart::Resumed { .. }),
        "{:?}",
        lead_ds[1].grant.why
    );
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn warm_connection_is_evicted_on_slot_pressure_and_resumes_before_cache_expiry() {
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

    let parent = w.send("Start: first").await;
    w.until("first task is done", |s| {
        both_reports_in(s, parent, "first")
    })
    .await;
    w.settle().await;

    let s = w.state();
    let lead = s.project().unwrap().lead;
    let dev = agent(&s, "Dev");
    let lead_ds = leases(&s, lead);
    let dev_ds = leases(&s, dev);
    assert_eq!(lead_ds.len(), 2, "project lead evicted then resumed");
    assert_eq!(
        lead_ds[0].state,
        LeaseState::Ended(EndReason::Retired(RetireReason::SlotNeeded)),
    );
    assert_eq!(
        lead_ds[1].grant.why,
        LeaseStart::Resumed {
            from: lead_ds[0].lease,
        }
    );
    assert_eq!(lead_ds[1].spent.usage.cache_read, 1400);
    assert_eq!(
        dev_ds[0].state,
        LeaseState::Ended(EndReason::Retired(RetireReason::SlotNeeded)),
    );
    let cache = s.budget().unwrap().cache;
    assert_eq!(cache.resumed_starts, 1);
    assert_eq!(
        cache.cold_starts, 3,
        "the project lead, Dev and the report's Review run each start cold"
    );
    assert!(cache.hit_rate.is_some());
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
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

    let parent = w.send("Start: fallback").await;
    w.until("fallback task finishes despite resume error", |s| {
        both_reports_in(s, parent, "fallback")
    })
    .await;
    w.settle().await;

    let s = w.state();
    let lead = s.project().unwrap().lead;
    let lead_ds = leases(&s, lead);
    assert_eq!(lead_ds.len(), 2);
    assert_eq!(lead_ds[1].spent.usage.cache_read, 0);
    assert_eq!(lead_ds[1].spent.usage.input, 1200);
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn evicted_session_starts_fresh_once_cache_expires() {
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
when = { system_pack_contains = "NAME: Lead\n", input_contains = "Start: ", resumed = false }
steps = [
  { call = { delegate = { name = "Dev", task = { new = { title = "{{input:Start}}", ask = "Build it.", attachments = [] } }, effort = "low" } }, save = "dev" },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "With Dev.", done = 10 } } } },
]

[[turn]]
when = { system_pack_contains = "NAME: Lead\n", input_contains = "Ping", resumed = false }
repeat = true
steps = [{ text = "Fresh start." }]

[[turn]]
when = { system_pack_contains = "NAME: Dev\n" }
repeat = true
steps = [
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Done." } } },
]

[[turn]]
when = { system_pack_contains = "NAME: Lead\n", input_contains = "Reviewed: " }
repeat = true
steps = [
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

    let parent = w.send("Start: first").await;
    w.until("first task is done", |s| {
        both_reports_in(s, parent, "first")
    })
    .await;
    w.settle().await;
    w.clock_to(START + Duration::from_secs(600)).await;
    let lead = w.state().project().unwrap().lead;
    w.until(
        "project lead's warm connection retires after cache expires",
        |s| {
            leases(s, lead).last().is_some_and(|d| {
                d.state == LeaseState::Ended(EndReason::Retired(RetireReason::WarmTooLong))
            })
        },
    )
    .await;
    w.say("Ping").await;
    w.until("project lead starts a fresh third connection", |s| {
        leases(s, lead).len() >= 3 && leases(s, lead)[2].state == LeaseState::Warm
    })
    .await;
    let s = w.state();
    assert!(
        !matches!(leases(&s, lead)[2].grant.why, LeaseStart::Resumed { .. }),
        "expired cache starts fresh, not resumed: {:?}",
        leases(&s, lead)[2].grant.why
    );
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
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
when = { system_pack_contains = "NAME: Lead\n" }
repeat = true
steps = [
  { usage = { input = 500, output = 50, cache_write_long = 1000 } },
  { text = "pong" },
]
"#;
    let w = World::new(Setup::new(script)).await;
    let lead = w.state().project().unwrap().lead;

    w.say("First ping").await;
    w.until("project lead finishes turn 1", |s| {
        leases(s, lead)
            .first()
            .is_some_and(|d| d.state == LeaseState::Warm && d.turns == 1)
    })
    .await;

    w.clock_to(START + Duration::from_secs(15 * 60)).await;
    w.settle().await;
    assert_eq!(
        leases(&w.state(), lead)[0].state,
        LeaseState::Warm,
        "connection stays warm past 5m after reporting cache_write_long"
    );

    w.say("Second ping").await;
    w.until(
        "project lead reuses the same warm connection on turn 2",
        |s| {
            let ds = leases(s, lead);
            ds.len() == 1 && ds[0].state == LeaseState::Warm && ds[0].turns == 2
        },
    )
    .await;

    w.clock_to(START + Duration::from_secs(76 * 60)).await;
    w.until("connection retires once 1h cache expires", |s| {
        leases(s, lead)[0].state == LeaseState::Ended(EndReason::Retired(RetireReason::WarmTooLong))
    })
    .await;
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn lead_keeps_builder_selected_model_and_effort_across_followup_turns() {
    use x100_core::effort::Effort;
    use x100_core::harness::ModelName;

    let turns = r#"
[[turn]]
when = { system_pack_contains = "NAME: Lead\n", input_contains = "Start: " }
steps = [
  { call = { delegate = { name = "Dev", task = { new = { title = "{{input:Start}}", ask = "Build it.", attachments = [] } }, effort = "low" } }, save = "dev" },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "With Dev.", done = 10 } } } },
]

[[turn]]
when = { system_pack_contains = "NAME: Lead\n", input_contains = "Reviewed: " }
repeat = true
steps = [
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "Built." } } },
]

[[turn]]
when = { system_pack_contains = "NAME: Lead\n", input_contains = "Auto ping" }
repeat = true
steps = [
  { text = "Back on auto." },
]

[[turn]]
when = { system_pack_contains = "NAME: Dev\n" }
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
    w.daemon
        .append(
            Actor::Builder,
            DaemonEvent::MachineCapSet {
                machine: MACHINE,
                cap: 1,
            },
        )
        .unwrap();

    let task = x100_core::id::TaskId::new(x100_core::id::Ulid::from_parts(
        START.as_millis(),
        0x571c_cafe,
    ));
    let lead = w.state().project().unwrap().lead;
    w.store
        .log
        .append(
            Actor::Agent(lead),
            x100_core::event::ProjectEvent::TaskOpened {
                task: x100_core::task::Task {
                    id: task,
                    title: "Start: sticky".into(),
                    ask: "Start: sticky".into(),
                    part: None,
                    conversation: None,
                    raised_by: x100_core::party::Party::Agent(lead),
                    attachments: vec![],
                    parent: None,
                    specs: vec![],
                    codebases: vec![],
                },
                opening: x100_core::task::Opening::Delegated(x100_core::task::Assignment {
                    reuse: None,
                    delegator: x100_core::party::Party::Builder,
                    assignee: lead,
                    effort: Effort::High,
                    image_generation: false,
                    models: vec![],
                    parent_tier: None,
                    parent_run: None,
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
    assert_eq!(
        w.state().project().unwrap().chat_pick,
        Some(x100_core::message::ChatPick {
            model: Some(ModelName("dear".into())),
            effort: Some(Effort::High),
            fix_subagents: false,
        })
    );

    w.until("sticky task finishes", |s| {
        both_reports_in(s, task, "sticky")
    })
    .await;
    w.settle().await;

    let s = w.state();
    let lead_ds = leases(&s, lead);
    assert!(
        lead_ds.len() >= 2,
        "project lead ran both initial message turn and followup report turn: {lead_ds:?}"
    );
    for d in &lead_ds {
        assert_eq!(
            d.grant.model,
            ModelName("dear".into()),
            "project lead must keep the builder's chosen model on followup turns"
        );
        assert_eq!(
            d.grant.effort,
            Effort::High,
            "project lead must keep the builder's chosen effort on followup turns"
        );
    }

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
    w.until("project lead answers on auto", |s| {
        s.messages()
            .any(|m| m.message.body.contains("Back on auto."))
    })
    .await;
    let s = w.state();
    let last = leases(&s, lead)
        .last()
        .copied()
        .expect("latest project lead connection");
    assert_eq!(
        last.grant.model,
        ModelName("cheap".into()),
        "selecting Auto restores cheapest routing"
    );
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn lead_session_persists_while_tasks_are_active_and_closes_when_all_tasks_are_idle() {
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
when = {{ system_pack_contains = "NAME: Lead\n", input_contains = "Start: " }}
steps = [
  {{ call = {{ delegate = {{ name = "Dev", task = {{ new = {{ title = "{{{{input:Start}}}}", ask = "Build it.", attachments = [] }} }}, effort = "low" }} }}, save = "dev" }},
  {{ call = {{ wait = {{ task = "{{{{input:Current task}}}}", progress = {{ note = "With Dev.", done = 10 }} }} }} }},
]

[[turn]]
when = {{ system_pack_contains = "NAME: Dev\n", input_contains = "A task for you:" }}
steps = [
  {{ call = {{ schedule = {{ when = {{ once = {{ at = {wake_at} }} }}, does = {{ wake = {{ agent = "{{{{pack:Your id}}}}", note = "Finish now." }} }} }} }}, save = "j" }},
  {{ call = {{ wait = {{ task = "{{{{input:Task}}}}", progress = {{ note = "Waiting.", done = 20 }} }} }} }},
]

[[turn]]
when = {{ system_pack_contains = "NAME: Dev\n", input_contains = "Finish now." }}
steps = [
  {{ call = {{ report = {{ task = "{{{{input:Current task}}}}", outcome = "completed", summary = "Finished after wait." }} }} }},
]

[[turn]]
when = {{ system_pack_contains = "NAME: Lead\n", input_contains = "Reviewed: " }}
repeat = true
steps = [
  {{ call = {{ report = {{ task = "{{{{input:Current task}}}}", outcome = "completed", summary = "Built." }} }} }},
]
"#
    );

    let w = World::new(Setup::new(&script)).await;
    let lead = w.state().project().unwrap().lead;

    let parent = w.send("Start: long-work").await;
    w.until("Dev is waiting on its scheduled job", |s| {
        s.agents()
            .find(|a| a.name == "Dev")
            .is_some_and(|a| !a.waits.is_empty())
    })
    .await;
    w.settle().await;

    w.clock_to(START + Duration::from_secs(400)).await;
    w.settle().await;
    assert_eq!(
        leases(&w.state(), lead)[0].state,
        LeaseState::Warm,
        "project lead session remains warm while project tasks are active"
    );

    w.clock_to(START + Duration::from_secs(600)).await;
    w.until("long-work task is done", |s| {
        both_reports_in(s, parent, "long-work")
    })
    .await;
    w.settle().await;
    assert_eq!(
        leases(&w.state(), lead).len(),
        1,
        "project lead handled the report on its same persistent session"
    );

    w.clock_to(START + Duration::from_secs(950)).await;
    w.until("project lead session closes once all tasks are idle", |s| {
        leases(s, lead)[0].state == LeaseState::Ended(EndReason::Retired(RetireReason::WarmTooLong))
    })
    .await;
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn auto_keeps_the_picked_model_until_its_connections_warm_period_ends() {
    use x100_core::effort::Effort;
    use x100_core::harness::ModelName;
    use x100_core::message::ChatPick;
    use x100_core::run::Chosen;

    let turns = r#"
[[turn]]
when = { system_pack_contains = "NAME: Lead\n", input_contains = "ping" }
repeat = true
steps = [
  { text = "Pong." },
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
    let lead = w.lead;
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
    w.until("the project lead answers on its pick", pongs(1))
        .await;
    w.settle().await;
    let s = w.state();
    let first = leases(&s, lead);
    assert_eq!(first.len(), 1);
    assert_eq!(first[0].grant.model, ModelName("dear".into()));
    assert_eq!(first[0].grant.effort, Effort::High);
    assert_eq!(first[0].grant.chosen, Chosen::Pick);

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
    w.until("the project lead answers on Auto", pongs(2)).await;
    w.settle().await;
    let s = w.state();
    assert_eq!(
        s.project().unwrap().chat_pick,
        None,
        "the project is on Auto"
    );
    assert_eq!(
        leases(&s, lead).len(),
        1,
        "the warm picked connection kept the turn"
    );

    w.clock_to(START + Duration::from_secs(3 * 3600)).await;
    w.settle().await;
    w.orch
        .send_chat_with(w.project, "ping three".into(), vec![], None, None)
        .await
        .unwrap();
    w.until("the project lead answers on the router's choice", pongs(3))
        .await;
    w.settle().await;
    let s = w.state();
    let all = leases(&s, lead);
    assert_eq!(all.len(), 2, "{all:?}");
    assert_eq!(all[1].grant.model, ModelName("cheap".into()));
    assert_eq!(all[1].grant.chosen, Chosen::Router);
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

fn paused_script(at: &std::path::Path) -> String {
    let step = |n: u32| {
        let (begun, go) = (at.join(format!("begun-{n}")), at.join(format!("go-{n}")));
        format!(
            "{{ run = \"touch '{}'; until [ -e '{}' ]; do sleep 0.02; done\" }},",
            begun.display(),
            go.display()
        )
    };
    let builds = "{ usage = { input = 800, output = 100, cache_read = 200 } },";
    resume_script(false).replacen(builds, &format!("{} {}", step(1), step(2)), 1)
}

fn called(w: &World, who: AgentId, words: &str) -> bool {
    let thread = w.store.threads.read_agent(who, None, 1_000).unwrap();
    thread.into_iter().any(|(_, e)| {
        matches!(e.body, ItemBody::ToolCall { input, .. } if input.to_string().contains(words))
    })
}

async fn pauses_of(minutes: [u64; 2]) -> (Vec<Lease>, ProjectState) {
    let gates = tempfile::tempdir().unwrap();
    let w = World::new(Setup::new(&paused_script(gates.path()))).await;
    let task = w.send("Start: first").await;
    for (n, minutes) in (1..).zip(minutes) {
        let command = format!("begun-{n}");
        w.until("Dev is at work", |s| s.agents().any(|a| a.name == "Dev"))
            .await;
        let dev = agent(&w.state(), "Dev");
        tokio::time::timeout(Duration::from_secs(60), async {
            while !called(&w, dev, &command) {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .expect("the command is in the thread");
        let s = w.state();
        assert!(s.long_cache(agent(&s, "Lead")));
        assert!(!s.long_cache(agent(&s, "Dev")), "at most one pause so far");
        w.clock_to(w.clock.now() + Duration::from_secs(60 * minutes))
            .await;
        std::fs::write(gates.path().join(format!("go-{n}")), "").unwrap();
    }
    w.until("the task is done", |s| both_reports_in(s, task, "first"))
        .await;
    w.settle().await;
    let paused = w
        .log()
        .into_iter()
        .filter_map(|e| match e.event {
            ProjectEvent::Lease {
                lease,
                event: LeaseEvent::LongPause,
            } => Some(lease),
            _ => None,
        })
        .collect();
    let s = w.state();
    w.assert_log_folds();
    w.finish().await;
    (paused, s)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_second_long_pause_gives_every_later_connection_the_long_cache() {
    let (paused, s) = pauses_of([6, 6]).await;
    let dev = agent(&s, "Dev");
    let lease = leases(&s, dev)[0].lease;
    assert_eq!(paused, [lease, lease]);
    assert!(s.long_cache(dev));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn one_long_pause_and_the_leads_waits_leave_the_short_cache() {
    let (paused, s) = pauses_of([4, 6]).await;
    let dev = agent(&s, "Dev");
    assert_eq!(paused, [leases(&s, dev)[0].lease]);
    assert!(!s.long_cache(dev));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_lead_keeps_a_longer_history_than_the_agent_it_hands_work_to() {
    let w = World::new(Setup::new(&resume_script(false))).await;
    let task = w.send("Start: first").await;
    w.until("the task is done", |s| both_reports_in(s, task, "first"))
        .await;
    w.settle().await;
    let s = w.state();
    let started = w.started();
    let long = |role: &str| {
        let mine = leases(&s, agent(&s, role));
        let of = |l: &&LeaseRecord| started.iter().find(|m| m.lease == l.lease);
        mine.iter()
            .map(|l| of(l).expect("it was started").long_history)
            .collect::<Vec<_>>()
    };
    assert_eq!(long("Lead"), [true]);
    assert_eq!(long("Dev"), [false]);
    w.finish().await;
}
