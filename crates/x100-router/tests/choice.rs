mod common;

use common::*;
use x100_core::agent::Agent;
use x100_core::effort::{Effort, EffortRange};
use x100_core::event::ProjectEvent;
use x100_core::harness::Login;
use x100_core::harness::{HarnessModel, ModelName};
use x100_core::id::HarnessId;
use x100_core::money::Money;
use x100_core::party::{Actor, Party};
use x100_core::run::{BringUnder, Incompatible, LeaseStart, RetireReason, RunPurpose, Unfit};
use x100_core::testing::START;
use x100_router::{Compact, Decision, Ending, Need, choose, slot};

use Effort::*;

#[derive(Clone)]
struct Setup {
    allowed: Vec<HarnessId>,
    range: (Effort, Effort),
    needs: Effort,
    total: u64,
    project_spent: u64,
    cooling: Vec<HarnessModel>,
    avoid: Vec<HarnessModel>,
    cap: u32,
    occupied: u32,
    cheap_login: Option<(u32, u32)>,
    warm: Option<(HarnessModel, Effort, u64)>,
    narrow_to: Option<(Effort, Effort)>,
    accepted: bool,
    compacted: bool,
    compaction: bool,
    compact_at: Option<u8>,
    model: Option<x100_core::harness::ModelName>,
    effort: Option<Effort>,
    fixed: bool,
    list: Vec<x100_core::harness::ModelChoice>,
    dear_window: Option<u64>,
    wider_than: Option<u64>,
}

