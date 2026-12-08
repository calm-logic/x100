mod daemon;
mod fernleaf;
mod flows;
mod tools;

use std::time::Duration;

pub const RETIRED_TITLE: &str = concat!("ch", "ief");

pub use daemon::{CLAUDE, CODEX, FERNLEAF, MACHINE, daemon_log, gpt, opus, sonnet};
pub use fernleaf::{Fernleaf, START, deploy_skill, fernleaf};

use crate::action::{
    Action, ActionEvent, ActionKind, Classification, ClassifiedBy, Decision, Request, Risk,
};
use crate::agent::AgentEvent;
use crate::appearance::Appearance;
use crate::effort::Effort;
use crate::event::{Envelope, ProjectEvent, Seq};
use crate::fold::ProjectState;
use crate::git::CommitId;
use crate::harness::HarnessModel;
use crate::id::{ActionId, AgentId, InboxItemId, JobId, RunId, TaskId, Ulid, WaitId};
use crate::inbox::InboxItem;
use crate::job::{Job, JobEvent, ProjectJob, ProjectRoutine, Schedule};
use crate::ledger::{Charge, ChargeSource, CostBasis};
use crate::money::{Money, Percent, Usage};
use crate::party::Actor;
use crate::run::{
    ContextFill, Lease, LeaseEvent, LeaseGrant, LeaseStart, Run, RunEvent, RunPurpose, View,
};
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

    fn lease_event(&mut self, lease: Lease, event: LeaseEvent) {
        self.push(Actor::Daemon, ProjectEvent::Lease { lease, event });
    }

    fn task_event(&mut self, by: Actor, task: TaskId, event: TaskEvent) {
        self.push(by, ProjectEvent::Task { task, event });
    }

    fn action_event(&mut self, by: Actor, action: ActionId, event: ActionEvent) {
        self.push(by, ProjectEvent::Action { action, event });
    }

    fn agent_of(&self, lease: Lease) -> AgentId {
        self.state
            .lease(lease)
            .expect("a known connection")
            .run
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

    pub fn rename(&mut self, lead: AgentId, name: &str, intent: &str) {
        let by = Actor::Agent(lead);
        self.push(
            by,
            ProjectEvent::Renamed(crate::project::Identity {
                name: name.into(),
                intent: intent.into(),
            }),
        );
    }

    pub fn grant_lease(
        &mut self,
        agent: AgentId,
        on: HarnessModel,
        effort: Effort,
        why: LeaseStart,
    ) -> Lease {
        self.start(agent, on, effort, RunPurpose::Work, why)
    }

    fn start(
        &mut self,
        agent: AgentId,
        on: HarnessModel,
        effort: Effort,
        purpose: RunPurpose,
        why: LeaseStart,
    ) -> Lease {
        let existing = match &why {
            LeaseStart::Handoff(h) => Some(h.replaces.run),
            LeaseStart::Resumed { from } => Some(from.run),
            _ => None,
        };
        let grant = grant(on, effort, why);
        match existing {
            Some(run) => self.grant_in(run, grant),
            None => self.grant_on(agent, None, purpose, grant),
        }
    }

    pub fn grant_on(
        &mut self,
        agent: AgentId,
        task: Option<TaskId>,
        purpose: RunPurpose,
        grant: LeaseGrant,
    ) -> Lease {
        let run = match self.state.open_run(agent, task) {
            Some(r) => r.run.id,
            None => {
                let id = self.id(RunId::new);
                let run = Run {
                    id,
                    agent,
                    purpose,
                    task,
                    parent: None,
                };
                self.push(Actor::Daemon, ProjectEvent::RunOpened(run));
                id
            }
        };
        self.grant_in(run, grant)
    }

    pub fn grant_in(&mut self, run: RunId, grant: LeaseGrant) -> Lease {
        let generation = self.state.run(run).map_or(1, |r| r.generations + 1);
        self.push(
            Actor::Daemon,
            ProjectEvent::Run {
                run,
                event: RunEvent::LeaseGranted { generation, grant },
            },
        );
        Lease { run, generation }
    }

    pub fn turn(&mut self, lease: Lease, cost: u64, work: impl FnOnce(&mut Self)) {
        let record = self.state.lease(lease).expect("a known connection");
        let agent = record.run.agent;
        let turns = u64::from(record.turns) + 1;
        let given = {
            let a = self.state.agent(agent).expect("a known agent");
            a.inbox.waiting().collect()
        };
        self.lease_event(lease, LeaseEvent::TurnStarted { given });
        work(self);
        let payer = {
            let team = &self.state.project().expect("created").team;
            team.payer(agent).expect("on the team")
        };
        let basis = if record_harness(self, lease) == CODEX {
            CostBasis::Listed
        } else {
            CostBasis::Reported
        };
        self.push(
            Actor::Daemon,
            ProjectEvent::Charged(Charge {
                payer,
                source: ChargeSource::Turn { lease, agent },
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
        self.lease_event(
            lease,
            LeaseEvent::ContextReported(ContextFill {
                used: (turns * 18_000).min(200_000),
                window: 200_000,
            }),
        );
        self.lease_event(lease, LeaseEvent::TurnEnded);
    }

    pub fn tool(
        &mut self,
        lease: Lease,
        call: ToolCall,
        effects: impl FnOnce(&mut Self),
    ) -> ActionId {
        let agent = self.agent_of(lease);
        let id = self.propose(agent, Request::Tool { lease, call });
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

    pub fn wait(&mut self, lease: Lease, task: TaskId, note: &str, done: u8) {
        let agent = self.agent_of(lease);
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
        self.tool(lease, call, |b| {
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

pub fn grant(on: HarnessModel, effort: Effort, why: LeaseStart) -> LeaseGrant {
    LeaseGrant {
        harness: on.harness,
        model: on.model,
        effort,
        machine: MACHINE,
        view: View::Headless,
        why,
        chosen: Default::default(),
    }
}

pub fn grants_mut(
    log: &mut [Envelope<ProjectEvent>],
) -> impl Iterator<Item = (Lease, &mut LeaseGrant)> {
    log.iter_mut().filter_map(|e| match &mut e.event {
        ProjectEvent::Run {
            run,
            event: RunEvent::LeaseGranted { generation, grant },
        } => Some((
            Lease {
                run: *run,
                generation: *generation,
            },
            grant,
        )),
        _ => None,
    })
}

pub fn runs_of(log: &[Envelope<ProjectEvent>], agent: AgentId) -> Vec<RunId> {
    log.iter()
        .filter_map(|e| match &e.event {
            ProjectEvent::RunOpened(r) if r.agent == agent => Some(r.id),
            _ => None,
        })
        .collect()
}

fn record_harness(b: &LogBuilder, lease: Lease) -> crate::id::HarnessId {
    b.state
        .lease(lease)
        .expect("a known connection")
        .grant
        .harness
}

pub fn commit(what: &str) -> CommitId {
    CommitId(format!("{what:0>40}"))
}
