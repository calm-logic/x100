//! The choice as a table: ranges, allow-lists, cool-offs, full machines and logins, budgets, the
//! warm driver, and nothing compatible with every reason why.

mod common;

use common::*;
use x100_core::agent::{Agent, Position};
use x100_core::driver::{
    BringUnder, DriverEvent, Incompatible, Purpose, RetireReason, StartReason, Unfit,
};
use x100_core::effort::{Effort, EffortRange};
use x100_core::event::ProjectEvent;
use x100_core::harness::Login;
use x100_core::harness::{HarnessModel, ModelName};
use x100_core::id::{HarnessId, TrialId};
use x100_core::ledger::{BudgetReached, Payer};
use x100_core::money::Money;
use x100_core::party::{Actor, Party};
use x100_core::testing::START;
use x100_core::trial::Arm;
use x100_router::{Compact, Decision, Ending, Need, choose, slot};

use Effort::*;

#[derive(Clone)]
struct Setup {
    /// The harnesses the builder allows.
    allowed: Vec<HarnessId>,
    range: (Effort, Effort),
    needs: Effort,
    budget: u64,
    total: u64,
    lead_spent: u64,
    project_spent: u64,
    lab_spent: u64,
    cooling: Vec<HarnessModel>,
    /// Models whose drivers already failed on the task.
    avoid: Vec<HarnessModel>,
    cap: u32,
    occupied: u32,
    /// The cheap harness runs in a terminal on a login with this many drivers live.
    /// The cheap harness on a login: its cap per login, and how many drivers it has live.
    cheap_login: Option<(u32, u32)>,
    /// The lead's warm driver: its model, effort and context used.
    warm: Option<(HarnessModel, Effort, u64)>,
    lab: bool,
    /// The builder narrows the range after the warm driver started.
    narrow_to: Option<(Effort, Effort)>,
    /// A task the warm driver carried was accepted since it last compacted.
    accepted: bool,
    /// The warm driver compacted since its last turn.
    compacted: bool,
    compaction: bool,
    /// Override `compact_at_context` percent when `Some`.
    compact_at: Option<u8>,
    /// Explicit model override for this turn (`None` = Auto).
    model: Option<x100_core::harness::ModelName>,
    /// Explicit effort override for this turn (`None` = Auto).
    effort: Option<Effort>,
    /// `model` is the chat pick's, to which subagents are fixed.
    fixed: bool,
    /// The models and efforts the lead's task is to run on, in order.
    list: Vec<x100_core::harness::ModelChoice>,
    /// The dear harness's model has this context window instead of the common one.
    dear_window: Option<u64>,
    /// A model with this window refused the task's prompt as too long.
    wider_than: Option<u64>,
}

