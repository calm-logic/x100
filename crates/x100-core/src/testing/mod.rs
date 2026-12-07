mod daemon;
mod fernleaf;
mod flows;
mod tools;

use std::time::Duration;

pub use daemon::{CLAUDE, CODEX, FERNLEAF, MACHINE, daemon_log, gpt, opus, sonnet};
pub use fernleaf::{Fernleaf, START, deploy_skill, fernleaf};

use crate::action::{
    Action, ActionEvent, ActionKind, Classification, ClassifiedBy, Decision, Request, Risk,
};
use crate::agent::AgentEvent;
use crate::appearance::Appearance;
use crate::driver::{ContextFill, Driver, DriverEvent, RunPurpose, StartReason, View};
use crate::effort::Effort;
use crate::event::{Envelope, ProjectEvent, Seq};
use crate::fold::ProjectState;
use crate::git::CommitId;
use crate::harness::HarnessModel;
use crate::id::{ActionId, AgentId, DriverId, InboxItemId, JobId, TaskId, Ulid, WaitId};
use crate::inbox::InboxItem;
use crate::job::{Job, JobEvent, ProjectJob, ProjectRoutine, Schedule};
use crate::ledger::{Charge, ChargeSource, CostBasis};
use crate::money::{Money, Percent, Usage};
use crate::party::Actor;
use crate::task::{Progress, TaskEvent};
use crate::time::Timestamp;
use crate::tool::ToolCall;
use crate::wait::{Wait, WaitEnd};

const WAIT_DEADLINE: Duration = Duration::from_secs(24 * 60 * 60);

pub struct LogBuilder {
    state: ProjectState,
    log: Vec<Envelope<ProjectEvent>>,
    now: Timestamp,
    serial: u128,
}

impl LogBuilder {
    pub fn new(start: Timestamp) -> Self {
        Self {
            state: ProjectState::default(),
            log: Vec::new(),
            now: start,
            serial: 0,
        }
    }

    pub fn after(log: Vec<Envelope<ProjectEvent>>) -> Self {
        let state = ProjectState::fold(&log).expect("a valid log");
        let now = log.last().map_or(Timestamp::from_millis(0), |e| e.at);
        Self {
            state,
            serial: log.len() as u128 + 1_000_000,
            log,
            now,
        }
    }

    pub fn state(&self) -> &ProjectState {
        &self.state
    }

    pub fn finish(self) -> Vec<Envelope<ProjectEvent>> {
        self.log
    }

    pub fn now(&self) -> Timestamp {
        self.now
    }

    pub fn advance(&mut self, by: Duration) {
        self.now = self.now + by;
    }

    pub fn child_look(&self, creator: AgentId, agent: AgentId) -> Appearance {
        let s = &self.state;
        let siblings: Vec<_> = s
            .children(creator)
            .into_iter()
            .filter_map(|c| Some(s.agent(c)?.appearance.outline))
            .collect();
        let look = s.agent(creator).map(|a| a.appearance).unwrap_or_default();
        Appearance::child(look, &siblings, agent.ulid().0 as u64)
    }

    pub fn id<T>(&mut self, make: fn(Ulid) -> T) -> T {
        self.serial += 1;
        make(Ulid::from_parts(self.now.as_millis(), self.serial))
    }

    pub fn push(&mut self, by: Actor, event: ProjectEvent) {
        self.advance(Duration::from_secs(1));
        let envelope = Envelope {
            seq: Seq(self.log.len() as u64 + 1),
            at: self.now,
            by,
            event,
        };
        if let Err(e) = self.state.apply(&envelope) {
            panic!("{e}\n{envelope:#?}");
        }
        self.log.push(envelope);
    }

    fn agent_event(&mut self, agent: AgentId, event: AgentEvent) {
        self.push(Actor::Daemon, ProjectEvent::Agent { agent, event });
    }

    fn driver_event(&mut self, driver: DriverId, event: DriverEvent) {
        self.push(Actor::Daemon, ProjectEvent::Driver { driver, event });
    }

