mod common;

use common::*;
use proptest::prelude::*;
use x100_core::agent::Agent;
use x100_core::effort::{Effort, EffortRange};
use x100_core::event::{DaemonEvent, ProjectEvent};
use x100_core::fold::{DaemonState, ProjectState};
use x100_core::harness::{CoolOff, HarnessModel, Machine, ProviderFailure};
use x100_core::id::{AgentId, HarnessId, JobId};
use x100_core::money::Money;
use x100_core::party::{Actor, Party};
use x100_core::project::SettingChange;
use x100_core::run::{LeaseEvent, LeaseStart, RetireReason};
use x100_core::testing::START;
use x100_router::{Decision, Need, Occupancy, Warm, choose, needs};

const CAP: u32 = 3;

#[derive(Debug, Clone)]
enum Op {
    Charge { micros: u64 },
    SetTotal { dollars: u64 },
    SetRange { a: Effort, b: Effort },
    Allow { which: usize, on: bool },
    CoolOff { which: usize, on: bool },
    Turn { who: usize, effort: Effort },
}

fn effort() -> impl Strategy<Value = Effort> {
    prop::sample::select(Effort::ALL.to_vec())
}

fn op() -> impl Strategy<Value = Op> {
    prop_oneof![
        (0..4_000_000u64).prop_map(|micros| Op::Charge { micros }),
        (0..60u64).prop_map(|dollars| Op::SetTotal { dollars }),
        (effort(), effort()).prop_map(|(a, b)| Op::SetRange { a, b }),
        (0..2usize, any::<bool>()).prop_map(|(which, on)| Op::Allow { which, on }),
        (0..3usize, any::<bool>()).prop_map(|(which, on)| Op::CoolOff { which, on }),
        (0..4usize, effort()).prop_map(|(who, effort)| Op::Turn { who, effort }),
        (0..4usize, effort()).prop_map(|(who, effort)| Op::Turn { who, effort }),
    ]
}

fn models() -> [HarnessModel; 3] {
    [small(), mid(), large()]
}

const HARNESSES: [HarnessId; 2] = [CHEAP, DEAR];

struct Run {
    p: Project,
    agents: [AgentId; 4],
    cooling: Vec<HarnessModel>,
}

impl Run {
    fn new() -> Run {
        let mut p = Project::new(&HARNESSES, EffortRange::FULL, Money::from_dollars(30));
        let (lead, tech) = (p.lead, p.tech);
        let other = AgentId::from_u128(3);
        let worker = AgentId::from_u128(4);
        for (id, name) in [(other, "Product"), (worker, "Backend")] {
            p.b.push(
                Actor::Agent(lead),
                ProjectEvent::AgentAdded(Agent {
                    id,
                    name: name.into(),
                }),
            );
        }
        Run {
            p,
            agents: [lead, tech, other, worker],
            cooling: Vec::new(),
        }
    }

    fn state(&self) -> &ProjectState {
        self.p.state()
    }

    fn daemon(&self) -> DaemonState {
        let mut events = vec![DaemonEvent::MachineAdded(Machine {
            id: MACHINE,
            name: "local".into(),
            harnesses: vec![CHEAP, DEAR],
            cap: CAP,
            passed_over: Vec::new(),
            reach: x100_core::machine::Reach::Here,
            risk_floor: x100_core::action::Risk::Low,
            health: None,
        })];
        events.extend(harnesses(true).into_iter().map(DaemonEvent::HarnessAdded));
        for (i, of) in self.cooling.iter().enumerate() {
            events.push(DaemonEvent::CoolOffStarted {
                cool_off: CoolOff {
                    of: of.clone(),
                    why: ProviderFailure::KeyRefused,
                    until: START,
                },
                ends: JobId::from_u128(500 + i as u128),
            });
        }
        fold_daemon(events)
    }

    fn apply(&mut self, op: &Op) -> Result<(), TestCaseError> {
        match *op {
            Op::Charge { micros } => self.p.spend(micros),
            Op::SetTotal { dollars } => {
                self.setting(SettingChange::Budget(Money::from_dollars(dollars)))
            }
            Op::SetRange { a, b } => self.setting(SettingChange::Effort(
                EffortRange::new(a.min(b), a.max(b)).unwrap(),
            )),
            Op::Allow { which, on } => self.setting(SettingChange::Allow {
                harness: HARNESSES[which],
                allowed: on,
            }),
            Op::CoolOff { which, on } => {
                let of = models()[which].clone();
                self.cooling.retain(|c| *c != of);
                if on {
                    self.cooling.push(of);
                }
            }
            Op::Turn { who, effort } => self.turn(self.agents[who], effort)?,
        }
        Ok(())
    }

    fn setting(&mut self, change: SettingChange) {
        self.p
            .b
            .push(Actor::Builder, ProjectEvent::SettingChanged(change));
    }

