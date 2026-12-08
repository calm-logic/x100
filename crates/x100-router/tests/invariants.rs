mod common;

use common::*;
use proptest::prelude::*;
use x100_core::agent::{Agent, AgentEvent, Position};
use x100_core::effort::{Effort, EffortRange};
use x100_core::event::{DaemonEvent, ProjectEvent};
use x100_core::fold::{DaemonState, ProjectState};
use x100_core::harness::{CoolOff, HarnessModel, Machine, ProviderFailure};
use x100_core::id::{AgentId, HarnessId, JobId};
use x100_core::ledger::{Budgets, Payer, Spend};
use x100_core::money::Money;
use x100_core::party::{Actor, Party};
use x100_core::project::SettingChange;
use x100_core::run::{LeaseEvent, LeaseStart, RetireReason};
use x100_core::testing::START;
use x100_router::{Decision, Need, Occupancy, Warm, choose, needs};

const CAP: u32 = 3;

#[derive(Debug, Clone)]
enum Op {
    Charge { who: usize, micros: u64 },
    SetBudget { team_lead: usize, dollars: u64 },
    SetTotal { dollars: u64 },
    SetRange { who: usize, a: Effort, b: Effort },
    Allow { which: usize, on: bool },
    CoolOff { which: usize, on: bool },
    Turn { who: usize, effort: Effort },
}

fn effort() -> impl Strategy<Value = Effort> {
    prop::sample::select(Effort::ALL.to_vec())
}

fn op() -> impl Strategy<Value = Op> {
    prop_oneof![
        (0..4usize, 0..4_000_000u64).prop_map(|(who, micros)| Op::Charge { who, micros }),
        (0..2usize, 0..25u64).prop_map(|(team_lead, dollars)| Op::SetBudget { team_lead, dollars }),
        (0..60u64).prop_map(|dollars| Op::SetTotal { dollars }),
        (0..4usize, effort(), effort()).prop_map(|(who, a, b)| Op::SetRange { who, a, b }),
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
        let mut p = Project::new(
            &HARNESSES,
            EffortRange::FULL,
            Money::from_dollars(10),
            Money::from_dollars(30),
        );
        let (lead, team_lead) = (p.lead, p.team_lead);
        let other = AgentId::from_u128(3);
        let worker = AgentId::from_u128(4);
        let add = |p: &mut Project, id, role: &str, position| {
            p.b.push(
                Actor::Agent(lead),
                ProjectEvent::AgentAdded(Agent {
                    id,
                    role: role.into(),
                    charter: "c".into(),
                    position,
                    appearance: Default::default(),
                    max_concurrency: 1,
                }),
            )
        };
        add(
            &mut p,
            other,
            "Product",
            Position::TeamLead {
                effort: EffortRange::FULL,
                budget: Money::from_dollars(10),
            },
        );
        add(
            &mut p,
            worker,
            "Backend",
            Position::Worker {
                parent: team_lead,
                effort: None,
                manager: false,
                budget: None,
            },
        );
        Run {
            p,
            agents: [lead, team_lead, other, worker],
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
        let team_leads = [self.agents[1], self.agents[2]];
        match *op {
            Op::Charge { who, micros } => {
                let payer = self.team().payer(self.agents[who]).unwrap();
                self.p.spend(payer, micros);
            }
            Op::SetBudget { team_lead, dollars } => {
                let team = self.team().clone();
                let op = x100_core::team::TeamOp::SetBudget {
                    agent: team_leads[team_lead],
                    budget: Money::from_dollars(dollars),
                };
                let settings = &self.state().project().unwrap().settings;
                if Budgets::in_force(settings, &team.apply(&op).unwrap())
                    .check_team_leads()
                    .is_ok()
                {
                    self.agent_event(
                        team_leads[team_lead],
                        AgentEvent::BudgetSet(Money::from_dollars(dollars)),
                    );
                }
            }
            Op::SetTotal { dollars } => {
                let mut settings = self.state().project().unwrap().settings.clone();
                settings.budget = Money::from_dollars(dollars);
                if Budgets::in_force(&settings, self.team())
                    .check_team_leads()
                    .is_ok()
                {
                    self.setting(SettingChange::Budget(Money::from_dollars(dollars)));
                }
            }
            Op::SetRange { who, a, b } => {
                self.agent_event(
                    self.agents[who],
                    AgentEvent::EffortSet(EffortRange::new(a.min(b), a.max(b)).unwrap()),
                );
            }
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

    fn team(&self) -> &x100_core::team::Team {
        &self.state().project().unwrap().team
    }

    fn agent_event(&mut self, agent: AgentId, event: AgentEvent) {
        self.p
            .b
            .push(Actor::Builder, ProjectEvent::Agent { agent, event });
    }

    fn setting(&mut self, change: SettingChange) {
        self.p
            .b
            .push(Actor::Builder, ProjectEvent::SettingChanged(change));
    }

    fn turn(&mut self, agent: AgentId, effort: Effort) -> Result<(), TestCaseError> {
        let from = match self.team().parent(agent) {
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
    let range = project.team.effort(agent).unwrap();
    let rule1 = range.admits(effort, needs(state, agent, range));
    let rule2 = project.settings.allowed.contains(&of.harness);
    let rule4 = daemon.cooling_off(of).is_none();
    let others = state.live_leases().filter(|d| d.run.agent != agent).count() as u32;
    let rule6 = holds_slot || others < CAP;
    let view = state.budget().unwrap();
    let spend = Spend {
        project: view.project.spent,
        team_leads: view
            .team_leads
            .iter()
            .map(|(id, l)| (*id, l.spent))
            .collect(),
    };
    let payer: Payer = project.team.payer(agent).unwrap();
    let rule7 = Budgets::in_force(&project.settings, &project.team)
        .admits(&spend, payer)
        .is_ok();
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