    fn task_event(&mut self, by: Actor, task: TaskId, event: TaskEvent) {
        self.push(by, ProjectEvent::Task { task, event });
    }

    fn action_event(&mut self, by: Actor, action: ActionId, event: ActionEvent) {
        self.push(by, ProjectEvent::Action { action, event });
    }

    fn agent_of(&self, driver: DriverId) -> AgentId {
        self.state
            .driver(driver)
            .expect("a known driver")
            .driver
            .agent
    }

    pub fn deliver(&mut self, agent: AgentId, what: InboxItem) -> InboxItemId {
        let item = self.id(InboxItemId::new);
        self.agent_event(agent, AgentEvent::Delivered { item, what });
        let waits: Vec<Wait> = self
            .state
            .agent(agent)
            .map(|a| a.waits.values().cloned().collect())
            .unwrap_or_default();
        for w in waits {
            self.agent_event(
                agent,
                AgentEvent::WaitEnded {
                    wait: w.id,
                    end: WaitEnd::Arrived,
                },
            );
            self.push(
                Actor::Daemon,
                ProjectEvent::Job {
                    job: w.deadline_job,
                    event: JobEvent::Cancelled { by: Actor::Daemon },
                },
            );
        }
        item
    }

    pub fn rename(&mut self, ceo: AgentId, name: &str, intent: &str) {
        let by = Actor::Agent(ceo);
        self.push(
            by,
            ProjectEvent::Renamed(crate::project::Identity {
                name: name.into(),
                intent: intent.into(),
            }),
        );
    }

    pub fn start_driver(
        &mut self,
        agent: AgentId,
        on: HarnessModel,
        effort: Effort,
        why: StartReason,
    ) -> DriverId {
        self.start(agent, on, effort, RunPurpose::Work, why)
    }

    fn start(
        &mut self,
        agent: AgentId,
        on: HarnessModel,
        effort: Effort,
        purpose: RunPurpose,
        why: StartReason,
    ) -> DriverId {
        let id = self.id(DriverId::new);
        let run = match &why {
            StartReason::Handoff(h) => self
                .state
                .driver(h.replaces)
                .map_or_else(|| crate::id::RunId::from_driver(id), |d| d.driver.run),
            StartReason::Resumed { from } => self
                .state
                .driver(*from)
                .map_or_else(|| crate::id::RunId::from_driver(id), |d| d.driver.run),
            _ => crate::id::RunId::from_driver(id),
        };
        let driver = Driver {
            id,
            run,
            parent_run: None,
            agent,
            harness: on.harness,
            model: on.model,
            effort,
            machine: MACHINE,
            purpose,
            view: View::Headless,
            why,
            chosen: Default::default(),
            task: None,
        };
        self.push(Actor::Daemon, ProjectEvent::DriverStarted(driver));
        id
    }

    pub fn turn(&mut self, driver: DriverId, cost: u64, work: impl FnOnce(&mut Self)) {
        let record = self.state.driver(driver).expect("a known driver");
        let agent = record.driver.agent;
        let turns = u64::from(record.turns) + 1;
        let given = {
            let a = self.state.agent(agent).expect("a known agent");
            a.inbox.waiting().collect()
        };
        self.driver_event(driver, DriverEvent::TurnStarted { given });
        work(self);
        let payer = {
            let team = &self.state.project().expect("created").team;
            team.payer(agent).expect("on the team")
        };
        let basis = if record_harness(self, driver) == CODEX {
            CostBasis::Listed
        } else {
            CostBasis::Reported
        };
        self.push(
            Actor::Daemon,
            ProjectEvent::Charged(Charge {
                payer,
                source: ChargeSource::Turn { driver, agent },
                usage: Usage {
                    input: cost / 4,
                    output: cost / 20,
                    cache_read: cost,
                    cache_write_short: cost / 10,
                    cache_write_long: 0,
                },
                cost: Money::from_micros(cost),
                basis,
            }),
        );
        self.driver_event(
            driver,
            DriverEvent::ContextReported(ContextFill {
                used: (turns * 18_000).min(200_000),
                window: 200_000,
            }),
        );
        self.driver_event(driver, DriverEvent::TurnEnded);
    }