fn base() -> Setup {
    Setup {
        allowed: vec![CHEAP, DEAR],
        range: (Low, Max),
        needs: Low,
        total: 50,
        project_spent: 0,
        cooling: vec![],
        avoid: vec![],
        cap: 8,
        occupied: 0,
        cheap_login: None,
        warm: None,
        narrow_to: None,
        accepted: false,
        compacted: false,
        compaction: true,
        compact_at: None,
        model: None,
        effort: None,
        fixed: false,
        list: vec![],
        dear_window: None,
        wider_than: None,
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Expect {
    Start(HarnessModel, Effort),
    Replace(HarnessModel, Effort, RetireReason),
    Reuse,
    CompactThenReuse,
    CompactOverShare,
    ReplaceOverShare(HarnessModel, Effort, BringUnder),
    Waits(Vec<Incompatible>),
}

const CHEAP_LOGIN: &str = "/home/builder/.cheap";

fn run(s: &Setup) -> Expect {
    let range = EffortRange::new(s.range.0, s.range.1).unwrap();
    let mut p = Project::new(&s.allowed, range, Money::from_dollars(s.total));
    let warm = s.warm.clone().map(|(of, effort, used)| {
        p.task(Low);
        let mut warm = p.warm(of, effort, used);
        warm.accepted = s.accepted;
        warm.compacted = s.compacted;
        warm
    });
    if s.list.is_empty() {
        p.task(s.needs);
    } else {
        p.task_on(s.needs, s.list.clone());
    }
    if let Some((min, max)) = s.narrow_to {
        p.set_range(EffortRange::new(min, max).unwrap());
    }
    if s.project_spent > 0 {
        p.spend(s.project_spent);
    }
    let login = s.cheap_login.map(|(cap, _)| (CHEAP_LOGIN, cap));
    let mut daemon = daemon_on_login(s.cap, &s.cooling, s.compaction, login);
    if let Some(window) = s.dear_window {
        let mut dear = daemon.harness(DEAR).unwrap().clone();
        dear.models[0].context_window = window;
        let seq = x100_core::event::Seq(daemon.seq().map_or(1, |q| q.0 + 1));
        daemon
            .apply(&x100_core::event::Envelope {
                seq,
                at: START,
                by: x100_core::party::Actor::Daemon,
                event: x100_core::event::DaemonEvent::HarnessUpdated(dear),
            })
            .unwrap();
    }
    if let Some(pct) = s.compact_at {
        let next = x100_core::event::Seq(daemon.seq().map_or(1, |q| q.0 + 1));
        let ev = x100_core::event::Envelope {
            seq: next,
            at: START,
            by: x100_core::party::Actor::Builder,
            event: x100_core::event::DaemonEvent::SettingChanged(
                x100_core::settings::DaemonSetting::CompactAtContext(
                    x100_core::money::Percent::new(pct).unwrap(),
                ),
            ),
        };
        daemon.apply(&ev).unwrap();
    }
    let installed = installed();
    let mut occupancy = occupied(s.occupied, None);
    for _ in 0..s.cheap_login.map_or(0, |(_, live)| live) {
        occupancy.take(&x100_router::Slot {
            machine: MACHINE,
            login: Some(Login(CHEAP_LOGIN.into())),
        });
    }
    if let Some(w) = &warm {
        let harness = p.state().lease(w.lease).unwrap().grant.harness;
        occupancy.take(&slot(&daemon, harness, MACHINE));
    }
    let need = Need {
        agent: p.tech,
        task: None,
        purpose: RunPurpose::Work,
        warm,
        avoid: s.avoid.iter().cloned().collect(),
        in_flight: false,
        pick: x100_router::Pick {
            model: s.model.clone(),
            effort: s.effort,
            fixed: s.fixed,
        },
        advisory_effort: None,
        wider_than: s.wider_than,
        resumes: None,
    };
    let w = world(&daemon, p.state(), &installed, &occupancy, START);
    let model = |c: &x100_router::Choice| HarnessModel {
        harness: c.harness,
        model: c.model.clone(),
    };
    match choose(&w, &need) {
        Ok(Decision::Reuse { compact: None, .. }) => Expect::Reuse,
        Ok(Decision::Reuse {
            compact: Some(Compact::Accepted),
            ..
        }) => Expect::CompactThenReuse,
        Ok(Decision::Reuse {
            compact: Some(Compact::OverShare(over)),
            ..
        }) => {
            assert_eq!(over.then, BringUnder::Compact);
            Expect::CompactOverShare
        }
        Ok(Decision::Start {
            choice,
            ending:
                Some(Ending {
                    why: RetireReason::ContextFull,
                    over: Some(over),
                    ..
                }),
        }) => Expect::ReplaceOverShare(model(&choice), choice.effort, over.then),
        Ok(Decision::Start {
            choice,
            ending: None,
        }) => Expect::Start(model(&choice), choice.effort),
        Ok(Decision::Start {
            choice,
            ending: Some(e),
        }) => Expect::Replace(model(&choice), choice.effort, e.why),
        Err(why) => Expect::Waits(why),
    }
}

#[test]
fn the_choice_follows_the_table() {
    let cases: Vec<(&str, Setup, Expect)> = vec![
        (
            "an assignment with no recorded parent tier targets Mid even when Small is cheaper",
            base(),
            Expect::Start(mid(), Medium),
        ),
        (
            "a task needing high runs on the cheapest model that offers it",
            Setup {
                needs: High,
                ..base()
            },
            Expect::Start(mid(), High),
        ),
        (
            "a task needing max goes to the dear provider",
            Setup {
                needs: Max,
                ..base()
            },
            Expect::Start(large(), Max),
        ),
        (
            "a task above the range runs at the top of it",
            Setup {
                range: (Low, Medium),
                needs: Max,
                ..base()
            },
            Expect::Start(mid(), Medium),
        ),
        (
            "a task below the range runs at its floor",
            Setup {
                range: (High, Max),
                needs: Low,
                ..base()
            },
            Expect::Start(mid(), High),
        ),
        (
            "a disallowed provider is skipped",
            Setup {
                allowed: vec![DEAR],
                ..base()
            },
            Expect::Start(large(), Low),
        ),
        (
            "a model cooling off is skipped for the next cheapest, at an effort above the need",
            Setup {
                cooling: vec![small()],
                ..base()
            },
            Expect::Start(mid(), Medium),
        ),
        (
            "a model whose connection failed on the task is skipped for the next cheapest",
            Setup {
                avoid: vec![small()],
                ..base()
            },
            Expect::Start(mid(), Medium),
        ),
        (
            "a skip that leaves nothing compatible is dropped",
            Setup {
                allowed: vec![CHEAP],
                avoid: vec![small(), mid()],
                ..base()
            },
            Expect::Start(mid(), Medium),
        ),
        (
            "a skip never makes a connection that fails a rule compatible",
            Setup {
                allowed: vec![CHEAP],
                cooling: vec![small(), mid()],
                avoid: vec![small(), mid()],
                ..base()
            },
            Expect::Waits(vec![
                Incompatible::NothingAllowed,
                Incompatible::CoolingOff(mid()),
                Incompatible::CoolingOff(small()),
            ]),
        ),
        (
            "a login at its cap of terminal connections is skipped",
            Setup {
                cheap_login: Some((4, 4)),
                ..base()
            },
            Expect::Start(large(), Low),
        ),
        (
            "a login under its cap is used",
            Setup {
                cheap_login: Some((4, 3)),
                ..base()
            },
            Expect::Start(mid(), Medium),
        ),
        (
            "the cap per login is the daemon's setting",
            Setup {
                cheap_login: Some((1, 1)),
                ..base()
            },
            Expect::Start(large(), Low),
        ),
        (
            "with the dear provider not allowed and the login full, the agent waits and is told both",
            Setup {
                cheap_login: Some((2, 2)),
                allowed: vec![CHEAP],
                ..base()
            },
            Expect::Waits(vec![
                Incompatible::NothingAllowed,
                Incompatible::LoginFull {
                    login: Login(CHEAP_LOGIN.into()),
                },
            ]),
        ),
        (
            "a full machine starts nothing",
            Setup {
                cap: 3,
                occupied: 3,
                ..base()
            },
            Expect::Waits(vec![Incompatible::MachineFull { machine: MACHINE }]),
        ),
        (
            "nothing allowed",
            Setup {
                allowed: vec![],
                ..base()
            },
            Expect::Waits(vec![Incompatible::NothingAllowed]),
        ),
        (
            "nothing in range among what is allowed: every rule that excluded something says so",
            Setup {
                range: (Max, Max),
                allowed: vec![CHEAP],
                ..base()
            },
            Expect::Waits(vec![
                Incompatible::NoEffortInRange,
                Incompatible::NothingAllowed,
            ]),
        ),
        (
            "everything allowed is cooling off",
            Setup {
                allowed: vec![CHEAP],
                cooling: vec![small(), mid()],
                ..base()
            },
            Expect::Waits(vec![
                Incompatible::NothingAllowed,
                Incompatible::CoolingOff(mid()),
                Incompatible::CoolingOff(small()),
            ]),
        ),
        (
            "a project just under its total starts",
            Setup {
                project_spent: 49_999_999,
                ..base()
            },
            Expect::Start(mid(), Medium),
        ),
        (
            "a project at its total starts nothing",
            Setup {
                project_spent: 50_000_000,
                ..base()
            },
            Expect::Waits(vec![Incompatible::Budget]),
        ),
        (
            "a compatible warm connection is reused",
            Setup {
                warm: Some((mid(), Medium, 10_000)),
                ..base()
            },
            Expect::Reuse,
        ),
        (
            "a warm connection above the new task's required effort stays warm",
            Setup {
                warm: Some((mid(), High, 10_000)),
                needs: Medium,
                ..base()
            },
            Expect::Reuse,
        ),
        (
            "a task needing more effort than the warm connection has gets a new connection",
            Setup {
                warm: Some((small(), Low, 10_000)),
                needs: High,
                ..base()
            },
            Expect::Replace(mid(), High, RetireReason::Unfit(Unfit::EffortChanged)),
        ),
        (
            "a warm connection below a narrowed range gets a new connection",
            Setup {
                warm: Some((small(), Low, 10_000)),
                narrow_to: Some((High, Max)),
                ..base()
            },
            Expect::Replace(mid(), High, RetireReason::Unfit(Unfit::RangeNarrowed)),
        ),
        (
            "a warm connection past retire_at_context compacts before its next turn",
            Setup {
                warm: Some((mid(), Medium, 150_000)),
                ..base()
            },
            Expect::CompactOverShare,
        ),
        (
            "a warm connection at exactly retire_at_context is not past it, and is reused",
            Setup {
                warm: Some((mid(), Medium, 100_000)),
                ..base()
            },
            Expect::Reuse,
        ),
        (
            "a warm connection past retire_at_context whose harness cannot compact is retired for a new one",
            Setup {
                warm: Some((small(), Low, 150_000)),
                compaction: false,
                ..base()
            },
            Expect::ReplaceOverShare(mid(), Medium, BringUnder::CannotCompact),
        ),
        (
            "a warm connection still past retire_at_context after compacting is retired for a new one",
            Setup {
                warm: Some((small(), Low, 150_000)),
                compacted: true,
                ..base()
            },
            Expect::ReplaceOverShare(mid(), Medium, BringUnder::StillOver),
        ),
        (
            "a warm connection past retire_at_context compacts for being past it even after an accepted task",
            Setup {
                warm: Some((mid(), Medium, 150_000)),
                accepted: true,
                ..base()
            },
            Expect::CompactOverShare,
        ),
        (
            "a warm connection whose harness was turned off gets a new connection",
            Setup {
                warm: Some((large(), Low, 10_000)),
                allowed: vec![CHEAP],
                ..base()
            },
            Expect::Replace(mid(), Medium, RetireReason::Unfit(Unfit::Disallowed)),
        ),
        (
            "a warm connection whose model cools off gets a new connection",
            Setup {
                warm: Some((small(), Low, 10_000)),
                cooling: vec![small()],
                ..base()
            },
            Expect::Replace(mid(), Medium, RetireReason::Unfit(Unfit::CoolingOff)),
        ),
        (
            "a warm connection on a full machine is still reused: it holds its room",
            Setup {
                warm: Some((mid(), Medium, 10_000)),
                cap: 1,
                ..base()
            },
            Expect::Reuse,
        ),
        (
            "after a task it carried was accepted, a warm connection below compact_at_context is reused without compacting",
            Setup {
                warm: Some((mid(), Medium, 10_000)),
                accepted: true,
                ..base()
            },
            Expect::Reuse,
        ),
        (
            "after an accepted task, a warm connection at or past compact_at_context compacts before its next turn",
            Setup {
                warm: Some((mid(), Medium, 90_000)),
                accepted: true,
                compact_at: Some(40),
                ..base()
            },
            Expect::CompactThenReuse,
        ),
        (
            "after an accepted task with compact_at_context at 0, even a lightly filled warm connection compacts",
            Setup {
                warm: Some((mid(), Medium, 10_000)),
                accepted: true,
                compact_at: Some(0),
                ..base()
            },
            Expect::CompactThenReuse,
        ),
        (
            "after an accepted task below compact_at_context, one whose harness cannot compact is still reused",
            Setup {
                warm: Some((mid(), Medium, 10_000)),
                accepted: true,
                compaction: false,
                ..base()
            },
            Expect::Reuse,
        ),
        (
            "after an accepted task past compact_at_context, one whose harness cannot compact is retired for a new one",
            Setup {
                warm: Some((mid(), Medium, 90_000)),
                accepted: true,
                compact_at: Some(40),
                compaction: false,
                ..base()
            },
            Expect::Replace(mid(), Medium, RetireReason::CannotCompact),
        ),
        (
            "a warm connection takes no turn once the budget is reached",
            Setup {
                warm: Some((mid(), Medium, 10_000)),
                project_spent: 50_000_000,
                ..base()
            },
            Expect::Waits(vec![Incompatible::Budget]),
        ),
        (
            "an unfit warm connection is not ended when nothing else would do",
            Setup {
                warm: Some((small(), Low, 10_000)),
                needs: Max,
                allowed: vec![CHEAP],
                ..base()
            },
            Expect::Waits(vec![
                Incompatible::NoEffortInRange,
                Incompatible::NothingAllowed,
            ]),
        ),
    ];
    let mut failed = Vec::new();
    for (name, setup, expect) in cases {
        let got = run(&setup);
        if got != expect {
            failed.push(format!(
                "{name}:\n  expected {expect:?}\n  got      {got:?}"
            ));
        }
    }
    assert!(failed.is_empty(), "\n{}", failed.join("\n"));
}

#[test]
fn after_a_prompt_too_long_a_model_with_a_larger_window_comes_first() {
    let large = || HarnessModel {
        harness: DEAR,
        model: ModelName("large".into()),
    };
    let wide = Setup {
        dear_window: Some(1_000_000),
        ..base()
    };
    assert_eq!(run(&wide), Expect::Start(mid(), Medium));
    let refused = Setup {
        wider_than: Some(200_000),
        ..wide
    };
    assert_eq!(run(&refused), Expect::Start(large(), Low));
    assert_eq!(
        run(&Setup {
            wider_than: Some(200_000),
            ..base()
        }),
        Expect::Start(mid(), Medium)
    );
    assert_eq!(
        run(&Setup {
            cooling: vec![large()],
            ..refused
        }),
        Expect::Start(mid(), Medium)
    );
}

#[test]
fn ties_go_to_the_lower_effort_then_the_harness_then_the_model() {
    assert_eq!(run(&base()), Expect::Start(mid(), Medium));
    let first = run(&Setup {
        cooling: vec![small()],
        needs: Medium,
        ..base()
    });
    assert_eq!(first, Expect::Start(mid(), Medium));
}

#[test]
fn changing_a_range_or_a_budget_changes_the_next_decision() {
    let before = run(&Setup {
        range: (Low, Medium),
        needs: Max,
        ..base()
    });
    let after = run(&Setup {
        range: (Low, Max),
        needs: Max,
        ..base()
    });
    assert_eq!(before, Expect::Start(mid(), Medium));
    assert_eq!(after, Expect::Start(large(), Max));
    let stopped = run(&Setup {
        project_spent: 50_000_000,
        ..base()
    });
    let raised = run(&Setup {
        project_spent: 50_000_000,
        total: 60,
        ..base()
    });
    assert!(matches!(stopped, Expect::Waits(_)));
    assert_eq!(raised, Expect::Start(mid(), Medium));
}

#[test]
fn explicit_model_and_effort_override_auto_and_retire_mismatched_warm_connection() {
    assert_eq!(run(&base()), Expect::Start(mid(), Medium));

    assert_eq!(
        run(&Setup {
            model: Some(large().model),
            ..base()
        }),
        Expect::Start(large(), Low)
    );

    assert_eq!(
        run(&Setup {
            model: Some(large().model),
            effort: Some(Max),
            ..base()
        }),
        Expect::Start(large(), Max)
    );

    assert_eq!(
        run(&Setup {
            warm: Some((small(), Low, 10_000)),
            model: Some(large().model),
            effort: Some(High),
            ..base()
        }),
        Expect::Replace(large(), High, RetireReason::Unfit(Unfit::NotPicked))
    );

    assert_eq!(
        run(&Setup {
            warm: Some((large(), Medium, 10_000)),
            model: Some(large().model),
            effort: Some(Max),
            ..base()
        }),
        Expect::Replace(large(), Max, RetireReason::Unfit(Unfit::EffortChanged))
    );

    assert_eq!(
        run(&Setup {
            warm: Some((large(), High, 10_000)),
            model: Some(large().model),
            effort: Some(High),
            ..base()
        }),
        Expect::Reuse
    );

    assert_eq!(
        run(&Setup {
            allowed: vec![CHEAP],
            model: Some(large().model),
            ..base()
        }),
        Expect::Waits(vec![Incompatible::PickNotOffered(large().model)])
    );
}

#[test]
fn a_tech_fixed_to_the_chat_picks_model_runs_on_it_at_its_own_effort() {
    let fixed = |model: HarnessModel| Setup {
        model: Some(model.model),
        fixed: true,
        ..base()
    };
    assert_eq!(run(&fixed(small())), Expect::Start(small(), Low));
    assert_eq!(
        run(&Setup {
            list: vec![entry(mid(), High)],
            ..fixed(large())
        }),
        Expect::Start(large(), Low)
    );
    assert_eq!(
        run(&Setup {
            range: (High, Max),
            ..fixed(small())
        }),
        Expect::Start(small(), Medium)
    );
    assert_eq!(
        run(&Setup {
            allowed: vec![CHEAP],
            ..fixed(large())
        }),
        Expect::Waits(vec![Incompatible::PickNotOffered(large().model)])
    );
    assert_eq!(
        run(&Setup {
            warm: Some((mid(), Medium, 10_000)),
            ..fixed(small())
        }),
        Expect::Replace(small(), Low, RetireReason::Unfit(Unfit::NotPicked))
    );
}

fn entry(of: HarnessModel, effort: Effort) -> x100_core::harness::ModelChoice {
    x100_core::harness::ModelChoice {
        harness: Some(of.harness),
        model: of.model,
        effort,
    }
}

#[test]
fn a_tasks_list_is_followed_in_order_and_fails_over_down_it() {
    assert_eq!(
        run(&Setup {
            list: vec![entry(large(), High), entry(mid(), Medium)],
            ..base()
        }),
        Expect::Start(large(), High)
    );
    assert_eq!(
        run(&Setup {
            list: vec![entry(large(), High), entry(mid(), Medium)],
            cooling: vec![large()],
            ..base()
        }),
        Expect::Start(mid(), Medium)
    );
    assert_eq!(
        run(&Setup {
            list: vec![entry(large(), High), entry(mid(), Medium)],
            avoid: vec![large()],
            ..base()
        }),
        Expect::Start(mid(), Medium)
    );
    assert_eq!(
        run(&Setup {
            allowed: vec![CHEAP],
            list: vec![entry(large(), High), entry(mid(), Medium)],
            ..base()
        }),
        Expect::Start(mid(), Medium)
    );
    assert_eq!(
        run(&Setup {
            allowed: vec![CHEAP],
            list: vec![entry(large(), High)],
            ..base()
        }),
        Expect::Start(mid(), Medium)
    );
    assert_eq!(
        run(&Setup {
            warm: Some((mid(), Medium, 10_000)),
            list: vec![entry(large(), High), entry(mid(), Medium)],
            ..base()
        }),
        Expect::Replace(large(), High, RetireReason::Unfit(Unfit::PreferredModel))
    );
    assert_eq!(
        run(&Setup {
            warm: Some((mid(), Medium, 10_000)),
            list: vec![entry(mid(), Medium), entry(large(), High)],
            ..base()
        }),
        Expect::Reuse
    );
    assert_eq!(
        run(&Setup {
            warm: Some((small(), Low, 10_000)),
            list: vec![entry(large(), High), entry(mid(), Medium)],
            ..base()
        }),
        Expect::Replace(large(), High, RetireReason::Unfit(Unfit::OffTheList))
    );
}

#[test]
fn a_warm_connection_that_has_ended_is_neither_reused_nor_its_room_freed_again() {
    use x100_core::inbox::InboxItem;
    use x100_core::run::{LeaseEvent, StopReason};
    let cap = 2;
    let d = daemon(cap, &[]);
    let mut p = Project::new(&[CHEAP], EffortRange::FULL, Money::from_dollars(50));
    p.task(Low);
    let warm = p.warm(mid(), Medium, 10_000);
    let need = Need {
        agent: p.tech,
        task: None,
        purpose: RunPurpose::Work,
        warm: Some(warm.clone()),
        avoid: Default::default(),
        in_flight: false,
        pick: Default::default(),
        advisory_effort: None,
        wider_than: None,
        resumes: None,
    };
    let installed = installed();
    let task = p.state().current_task(p.tech).unwrap().task.id;
    p.deliver(p.tech, InboxItem::Nudge { task, turns: 1 });
    let with_it = occupied(cap, None);
    assert!(matches!(
        choose(&world(&d, p.state(), &installed, &with_it, START), &need),
        Ok(Decision::Reuse { .. })
    ));
    p.b.push(
        x100_core::party::Actor::Daemon,
        x100_core::event::ProjectEvent::Lease {
            lease: warm.lease,
            event: LeaseEvent::Stopped(StopReason::StoppedByBuilder),
        },
    );
    let without_it = occupied(cap, None);
    let decided = choose(&world(&d, p.state(), &installed, &without_it, START), &need);
    assert!(
        matches!(&decided, Err(why) if why.iter().any(|w| matches!(w, Incompatible::MachineFull { .. }))),
        "no room is freed for a connection that has gone: {decided:?}"
    );
    let replace = Need {
        pick: x100_router::Pick {
            effort: Some(High),
            ..Default::default()
        },
        ..need
    };
    let decided = choose(
        &world(&d, p.state(), &installed, &without_it, START),
        &replace,
    );
    assert!(
        matches!(&decided, Err(why) if why.iter().any(|w| matches!(w, Incompatible::MachineFull { .. }))),
        "no room is freed for a connection that has gone: {decided:?}"
    );
}

struct OneLogin {
    p: Project,
    daemon: x100_core::fold::DaemonState,
    tasks: std::collections::BTreeMap<x100_core::id::AgentId, x100_core::id::TaskId>,
    workers: Vec<x100_core::id::AgentId>,
}

impl OneLogin {
    fn new(cap: u32, workers: u128, first: u128) -> Self {
        let mut p = Project::new(&[CHEAP], EffortRange::FULL, Money::from_dollars(50));
        p.b.builder_says("Go on.", None);
        let mut tasks = std::collections::BTreeMap::new();
        let tech_task = p.task(Low);
        tasks.insert(p.tech, tech_task);
        let tech_run = p.open_run(p.tech, tech_task, None);
        let workers: Vec<_> = (first..first + workers)
            .map(x100_core::id::AgentId::from_u128)
            .collect();
        for w in &workers {
            p.b.push(
                Actor::Agent(p.tech),
                ProjectEvent::AgentAdded(Agent {
                    id: *w,
                    name: "Builder".into(),
                }),
            );
            let t = p.b.open_delegated(Party::Agent(p.tech), *w, "w", "a", Low);
            p.open_run(*w, t, Some(tech_run));
            tasks.insert(*w, t);
        }
        let daemon = daemon_on_login(8, &[], true, Some((CHEAP_LOGIN, cap)));
        OneLogin {
            p,
            daemon,
            tasks,
            workers,
        }
    }

    fn ask(
        &self,
        agent: x100_core::id::AgentId,
        all: &[&x100_core::fold::ProjectState],
    ) -> Result<Decision, Vec<Incompatible>> {
        let installed = installed();
        let occupancy = x100_router::Occupancy::count(all.iter().copied(), &self.daemon);
        choose(
            &world(&self.daemon, self.p.state(), &installed, &occupancy, START),
            &Need {
                agent,
                task: self.tasks.get(&agent).copied(),
                purpose: RunPurpose::Work,
                warm: None,
                avoid: Default::default(),
                in_flight: false,
                pick: Default::default(),
                advisory_effort: None,
                wider_than: None,
                resumes: None,
            },
        )
    }

    fn start(&mut self, agent: x100_core::id::AgentId) -> Result<(), Vec<Incompatible>> {
        let decision = self.ask(agent, &[self.p.state()])?;
        self.started(agent, decision);
        Ok(())
    }

    fn started(&mut self, agent: x100_core::id::AgentId, decision: Decision) {
        let Decision::Start { choice, .. } = decision else {
            panic!("expected a start, got {decision:?}");
        };
        assert_eq!(choice.harness, CHEAP);
        let on = HarnessModel {
            harness: choice.harness,
            model: choice.model,
        };
        self.p
            .b
            .grant_lease(agent, on, choice.effort, LeaseStart::Wake);
    }

    fn kept() -> Vec<Incompatible> {
        vec![
            Incompatible::NothingAllowed,
            Incompatible::LoginKeptForDelegators {
                login: Login(CHEAP_LOGIN.into()),
            },
        ]
    }

    fn full() -> Vec<Incompatible> {
        vec![
            Incompatible::NothingAllowed,
            Incompatible::LoginFull {
                login: Login(CHEAP_LOGIN.into()),
            },
        ]
    }
}

#[test]
fn workers_leave_a_slot_on_the_login_for_each_lead_and_tech_without_a_connection() {
    let mut t = OneLogin::new(4, 4, 10);
    let mut refused = Vec::new();
    for w in t.workers.clone() {
        if let Err(why) = t.start(w) {
            refused.push(why);
        }
    }
    assert_eq!(refused, vec![OneLogin::kept(), OneLogin::kept()]);
    t.start(t.p.tech)
        .expect("the lead gets one of the kept slots");
    assert_eq!(t.start(t.workers[2]), Err(OneLogin::kept()));
    t.start(t.p.lead)
        .expect("the project lead gets the last slot");
    assert_eq!(t.start(t.workers[2]), Err(OneLogin::full()));
}

#[test]
fn a_lead_or_tech_is_never_refused_for_the_slots_kept_for_managers() {
    for cap in 1..=5u32 {
        for live in 0..=cap {
            let mut t = OneLogin::new(cap, u128::from(live) + 1, 10);
            for &w in &t.workers.clone()[..live as usize] {
                let on = small();
                t.p.b.grant_lease(w, on, Low, LeaseStart::Wake);
            }
            let waiting = t.workers[live as usize];
            let all = [t.p.state()];
            let full = Err(OneLogin::full());
            for manager in [t.p.lead, t.p.tech] {
                let got = t.ask(manager, &all);
                if live < cap {
                    assert!(
                        matches!(got, Ok(Decision::Start { .. })),
                        "cap {cap}, {live} live: a manager got {got:?}"
                    );
                } else {
                    assert_eq!(got, full, "cap {cap}, {live} live");
                }
            }
            let kept = 2.min(cap - 1);
            let got = t.ask(waiting, &all);
            if live >= cap {
                assert_eq!(got, full, "cap {cap}, {live} live");
            } else if live + kept >= cap {
                assert_eq!(got, Err(OneLogin::kept()), "cap {cap}, {live} live");
            } else {
                assert!(
                    matches!(got, Ok(Decision::Start { .. })),
                    "cap {cap}, {live} live: a worker got {got:?}"
                );
            }
        }
    }
}

#[test]
fn an_idle_projects_lead_and_tech_keep_no_slots() {
    let idle = Project::new(&[CHEAP], EffortRange::FULL, Money::from_dollars(50));
    let mut ours = OneLogin::new(4, 4, 20);
    let mut started = 0;
    for w in ours.workers.clone() {
        match ours.ask(w, &[idle.state(), ours.p.state()]) {
            Ok(d) => {
                ours.started(w, d);
                started += 1;
            }
            Err(why) => {
                assert_eq!(why, OneLogin::kept());
                break;
            }
        }
    }
    assert_eq!(
        started, 2,
        "two slots are kept for our project lead and lead, none for theirs"
    );
}

#[test]
fn another_projects_workers_leave_the_slots_kept_for_managers() {
    let ours = OneLogin::new(6, 1, 10);
    let mut theirs = OneLogin::new(6, 3, 20);
    theirs.start(theirs.p.lead).unwrap();
    theirs.start(theirs.p.tech).unwrap();
    for w in theirs.workers.clone() {
        let decision = theirs.ask(w, &[ours.p.state(), theirs.p.state()]);
        match decision {
            Ok(d) => theirs.started(w, d),
            Err(why) => {
                assert_eq!(why, OneLogin::kept());
                assert_eq!(theirs.p.state().live_leases().count(), 4);
                return;
            }
        }
    }
    panic!("their workers took the slots our project lead and lead need");
}

#[test]
fn a_workers_pick_waits_for_the_next_route_and_yields_to_fix_subagents() {
    use x100_core::message::ChatPick;
    use x100_core::run::{Chosen, PlannedReason};
    use x100_router::{hand_off, pick_for};

    let mut p = Project::new(&[CHEAP, DEAR], EffortRange::FULL, Money::from_dollars(50));
    let task = p.task(Medium);
    let warm = p.warm(mid(), Medium, 100);
    let grant = p.state().lease(warm.lease).unwrap().grant.clone();
    let pick = ChatPick {
        model: Some(large().model),
        effort: Some(High),
        fix_subagents: false,
    };
    p.deliver(
        p.tech,
        x100_core::inbox::InboxItem::Nudge { task, turns: 1 },
    );
    p.b.turn(warm.lease, 1, |b| {
        b.push(
            Actor::Builder,
            ProjectEvent::AgentPickSet {
                agent: p.tech,
                pick: Some(pick.clone()),
            },
        );
        let active = b.state().lease(warm.lease).unwrap();
        assert_eq!(active.state, x100_core::run::LeaseState::Running);
        assert_eq!(active.grant, grant);
    });
    assert!(!pick_for(p.state(), p.lead, RunPurpose::Lead).any());
    let daemon = daemon(8, &[]);
    let installed = installed();
    let occupancy = occupied(1, None);
    let w = world(&daemon, p.state(), &installed, &occupancy, START);
    assert_eq!(hand_off(&w, warm.lease), Some(PlannedReason::Picked));
    let need = Need {
        agent: p.tech,
        task: Some(task),
        purpose: RunPurpose::Work,
        warm: Some(warm),
        avoid: Default::default(),
        in_flight: true,
        pick: pick_for(p.state(), p.tech, RunPurpose::Work),
        advisory_effort: Some(Medium),
        wider_than: None,
        resumes: None,
    };
    let Ok(Decision::Start {
        choice,
        ending: Some(ending),
    }) = choose(&w, &need)
    else {
        panic!("the new pick replaces the warm connection");
    };
    assert_eq!(ending.why, RetireReason::Unfit(Unfit::NotPicked));
    assert_eq!(choice.chosen, Chosen::Pick);
    assert_eq!(choice.model, large().model);
    assert_eq!(choice.effort, High);
    p.b.push(
        Actor::Builder,
        ProjectEvent::ChatPickSet(Some(ChatPick {
            model: Some(small().model),
            effort: Some(Low),
            fix_subagents: true,
        })),
    );
    let fixed = pick_for(p.state(), p.tech, RunPurpose::Work);
    assert!(fixed.fixed);
    assert_eq!(fixed.model, Some(small().model));
    assert_eq!(fixed.effort, None);
    p.b.push(Actor::Builder, ProjectEvent::ChatPickSet(None));
    let replayed = x100_core::fold::ProjectState::fold(&p.b.finish()).unwrap();
    assert_eq!(replayed.agent_pick(p.tech), Some(&pick));
    assert_eq!(pick_for(&replayed, p.tech, RunPurpose::Work), need.pick);
}

#[test]
fn local_picks_cannot_relax_task_or_project_constraints() {
    for setup in [
        Setup {
            model: Some(small().model),
            needs: High,
            ..base()
        },
        Setup {
            effort: Some(Medium),
            needs: High,
            ..base()
        },
        Setup {
            effort: Some(High),
            range: (Low, Medium),
            ..base()
        },
    ] {
        assert_eq!(
            run(&setup),
            Expect::Waits(vec![Incompatible::NoEffortInRange])
        );
    }
    assert_eq!(
        run(&Setup {
            model: Some(large().model),
            effort: Some(Max),
            list: vec![entry(mid(), High)],
            ..base()
        }),
        Expect::Start(mid(), High)
    );
}

#[test]
fn an_agent_woken_after_its_task_is_done_keeps_that_tasks_list_unless_a_model_is_picked() {
    use x100_core::task::TaskEvent;

    let mut p = Project::new(&[CHEAP, DEAR], EffortRange::FULL, Money::from_dollars(50));
    let task = p.task_on(Low, vec![entry(large(), Medium)]);
    let worker = p.warm(large(), Medium, 100).lease;
    let daemon = daemon(8, &[]);
    let installed = installed();
    let occupancy = occupied(0, None);
    let woken = |p: &Project, model: Option<HarnessModel>, effort: Option<Effort>| {
        let need = Need {
            agent: p.tech,
            task: None,
            purpose: RunPurpose::Work,
            warm: None,
            avoid: Default::default(),
            in_flight: false,
            pick: x100_router::Pick {
                model: model.map(|m| m.model),
                effort,
                fixed: false,
            },
            advisory_effort: None,
            wider_than: None,
            resumes: None,
        };
        let w = world(&daemon, p.state(), &installed, &occupancy, START);
        match choose(&w, &need) {
            Ok(Decision::Start { choice, .. }) => (choice.model, choice.effort),
            other => panic!("the woken agent gets no connection: {other:?}"),
        }
    };

    p.b.report(worker, task, "Done.");
    assert_eq!(woken(&p, None, None), (large().model, Medium), "in review");

    let done = [
        (
            Actor::Agent(p.lead),
            TaskEvent::Reviewed(x100_core::task::Verdict::Accept),
        ),
        (
            Actor::Daemon,
            TaskEvent::Merged {
                commit: x100_core::testing::commit("merge"),
            },
        ),
    ];
    for (by, event) in done {
        p.b.push(by, ProjectEvent::Task { task, event });
    }
    assert!(p.state().task(task).unwrap().state.is_finished());
    assert_eq!(woken(&p, None, None), (large().model, Medium), "done");
    for effort in [Low, Medium, High] {
        assert_eq!(
            woken(&p, None, Some(effort)),
            (large().model, Medium),
            "only the effort {effort:?} is picked"
        );
    }
    assert_eq!(woken(&p, Some(small()), None).0, small().model, "picked");
}