    fn turn(&mut self, agent: AgentId, effort: Effort) -> Result<(), TestCaseError> {
        let from = match self.state().parent_of(agent) {
            Some(parent) => Party::Agent(parent),
            None => Party::Builder,
        };
        self.p.b.open_delegated(from, agent, "t", "a", effort);
        let daemon = self.daemon();
        let installed = installed();
        let occupancy = Occupancy::count([self.state()], &daemon);
        let warm = self.state().acting_lease(agent).map(|lease| Warm {
            lease,
            carried: Default::default(),
            accepted: false,
            compacted: false,
        });
        let need = Need {
            agent,
            task: None,
            purpose: x100_core::run::RunPurpose::Work,
            warm: warm.clone(),
            avoid: Default::default(),
            in_flight: false,
            pick: Default::default(),
            advisory_effort: None,
            wider_than: None,
            resumes: None,
        };
        let decision = choose(
            &world(&daemon, self.state(), &installed, &occupancy, START),
            &need,
        );
        let fits = |of: &HarnessModel, effort: Effort, holds_slot: bool| {
            compatible(&daemon, self.state(), agent, of, effort, holds_slot)
        };
        match decision {
            Ok(Decision::Reuse { lease: d, .. }) => {
                prop_assert_eq!(Some(d), warm.map(|w| w.lease));
                let rec = &self.state().lease(d).unwrap().grant;
                let of = HarnessModel {
                    harness: rec.harness,
                    model: rec.model.clone(),
                };
                prop_assert!(
                    fits(&of, rec.effort, true),
                    "reused an incompatible connection"
                );
                self.run_turn(d);
            }
            Ok(Decision::Start { choice, ending }) => {
                let of = HarnessModel {
                    harness: choice.harness,
                    model: choice.model.clone(),
                };
                prop_assert_eq!(ending.map(|e| e.lease), warm.map(|w| w.lease));
                prop_assert!(
                    fits(&of, choice.effort, false),
                    "started an incompatible connection"
                );
                if let Some(e) = ending {
                    self.end(e.lease, e.why);
                }
                let d = self
                    .p
                    .b
                    .grant_lease(agent, of, choice.effort, LeaseStart::Wake);
                self.run_turn(d);
            }
            Err(why) => {
                let any = models().iter().any(|of| {
                    Effort::ALL
                        .iter()
                        .any(|e| offered(of, *e) && fits(of, *e, false))
                });
                let warm_fits = warm.is_some_and(|w| {
                    let rec = &self.state().lease(w.lease).unwrap().grant;
                    fits(
                        &HarnessModel {
                            harness: rec.harness,
                            model: rec.model.clone(),
                        },
                        rec.effort,
                        true,
                    )
                });
                prop_assert!(
                    !any && !warm_fits,
                    "said nothing fits ({why:?}) while something did"
                );
            }
        }
        Ok(())
    }

    fn end(&mut self, lease: x100_core::run::Lease, why: RetireReason) {
        let event = ProjectEvent::Lease {
            lease,
            event: LeaseEvent::Retired(why),
        };
        self.p.b.push(Actor::Daemon, event);
    }

    fn run_turn(&mut self, lease: x100_core::run::Lease) {
        let agent = self.state().lease(lease).unwrap().run.agent;
        let given = self.state().agent(agent).unwrap().inbox.waiting().collect();
        let ev = |event| ProjectEvent::Lease { lease, event };
        self.p
            .b
            .push(Actor::Daemon, ev(LeaseEvent::TurnStarted { given }));
        self.p.b.push(Actor::Daemon, ev(LeaseEvent::TurnEnded));
    }
}

fn offered(of: &HarnessModel, effort: Effort) -> bool {
    harnesses(true)
        .iter()
        .filter(|h| h.id == of.harness)
        .flat_map(|h| &h.models)
        .any(|m| m.model == of.model && m.levels.iter().any(|(e, _)| *e == effort))
}

fn compatible(
    daemon: &DaemonState,
    state: &ProjectState,
    agent: AgentId,
    of: &HarnessModel,
    effort: Effort,
    holds_slot: bool,
) -> bool {
    let project = state.project().unwrap();
    let range = project.settings.effort;
    let rule1 = range.admits(effort, needs(state, agent, range));
    let rule2 = project.settings.allowed.contains(&of.harness);
    let rule4 = daemon.cooling_off(of).is_none();
    let others = state.live_leases().filter(|d| d.run.agent != agent).count() as u32;
    let rule6 = holds_slot || others < CAP;
    let rule7 = x100_core::ledger::admits(project.settings.budget, state.spent()).is_ok();
    rule1 && rule2 && rule4 && rule6 && rule7
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(300))]

    #[test]
    fn no_turn_starts_past_its_budget_and_every_connection_is_compatible(ops in prop::collection::vec(op(), 1..60)) {
        let mut run = Run::new();
        for op in &ops {
            run.apply(op)?;
        }
    }
}