    pub fn tool(
        &mut self,
        driver: DriverId,
        call: ToolCall,
        effects: impl FnOnce(&mut Self),
    ) -> ActionId {
        let agent = self.agent_of(driver);
        let id = self.propose(agent, Request::Tool { driver, call });
        self.classify(
            id,
            ActionKind::Other,
            Risk::Low,
            ClassifiedBy::Rules,
            "Routine.",
        );
        self.action_event(Actor::Daemon, id, ActionEvent::Allowed);
        effects(self);
        self.action_event(Actor::Daemon, id, ActionEvent::CarriedOut);
        id
    }

    fn propose(&mut self, agent: AgentId, request: Request) -> ActionId {
        let id = self.id(ActionId::new);
        let by = match request {
            Request::Merge { .. } => Actor::Daemon,
            _ => Actor::Agent(agent),
        };
        self.push(
            by,
            ProjectEvent::ActionProposed(Action { id, agent, request }),
        );
        id
    }

    fn classify(
        &mut self,
        id: ActionId,
        kind: ActionKind,
        risk: Risk,
        by: ClassifiedBy,
        why: &str,
    ) {
        let c = Classification {
            kind,
            risk,
            by,
            why: why.into(),
        };
        self.action_event(Actor::Daemon, id, ActionEvent::Classified(c));
    }

    pub fn held(
        &mut self,
        agent: AgentId,
        request: Request,
        kind: ActionKind,
        by: ClassifiedBy,
        why: &str,
    ) -> ActionId {
        let id = self.propose(agent, request);
        self.classify(id, kind, Risk::High, by, why);
        self.action_event(Actor::Daemon, id, ActionEvent::Held);
        id
    }

    pub fn decide(&mut self, action: ActionId, decision: Decision) {
        let event = match decision {
            Decision::Approved => ActionEvent::Approved,
            Decision::Denied => ActionEvent::Denied,
        };
        self.action_event(Actor::Builder, action, event);
        let agent = self
            .state
            .action(action)
            .expect("a known action")
            .action
            .agent;
        self.deliver(
            agent,
            InboxItem::Decision {
                action,
                decision,
                result: None,
            },
        );
    }

    pub fn wait(&mut self, driver: DriverId, task: TaskId, note: &str, done: u8) {
        let agent = self.agent_of(driver);
        let progress = Progress {
            note: note.into(),
            done: Some(Percent::new(done).expect("a percentage")),
        };
        let call = ToolCall::Wait {
            deadline: None,
            task,
            progress: progress.clone(),
            observe: None,
        };
        self.tool(driver, call, |b| {
            b.task_event(
                Actor::Agent(agent),
                task,
                TaskEvent::ProgressNoted(progress),
            );
            let id = b.id(WaitId::new);
            let deadline = b.now() + WAIT_DEADLINE;
            let deadline_job = b.schedule_routine(
                Schedule::Once { at: deadline },
                ProjectRoutine::WaitDeadline { agent, wait: id },
            );
            let wait = Wait {
                id,
                deadline,
                deadline_job,
            };
            b.agent_event(agent, AgentEvent::WaitOpened(wait));
        });
    }

    pub fn schedule_routine(&mut self, when: Schedule, routine: ProjectRoutine) -> JobId {
        let id = self.id(JobId::new);
        let job = Job {
            id,
            when,
            does: ProjectJob::Routine(routine),
        };
        self.push(Actor::Daemon, ProjectEvent::JobScheduled(job));
        id
    }
}

fn record_harness(b: &LogBuilder, driver: DriverId) -> crate::id::HarnessId {
    b.state
        .driver(driver)
        .expect("a known driver")
        .driver
        .harness
}

pub fn commit(what: &str) -> CommitId {
    CommitId(format!("{what:0>40}"))
}