fn base() -> Setup {
    Setup {
        allowed: vec![CHEAP, DEAR],
        range: (Low, Max),
        needs: Low,
        budget: 10,
        total: 50,
        lead_spent: 0,
        project_spent: 0,
        lab_spent: 0,
        cooling: vec![],
        avoid: vec![],
        cap: 8,
        occupied: 0,
        cheap_login: None,
        warm: None,
        lab: false,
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
    /// Compacts first, its context being past `retire_at_context`.
    CompactOverShare,
    /// Retired for a new driver, its context being past `retire_at_context`.
    ReplaceOverShare(HarnessModel, Effort, BringUnder),
    Waits(Vec<Incompatible>),
}

const CHEAP_LOGIN: &str = "/home/builder/.cheap";

const LEAD: x100_core::id::AgentId = x100_core::id::AgentId::from_u128(2);

fn run(s: &Setup) -> Expect {
    let range = EffortRange::new(s.range.0, s.range.1).unwrap();
    let mut p = Project::new(
        &s.allowed,
        range,
        Money::from_dollars(s.budget),
        Money::from_dollars(s.total),
    );
    let warm = s.warm.clone().map(|(of, effort, used)| {
        // The warm driver carried an earlier task; the one deciding now is new.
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
        p.set_effort(p.lead, EffortRange::new(min, max).unwrap());
    }
    if s.lead_spent > 0 {
        p.spend(Payer::Lead(p.lead), s.lead_spent);
    }
    if s.project_spent > 0 {
        p.spend(Payer::Project, s.project_spent);
    }
    if s.lab_spent > 0 {
        p.spend(Payer::Lab, s.lab_spent);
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
        let harness = p.state().driver(w.driver).unwrap().driver.harness;
        occupancy.take(&slot(&daemon, harness, MACHINE));
    }
    let need = Need {
        agent: p.lead,
        task: None,
        purpose: if s.lab {
            Purpose::Lab {
                trial: TrialId::from_u128(1),
                arm: Arm::Changed,
                run: 1,
            }
        } else {
            Purpose::Work
        },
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
    let budget = |r| Incompatible::Budget(r);
    let cases: Vec<(&str, Setup, Expect)> = vec![
        (
            "a legacy lead assignment targets Mid even when Small is cheaper",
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
            "a model whose driver failed on the task is skipped for the next cheapest",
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
            "a skip never makes a driver that fails a rule compatible",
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
            "a login at its cap of terminal drivers is skipped",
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
            "a lead at its budget starts nothing",
            Setup {
                lead_spent: 10_000_000,
                ..base()
            },
            Expect::Waits(vec![budget(BudgetReached::Lead(LEAD))]),
        ),
        (
            "a lead just under its budget starts",
            Setup {
                lead_spent: 9_999_999,
                ..base()
            },
            Expect::Start(mid(), Medium),
        ),
        (
            "a project at its total starts nothing, whatever the lead has left",
            Setup {
                project_spent: 50_000_000,
                ..base()
            },
            Expect::Waits(vec![budget(BudgetReached::Project)]),
        ),
        (
            "a lab driver stops at the lab's cap",
            // The lab's cap is a tenth of the total: five dollars of fifty.
            Setup {
                lab: true,
                lab_spent: 5_000_000,
                ..base()
            },
            Expect::Waits(vec![budget(BudgetReached::Lab)]),
        ),
        (
            "a compatible warm driver is reused",
            Setup {
                warm: Some((mid(), Medium, 10_000)),
                ..base()
            },
            Expect::Reuse,
        ),
        (
            "a warm driver above the new task's required effort stays warm",
            Setup {
                warm: Some((mid(), High, 10_000)),
                needs: Medium,
                ..base()
            },
            Expect::Reuse,
        ),
        (
            "a task needing more effort than the warm driver has gets a new driver",
            Setup {
                warm: Some((small(), Low, 10_000)),
                needs: High,
                ..base()
            },
            Expect::Replace(mid(), High, RetireReason::Unfit(Unfit::EffortChanged)),
        ),
        (
            "a warm driver below a narrowed range gets a new driver",
            Setup {
                warm: Some((small(), Low, 10_000)),
                narrow_to: Some((High, Max)),
                ..base()
            },
            Expect::Replace(mid(), High, RetireReason::Unfit(Unfit::RangeNarrowed)),
        ),
        (
            "a warm driver past retire_at_context compacts before its next turn",
            Setup {
                warm: Some((mid(), Medium, 150_000)),
                ..base()
            },
            Expect::CompactOverShare,
        ),
        (
            "a warm driver at exactly retire_at_context is not past it, and is reused",
            Setup {
                warm: Some((mid(), Medium, 100_000)),
                ..base()
            },
            Expect::Reuse,
        ),
        (
            "a warm driver past retire_at_context whose harness cannot compact is retired for a new one",
            Setup {
                warm: Some((small(), Low, 150_000)),
                compaction: false,
                ..base()
            },
            Expect::ReplaceOverShare(mid(), Medium, BringUnder::CannotCompact),
        ),
        (
            "a warm driver still past retire_at_context after compacting is retired for a new one",
            Setup {
                warm: Some((small(), Low, 150_000)),
                compacted: true,
                ..base()
            },
            Expect::ReplaceOverShare(mid(), Medium, BringUnder::StillOver),
        ),
        (
            "a warm driver past retire_at_context compacts for being past it even after an accepted task",
            Setup {
                warm: Some((mid(), Medium, 150_000)),
                accepted: true,
                ..base()
            },
            Expect::CompactOverShare,
        ),
        (
            "a warm driver whose harness was turned off gets a new driver",
            Setup {
                warm: Some((large(), Low, 10_000)),
                allowed: vec![CHEAP],
                ..base()
            },
            Expect::Replace(mid(), Medium, RetireReason::Unfit(Unfit::Disallowed)),
        ),
        (
            "a warm driver whose model cools off gets a new driver",
            Setup {
                warm: Some((small(), Low, 10_000)),
                cooling: vec![small()],
                ..base()
            },
            Expect::Replace(mid(), Medium, RetireReason::Unfit(Unfit::CoolingOff)),
        ),
        (
            "a warm driver on a full machine is still reused: it holds its room",
            Setup {
                warm: Some((mid(), Medium, 10_000)),
                cap: 1,
                ..base()
            },
            Expect::Reuse,
        ),
        (
            "after a task it carried was accepted, a warm driver below compact_at_context is reused without compacting",
            Setup {
                warm: Some((mid(), Medium, 10_000)),
                accepted: true,
                ..base()
            },
            Expect::Reuse,
        ),
        (
            "after an accepted task, a warm driver at or past compact_at_context compacts before its next turn",
            Setup {
                warm: Some((mid(), Medium, 90_000)),
                accepted: true,
                compact_at: Some(40),
                ..base()
            },
            Expect::CompactThenReuse,
        ),
        (
            "after an accepted task with compact_at_context at 0, even a lightly filled warm driver compacts",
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
            "a warm driver takes no turn once the budget is reached",
            Setup {
                warm: Some((mid(), Medium, 10_000)),
                lead_spent: 10_000_000,
                ..base()
            },
            Expect::Waits(vec![budget(BudgetReached::Lead(LEAD))]),
        ),
        (
            "an unfit warm driver is not ended when nothing else would do",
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
    // With no refusal the lead's task runs on its tier's cheapest, whatever the windows.
    let wide = Setup {
        dear_window: Some(1_000_000),
        ..base()
    };
    assert_eq!(run(&wide), Expect::Start(mid(), Medium));
    // A model with a 200,000-token window refused the prompt: the one with a larger window comes
    // before the tier and the price.
    let refused = Setup {
        wider_than: Some(200_000),
        ..wide
    };
    assert_eq!(run(&refused), Expect::Start(large(), Low));
    // It is a preference, not a rule: with no larger window, price decides as before, and a
    // larger one that is cooling off is passed over.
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
    // `mid` at Medium and High cost the same: Medium wins.
    assert_eq!(run(&base()), Expect::Start(mid(), Medium));
    // Two harnesses with the same price at the same effort: the lower harness id wins, every time.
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
        lead_spent: 10_000_000,
        ..base()
    });
    let raised = run(&Setup {
        lead_spent: 10_000_000,
        budget: 20,
        ..base()
    });
    assert!(matches!(stopped, Expect::Waits(_)));
    assert_eq!(raised, Expect::Start(mid(), Medium));
}

#[test]
fn explicit_model_and_effort_override_auto_and_retire_mismatched_warm_driver() {
    // This legacy assignment targets Mid in Auto.
    assert_eq!(run(&base()), Expect::Start(mid(), Medium));

    // Picking `large` explicitly starts it, using its lowest
    // effort that meets the turn's need (`Low`).
    assert_eq!(
        run(&Setup {
            model: Some(large().model),
            ..base()
        }),
        Expect::Start(large(), Low)
    );

    // Picking `large` at `Max` effort starts `large` at `Max` directly.
    assert_eq!(
        run(&Setup {
            model: Some(large().model),
            effort: Some(Max),
            ..base()
        }),
        Expect::Start(large(), Max)
    );

    // A warm `small` driver is retired when the builder selects `large` for the next turn.
    assert_eq!(
        run(&Setup {
            warm: Some((small(), Low, 10_000)),
            model: Some(large().model),
            effort: Some(High),
            ..base()
        }),
        Expect::Replace(large(), High, RetireReason::Unfit(Unfit::NotPicked))
    );

    // A warm `large` driver at `Medium` is retired when the builder raises effort to `Max`.
    assert_eq!(
        run(&Setup {
            warm: Some((large(), Medium, 10_000)),
            model: Some(large().model),
            effort: Some(Max),
            ..base()
        }),
        Expect::Replace(large(), Max, RetireReason::Unfit(Unfit::EffortChanged))
    );

    // A warm `large` driver already matching the chosen model and effort is reused.
    assert_eq!(
        run(&Setup {
            warm: Some((large(), High, 10_000)),
            model: Some(large().model),
            effort: Some(High),
            ..base()
        }),
        Expect::Reuse
    );

    // Picking a model on a disallowed harness does not silently fall back to another model.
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
fn a_lead_fixed_to_the_chat_picks_model_runs_on_it_at_its_own_effort() {
    let fixed = |model: HarnessModel| Setup {
        model: Some(model.model),
        fixed: true,
        ..base()
    };
    // Its tier would choose `mid`; fixed to `small`, it runs on `small` at the least effort its
    // task needs.
    assert_eq!(run(&fixed(small())), Expect::Start(small(), Low));
    // Its task's list names `mid`, which the fixed model overrides.
    assert_eq!(
        run(&Setup {
            list: vec![entry(mid(), High)],
            ..fixed(large())
        }),
        Expect::Start(large(), Low)
    );
    // Its range is High to Max, which `small` offers nothing in: it runs at `small`'s highest
    // level rather than wait.
    assert_eq!(
        run(&Setup {
            range: (High, Max),
            ..fixed(small())
        }),
        Expect::Start(small(), Medium)
    );
    // Fixed to a model the project allows no harness of, it waits, naming the model.
    assert_eq!(
        run(&Setup {
            allowed: vec![CHEAP],
            ..fixed(large())
        }),
        Expect::Waits(vec![Incompatible::PickNotOffered(large().model)])
    );
    // A warm driver on another model is retired for the fixed one.
    assert_eq!(
        run(&Setup {
            warm: Some((mid(), Medium, 10_000)),
            ..fixed(small())
        }),
        Expect::Replace(small(), Low, RetireReason::Unfit(Unfit::NotPicked))
    );
}

#[test]
fn legacy_assignments_recover_parent_tier_from_ended_driver_history() {
    // This models a restart: the assignment predates `parent_tier`, while the ended parent
    // driver remains in the project log and identifies the parent's Top model.
    let mut p = Project::new(
        &[CHEAP, DEAR],
        EffortRange::FULL,
        Money::from_dollars(10),
        Money::from_dollars(50),
    );
    let parent_driver = p.b.start_driver(p.ceo, large(), High, StartReason::Wake);
    p.b.turn(parent_driver, 0, |_| {});
    p.b.push(
        Actor::Daemon,
        ProjectEvent::Driver {
            driver: parent_driver,
            event: DriverEvent::Retired(RetireReason::WarmTooLong),
        },
    );

    let manager_task = p.task(Low);
    let leaf = x100_core::id::AgentId::from_u128(3);
    p.b.push(
        Actor::Agent(p.ceo),
        ProjectEvent::AgentAdded(Agent {
            id: leaf,
            role: "Leaf".into(),
            charter: "c".into(),
            position: Position::Worker {
                parent: p.ceo,
                effort: Some(EffortRange::FULL),
                manager: false,
                budget: None,
            },
            appearance: Default::default(),
            max_concurrency: 1,
        }),
    );
    let leaf_task =
        p.b.open_delegated(Party::Agent(p.ceo), leaf, "leaf", "a", Low);
    let daemon = daemon(8, &[]);
    let installed = installed();
    let occupancy = occupied(0, None);
    let pick = |agent, task| {
        choose(
            &world(&daemon, p.state(), &installed, &occupancy, START),
            &Need {
                agent,
                task: Some(task),
                purpose: Purpose::Work,
                warm: None,
                avoid: Default::default(),
                in_flight: false,
                pick: Default::default(),
                advisory_effort: None,
                wider_than: None,
            },
        )
        .unwrap()
    };
    let manager = match pick(p.lead, manager_task) {
        Decision::Start { choice, .. } => choice,
        other => panic!("expected a manager start, got {other:?}"),
    };
    let leaf = match pick(leaf, leaf_task) {
        Decision::Start { choice, .. } => choice,
        other => panic!("expected a leaf start, got {other:?}"),
    };
    assert_eq!(manager.model, large().model);
    assert_eq!(manager.effort, Low);
    assert_eq!(leaf.model, mid().model);
    assert_eq!(leaf.effort, Medium);
}

fn entry(of: HarnessModel, effort: Effort) -> x100_core::harness::ModelChoice {
    x100_core::harness::ModelChoice {
        harness: Some(of.harness),
        model: of.model,
        effort,
    }
}

/// PRD-83: a task's list of models is followed in its order, over the cheapest, and fails over
/// down the list when an entry cannot run it.
#[test]
fn a_tasks_list_is_followed_in_order_and_fails_over_down_it() {
    // The first entry is taken over the cheaper `small`, at the entry's effort.
    assert_eq!(
        run(&Setup {
            list: vec![entry(large(), High), entry(mid(), Medium)],
            ..base()
        }),
        Expect::Start(large(), High)
    );
    // Its first entry cooling off, the second runs it.
    assert_eq!(
        run(&Setup {
            list: vec![entry(large(), High), entry(mid(), Medium)],
            cooling: vec![large()],
            ..base()
        }),
        Expect::Start(mid(), Medium)
    );
    // Its first entry failed on the task: the next is tried first.
    assert_eq!(
        run(&Setup {
            list: vec![entry(large(), High), entry(mid(), Medium)],
            avoid: vec![large()],
            ..base()
        }),
        Expect::Start(mid(), Medium)
    );
    // Its first entry's harness disallowed, the second runs it.
    assert_eq!(
        run(&Setup {
            allowed: vec![CHEAP],
            list: vec![entry(large(), High), entry(mid(), Medium)],
            ..base()
        }),
        Expect::Start(mid(), Medium)
    );
    // No entry can run it: automatic routing targets Mid.
    assert_eq!(
        run(&Setup {
            allowed: vec![CHEAP],
            list: vec![entry(large(), High)],
            ..base()
        }),
        Expect::Start(mid(), Medium)
    );
    // A warm driver yields to an earlier eligible entry.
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

/// tsk_01M8J21K21AWCJDCW1KP2QWSP6: the loop keeps a warm driver in its list until it hears the
/// driver's task end, but the driver records its end and gives its room back before that. A turn
/// decided in between was handed that driver as warm. The router freed its room again for the
/// driver that replaced it, so the machine ran one over its cap, or reused a driver that was gone.
/// A warm driver whose end is in the log is no warm driver: nothing is reused or freed for it.
#[test]
fn a_warm_driver_that_has_ended_is_neither_reused_nor_its_room_freed_again() {
    use x100_core::driver::{DriverEvent, StopReason};
    use x100_core::inbox::InboxItem;
    let cap = 2;
    let d = daemon(cap, &[]);
    let mut p = Project::new(
        &[CHEAP],
        EffortRange::FULL,
        Money::from_dollars(10),
        Money::from_dollars(50),
    );
    p.task(Low);
    let warm = p.warm(mid(), Medium, 10_000);
    let need = Need {
        agent: p.lead,
        task: None,
        purpose: Purpose::Work,
        warm: Some(warm.clone()),
        avoid: Default::default(),
        in_flight: false,
        pick: Default::default(),
        advisory_effort: None,
        wider_than: None,
    };
    // While it is live it holds its room, one of the cap's two, and takes the next turn.
    let installed = installed();
    let task = p.state().current_task(p.lead).unwrap().task.id;
    p.deliver(p.lead, InboxItem::Nudge { task, turns: 1 });
    let with_it = occupied(cap, None);
    assert!(matches!(
        choose(&world(&d, p.state(), &installed, &with_it, START), &need),
        Ok(Decision::Reuse { .. })
    ));
    // The builder stopped it, which is in the log, and its room went back, which another
    // agent's driver took: the machine is full without it.
    p.b.push(
        x100_core::party::Actor::Daemon,
        x100_core::event::ProjectEvent::Driver {
            driver: warm.driver,
            event: DriverEvent::Stopped(StopReason::ReplacedByBuilder),
        },
    );
    let without_it = occupied(cap, None);
    let decided = choose(&world(&d, p.state(), &installed, &without_it, START), &need);
    assert!(
        matches!(&decided, Err(why) if why.iter().any(|w| matches!(w, Incompatible::MachineFull { .. }))),
        "no room is freed for a driver that has gone: {decided:?}"
    );
    // Nor when the turn wants it replaced, which freed its room for the replacement and ran the
    // machine over its cap.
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
        "no room is freed for a driver that has gone: {decided:?}"
    );
}

/// A project that may run on the cheap harness alone, on a login capped at `cap` terminal
/// drivers: the chief, the lead with a task, and workers under the lead, each with a task.
struct OneLogin {
    p: Project,
    daemon: x100_core::fold::DaemonState,
    tasks: std::collections::BTreeMap<x100_core::id::AgentId, x100_core::id::TaskId>,
    workers: Vec<x100_core::id::AgentId>,
}

impl OneLogin {
    fn new(cap: u32, workers: u128, first: u128) -> Self {
        let mut p = Project::new(
            &[CHEAP],
            EffortRange::FULL,
            Money::from_dollars(10),
            Money::from_dollars(50),
        );
        // The builder's message waits for the chief and the lead's task for the lead: both have
        // work in reach, so both keep a slot until they hold a driver.
        p.b.builder_says("Go on.", None);
        let mut tasks = std::collections::BTreeMap::new();
        tasks.insert(p.lead, p.task(Low));
        let workers: Vec<_> = (first..first + workers)
            .map(x100_core::id::AgentId::from_u128)
            .collect();
        for w in &workers {
            p.b.push(
                Actor::Agent(p.lead),
                ProjectEvent::AgentAdded(Agent {
                    id: *w,
                    role: "Builder".into(),
                    charter: "c".into(),
                    position: Position::Worker {
                        parent: p.lead,
                        effort: None,
                        manager: false,
                        budget: None,
                    },
                    appearance: Default::default(),
                    max_concurrency: 1,
                }),
            );
            let t = p.b.open_delegated(Party::Agent(p.lead), *w, "w", "a", Low);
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

    /// `agent`'s next turn, counting the live drivers and managers of every project in `all`.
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
                purpose: Purpose::Work,
                warm: None,
                avoid: Default::default(),
                in_flight: false,
                pick: Default::default(),
                advisory_effort: None,
                wider_than: None,
            },
        )
    }

    /// Asks for `agent` within its own project alone, and starts what is chosen.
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
            .start_driver(agent, on, choice.effort, StartReason::Wake);
    }

    /// Why a driver is refused: the dear harness is not allowed, and the cheap one's login
    /// keeps its slots for managers.
    fn kept() -> Vec<Incompatible> {
        vec![
            Incompatible::NothingAllowed,
            Incompatible::LoginKeptForManagers {
                login: Login(CHEAP_LOGIN.into()),
            },
        ]
    }

    /// The same, with the login at its cap.
    fn full() -> Vec<Incompatible> {
        vec![
            Incompatible::NothingAllowed,
            Incompatible::LoginFull {
                login: Login(CHEAP_LOGIN.into()),
            },
        ]
    }
}

/// Workers that start first stop where only a slot for each chief and lead without a driver is
/// left, so the lead still gets a driver to review and merge with, and so does the chief.
/// Without the slots, the workers took every slot and the lead waited with the login full.
#[test]
fn workers_leave_a_slot_on_the_login_for_each_chief_and_lead_without_a_driver() {
    let mut t = OneLogin::new(4, 4, 10);
    let mut refused = Vec::new();
    for w in t.workers.clone() {
        if let Err(why) = t.start(w) {
            refused.push(why);
        }
    }
    assert_eq!(refused, vec![OneLogin::kept(), OneLogin::kept()]);
    t.start(t.p.lead)
        .expect("the lead gets one of the kept slots");
    // The lead has its driver now: the last slot is the chief's, still kept from the workers.
    assert_eq!(t.start(t.workers[2]), Err(OneLogin::kept()));
    t.start(t.p.ceo).expect("the chief gets the last slot");
    assert_eq!(t.start(t.workers[2]), Err(OneLogin::full()));
}

/// The slots kept are only a worker's limit. Whatever the cap and however many workers are
/// live under it, the chief and the lead start a driver while the login has any slot free, and
/// a worker is refused for the kept slots exactly when the rest are taken. At most all but one
/// slot is kept, so worker work goes on even where the managers are as many as the cap.
#[test]
fn a_chief_or_lead_is_never_refused_for_the_slots_kept_for_managers() {
    for cap in 1..=5u32 {
        for live in 0..=cap {
            let mut t = OneLogin::new(cap, u128::from(live) + 1, 10);
            // The live workers started before the slots were kept, or under a higher cap.
            for &w in &t.workers.clone()[..live as usize] {
                let on = small();
                t.p.b.start_driver(w, on, Low, StartReason::Wake);
            }
            let waiting = t.workers[live as usize];
            let all = [t.p.state()];
            let full = Err(OneLogin::full());
            for manager in [t.p.ceo, t.p.lead] {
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

/// A chief or lead with nothing in reach keeps no slot: an idle project on a shared login would
/// otherwise hold back every other project's workers. Here theirs is idle, with its chief and lead
/// given nothing, so our workers leave room for our own chief and lead alone.
#[test]
fn an_idle_projects_chief_and_lead_keep_no_slots() {
    let idle = Project::new(
        &[CHEAP],
        EffortRange::FULL,
        Money::from_dollars(10),
        Money::from_dollars(50),
    );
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
        "two slots are kept for our chief and lead, none for theirs"
    );
}

/// A login's cap counts every project's drivers, so the slots it keeps are for the managers of
/// every project that may run on it: another project's workers leave them too.
#[test]
fn another_projects_workers_leave_the_slots_kept_for_managers() {
    let ours = OneLogin::new(6, 0, 10);
    let mut theirs = OneLogin::new(6, 3, 20);
    // Their chief and lead hold drivers; ours have none, and keep two slots.
    theirs.start(theirs.p.ceo).unwrap();
    theirs.start(theirs.p.lead).unwrap();
    for w in theirs.workers.clone() {
        let decision = theirs.ask(w, &[ours.p.state(), theirs.p.state()]);
        match decision {
            Ok(d) => theirs.started(w, d),
            Err(why) => {
                assert_eq!(why, OneLogin::kept());
                assert_eq!(theirs.p.state().live_drivers().count(), 4);
                return;
            }
        }
    }
    panic!("their workers took the slots our chief and lead need");
}
