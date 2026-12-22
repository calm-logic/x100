#![allow(dead_code)]

use std::collections::BTreeSet;
use std::time::Duration;

use x100_core::agent::Agent;
use x100_core::effort::{Effort, EffortRange};
use x100_core::event::{DaemonEvent, Envelope, ProjectEvent, Seq};
use x100_core::fold::{DaemonState, ProjectState};
use x100_core::harness::Login;
use x100_core::harness::{
    CoolOff, Harness, HarnessKind, HarnessModel, Machine, ModelName, ModelOffer, ProviderFailure,
    Support, Tier,
};
use x100_core::id::{AgentId, HarnessId, JobId, MachineId, OneOffCallId, RunId, TaskId};
use x100_core::inbox::InboxItem;
use x100_core::ledger::{Charge, ChargeSource, CostBasis};
use x100_core::money::{Money, Price, Rates};
use x100_core::party::{Actor, Party};
use x100_core::project::Settings;
use x100_core::run::{ContextFill, Lease, LeaseEvent, LeaseStart};
use x100_core::settings::DaemonSetting;
use x100_core::settings::DaemonSettings;
use x100_core::testing::{LogBuilder, START};
use x100_core::time::Timestamp;
use x100_router::{Installed, Occupancy, Slot, Warm, World};

pub const MACHINE: MachineId = MachineId::from_u128(1);
pub const CHEAP: HarnessId = HarnessId::from_u128(2);
pub const DEAR: HarnessId = HarnessId::from_u128(3);

pub fn small() -> HarnessModel {
    on(CHEAP, "small")
}
pub fn mid() -> HarnessModel {
    on(CHEAP, "mid")
}
pub fn large() -> HarnessModel {
    on(DEAR, "large")
}

pub fn on(harness: HarnessId, model: &str) -> HarnessModel {
    HarnessModel {
        harness,
        model: ModelName(model.into()),
    }
}

fn price(input: u64, output: u64) -> Price {
    Price {
        rates: Rates {
            input: Money::from_dollars(input),
            output: Money::from_dollars(output),
            cache_read: Money::ZERO,
            cache_write_short: Money::ZERO,
            cache_write_long: Money::ZERO,
        },
        long_context: None,
    }
}

fn offer(model: &str, tier: Tier, levels: &[Effort], input: u64, output: u64) -> ModelOffer {
    ModelOffer {
        model: ModelName(model.into()),
        tier,
        context_window: 200_000,
        cache_lifetime: Duration::from_secs(300),
        levels: levels.iter().map(|e| (*e, price(input, output))).collect(),
    }
}

pub fn harnesses(compaction: bool) -> Vec<Harness> {
    use Effort::*;
    let support = Support {
        further_turns: true,
        compaction,
        context_fill: true,
        permission_hook: false,
        session_resume: true,
        holds_calls: false,
    };
    vec![
        Harness {
            id: CHEAP,
            kind: HarnessKind::Custom {
                name: "cheap".into(),
            },
            support,
            models: vec![
                offer("small", Tier::Small, &[Low, Medium], 1, 5),
                offer("mid", Tier::Mid, &[Medium, High], 2, 10),
            ],
            login: None,
            label: None,
            credential: None,
        },
        Harness {
            id: DEAR,
            kind: HarnessKind::Custom {
                name: "dear".into(),
            },
            support,
            models: vec![offer("large", Tier::Top, &Effort::ALL, 5, 25)],
            login: None,
            label: None,
            credential: None,
        },
    ]
}

pub fn daemon(cap: u32, cooling: &[HarnessModel]) -> DaemonState {
    daemon_with(cap, cooling, true)
}

pub fn daemon_with(cap: u32, cooling: &[HarnessModel], compaction: bool) -> DaemonState {
    daemon_on_login(cap, cooling, compaction, None)
}

pub fn daemon_on_login(
    cap: u32,
    cooling: &[HarnessModel],
    compaction: bool,
    login: Option<(&str, u32)>,
) -> DaemonState {
    let mut events = vec![DaemonEvent::MachineAdded(Machine {
        id: MACHINE,
        name: "local".into(),
        harnesses: vec![CHEAP, DEAR],
        cap,
        passed_over: Vec::new(),
        reach: x100_core::machine::Reach::Here,
        risk_floor: x100_core::action::Risk::Low,
        health: None,
    })];
    events.extend(harnesses(compaction).into_iter().map(|mut h| {
        if h.id == CHEAP {
            h.login = login.map(|(l, _)| Login(l.into()));
        }
        DaemonEvent::HarnessAdded(h)
    }));
    if let Some((_, per_login)) = login {
        events.push(DaemonEvent::SettingChanged(
            DaemonSetting::TerminalConnectionsPerLogin(per_login),
        ));
    }
    for (i, of) in cooling.iter().enumerate() {
        events.push(DaemonEvent::CoolOffStarted {
            cool_off: CoolOff {
                of: of.clone(),
                why: ProviderFailure::RateLimited { retry_after: None },
                until: START + Duration::from_secs(600),
            },
            ends: JobId::from_u128(100 + i as u128),
        });
    }
    fold_daemon(events)
}

pub fn fold_daemon(events: Vec<DaemonEvent>) -> DaemonState {
    let log: Vec<_> = events
        .into_iter()
        .enumerate()
        .map(|(i, event)| Envelope {
            seq: Seq(i as u64 + 1),
            at: START,
            by: Actor::Daemon,
            event,
        })
        .collect();
    DaemonState::fold(&log).expect("the daemon's log folds")
}

pub fn installed() -> Installed {
    Installed {
        machine: MACHINE,
        harnesses: BTreeSet::from([CHEAP, DEAR]),
    }
}

pub fn occupied(n: u32, login: Option<&str>) -> Occupancy {
    let mut o = Occupancy::default();
    for _ in 0..n {
        o.take(&Slot {
            machine: MACHINE,
            login: login.map(|l| Login(l.into())),
        });
    }
    o
}

pub struct Project {
    pub b: LogBuilder,
    pub lead: AgentId,
    pub tech: AgentId,
}

impl Project {
    pub fn new(allowed: &[HarnessId], range: EffortRange, total: Money) -> Self {
        let mut b = LogBuilder::new(START);
        let lead = AgentId::from_u128(1);
        let tech = AgentId::from_u128(2);
        b.push(
            Actor::Builder,
            ProjectEvent::Created {
                name: "Fernleaf".into(),
                lead,
                settings: Settings {
                    ask_me_about: x100_core::action::AskMeAbout::HighRiskOnly,
                    budget: total,

                    review: Default::default(),
                    sandbox: Default::default(),

                    remote_repo: false,
                    specs: true,
                    spec_dir: "specs".into(),
                    max_delegation_depth: x100_core::project::MAX_DELEGATION_DEPTH,
                    max_open_children: x100_core::project::MAX_OPEN_CHILDREN,
                    code_mode: false,
                    after_merge: None,
                    pipeline: Vec::new(),
                    reflection: Default::default(),
                    allowed: allowed.iter().copied().collect(),
                    effort: range,
                },
            },
        );
        b.rename(lead, "Shop", "A shop.");
        b.push(
            Actor::Agent(lead),
            ProjectEvent::AgentAdded(Agent {
                id: tech,
                name: "Tech".into(),
            }),
        );
        Project { b, lead, tech }
    }

    pub fn task(&mut self, effort: Effort) -> TaskId {
        self.task_on(effort, Vec::new())
    }

    pub fn task_on(
        &mut self,
        effort: Effort,
        models: Vec<x100_core::harness::ModelChoice>,
    ) -> TaskId {
        self.b.open_delegated_at(
            Party::Agent(self.lead),
            self.tech,
            effort,
            models,
            Some(Tier::Top),
        )
    }

    pub fn open_run(&mut self, agent: AgentId, task: TaskId, parent: Option<RunId>) -> RunId {
        let id = self.b.id(RunId::new);
        self.b.push(
            Actor::Daemon,
            ProjectEvent::RunOpened(x100_core::run::Run {
                continues: None,
                id,
                agent,
                purpose: x100_core::run::RunPurpose::Work,
                task: Some(task),
                parent,
            }),
        );
        id
    }

    pub fn spend(&mut self, micros: u64) {
        let call = self.b.id(OneOffCallId::new);
        self.b.push(
            Actor::Daemon,
            ProjectEvent::Charged(Charge {
                source: ChargeSource::OneOff { call },
                usage: Default::default(),
                cost: Money::from_micros(micros),
                basis: CostBasis::Reported,
            }),
        );
    }

    pub fn warm(&mut self, of: HarnessModel, effort: Effort, context_used: u64) -> Warm {
        let task = self.b.state().current_task(self.tech).map(|t| t.task.id);
        let lease = self.b.grant_lease(self.tech, of, effort, LeaseStart::Wake);
        let given = self
            .b
            .state()
            .agent(self.tech)
            .unwrap()
            .inbox
            .waiting()
            .collect();
        let ev = |event| ProjectEvent::Lease { lease, event };
        self.b
            .push(Actor::Daemon, ev(LeaseEvent::TurnStarted { given }));
        self.b.push(
            Actor::Daemon,
            ev(LeaseEvent::ContextReported(ContextFill {
                used: context_used,
                window: 200_000,
            })),
        );
        self.b.push(Actor::Daemon, ev(LeaseEvent::TurnEnded));
        Warm {
            lease,
            carried: task.into_iter().collect(),
            accepted: false,
            compacted: false,
        }
    }

    pub fn set_range(&mut self, range: EffortRange) {
        self.b.push(
            Actor::Builder,
            ProjectEvent::SettingChanged(x100_core::project::SettingChange::Effort(range)),
        );
    }

    pub fn deliver(&mut self, agent: AgentId, what: InboxItem) {
        self.b.deliver(agent, what);
    }

    pub fn state(&self) -> &ProjectState {
        self.b.state()
    }
}

pub fn world<'a>(
    daemon: &'a DaemonState,
    project: &'a ProjectState,
    installed: &'a Installed,
    occupancy: &'a Occupancy,
    now: Timestamp,
) -> World<'a> {
    World {
        daemon,
        project,
        installed,
        occupancy,
        now,
        room: None,
    }
}

pub fn defaults() -> DaemonSettings {
    DaemonSettings::default()
}

pub fn lease(n: u128) -> Lease {
    Lease::first(RunId::from_u128(n))
}
