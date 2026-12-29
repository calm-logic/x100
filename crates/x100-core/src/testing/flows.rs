use std::time::Duration;

use crate::action::{ActionEvent, ActionKind, ClassifiedBy, Request, Risk};
use crate::agent::{Agent, AgentEvent};
use crate::effort::Effort;
use crate::event::ProjectEvent;
use crate::harness::HarnessModel;
use crate::id::{ActionId, AgentId, JobId, MessageId, TaskId};
use crate::inbox::InboxItem;
use crate::job::{JobEvent, ProjectJob, ProjectRoutine, Schedule};
use crate::message::{Choice, Message, Question, Route, Written};
use crate::money::Percent;
use crate::party::{Actor, Party};
use crate::run::{Lease, LeaseEvent};
use crate::task::{
    Assignment, Opening as TaskOpening, Outcome, Progress, Report, Task, TaskEvent, Verdict,
};
use crate::testing::{LogBuilder, commit};
use crate::tool::{Delegated, Recipient, TaskOp, ToolCall};

impl LogBuilder {
    pub fn update(&mut self, lease: Lease, task: TaskId, note: &str, done: u8) {
        let agent = self.agent_of(lease);
        let progress = Progress {
            note: note.into(),
            done: Some(Percent::new(done).expect("a percentage")),
        };
        let call = ToolCall::Task(TaskOp::Update {
            task,
            progress: Some(progress.clone()),
            effort: None,
            specs: None,
        });
        self.tool(lease, call, |b| {
            b.task_event(
                Actor::Agent(agent),
                task,
                TaskEvent::ProgressNoted(progress),
            );
        });
    }

    pub fn message(
        &mut self,
        lease: Lease,
        to: Recipient,
        body: &str,
        in_reply_to: Option<MessageId>,
    ) -> MessageId {
        let from = self.agent_of(lease);
        let call = ToolCall::Message {
            to,
            body: body.into(),
            attachments: vec![],
            in_reply_to,
        };
        let id = self.id(MessageId::new);
        let Recipient::Agent(to) = to;
        let route = Route::Between { from, to };
        self.tool(lease, call, |b| {
            let m = Message {
                id,
                route,
                body: body.into(),
                attachments: vec![],
                in_reply_to,
                question: None,
                thread: b.state().agent_thread(from),
                written: None,
                outside: None,
            };
            b.push(Actor::Agent(from), ProjectEvent::MessageSent(m));
        });
        self.deliver(to, InboxItem::Message { message: id });
        id
    }

    pub fn lead_writes(&mut self, lease: Lease, body: &str) -> MessageId {
        let from = self.agent_of(lease);
        let id = self.id(MessageId::new);
        let m = Message {
            id,
            route: Route::LeadToBuilder,
            body: body.into(),
            attachments: vec![],
            in_reply_to: None,
            question: None,
            thread: self
                .state
                .lead_thread_at(self.state.seq().unwrap_or_default()),
            written: Some(Written {
                run: lease.run,
                items: vec![format!("x100:{lease}:{id}")],
                at: self.now,
                after: self.state.seq().unwrap_or_default(),
            }),
            outside: None,
        };
        self.push(Actor::Agent(from), ProjectEvent::MessageSent(m));
        id
    }

    pub fn lead_asks(&mut self, lease: Lease, body: &str, options: [&str; 2]) -> MessageId {
        let from = self.agent_of(lease);
        let id = self.id(MessageId::new);
        let m = Message {
            id,
            route: Route::LeadToBuilder,
            body: body.into(),
            attachments: vec![],
            in_reply_to: None,
            question: Some(a_question(options)),
            thread: self
                .state
                .lead_thread_at(self.state.seq().unwrap_or_default()),
            written: None,
            outside: None,
        };
        self.push(Actor::Agent(from), ProjectEvent::MessageSent(m));
        id
    }

    pub fn builder_says(&mut self, body: &str, in_reply_to: Option<MessageId>) -> MessageId {
        let thread = in_reply_to.and_then(|id| self.state.message(id)?.message.thread);
        let id = self.id(MessageId::new);
        self.builder_message(id, body, in_reply_to, thread);
        id
    }

    pub fn builder_starts_thread(&mut self, body: &str) -> MessageId {
        let id = self.id(MessageId::new);
        self.builder_message(id, body, None, Some(id));
        id
    }

    fn builder_message(
        &mut self,
        id: MessageId,
        body: &str,
        in_reply_to: Option<MessageId>,
        thread: Option<MessageId>,
    ) {
        let mut message = Message::new(id, Route::BuilderToLead, body);
        message.thread = thread;
        message.in_reply_to = in_reply_to;
        self.push(Actor::Builder, ProjectEvent::MessageSent(message));
        let lead = self.state.project().expect("created").lead;
        self.deliver(lead, InboxItem::Message { message: id });
    }

    pub fn delegate(
        &mut self,
        lease: Lease,
        name: &str,
        title: &str,
        ask: &str,
        effort: Effort,
    ) -> (TaskId, AgentId) {
        let from = self.agent_of(lease);
        let worker = self.id(AgentId::new);
        let mut task = None;
        self.tool(lease, delegate_call(name, title, ask, effort), |b| {
            let agent = Agent {
                id: worker,
                name: name.into(),
            };
            b.push(Actor::Agent(from), ProjectEvent::AgentAdded(agent));
            let id = b.open_delegated(Party::Agent(from), worker, title, ask, effort);
            b.open_child_run(lease, worker, id);
            task = Some(id);
        });
        (task.expect("opened"), worker)
    }

    fn open_child_run(&mut self, lease: Lease, agent: AgentId, task: TaskId) {
        let id = self.id(crate::id::RunId::new);
        let run = crate::run::Run {
            continues: None,
            id,
            agent,
            purpose: crate::run::RunPurpose::Work,
            task: Some(task),
            parent: Some(lease.run),
        };
        self.push(Actor::Daemon, ProjectEvent::RunOpened(run));
    }

    pub fn open_delegated(
        &mut self,
        from: Party,
        to: AgentId,
        title: &str,
        ask: &str,
        effort: Effort,
    ) -> TaskId {
        let parent = match from {
            Party::Agent(a) => self.state.current_task(a).map(|t| t.task.id),
            Party::Builder => None,
        };
        let opening = Delegation {
            title,
            ask,
            effort,
            parent,
            models: Vec::new(),
            parent_tier: None,
        };
        let conversation = match from {
            Party::Agent(a) => self.state().agent_thread(a),
            Party::Builder => None,
        };
        self.open_under(from, to, opening, conversation)
    }

    pub fn open_delegated_on(
        &mut self,
        from: Party,
        to: AgentId,
        effort: Effort,
        models: Vec<crate::harness::ModelChoice>,
    ) -> TaskId {
        self.open_delegated_at(from, to, effort, models, None)
    }

    pub fn open_delegated_at(
        &mut self,
        from: Party,
        to: AgentId,
        effort: Effort,
        models: Vec<crate::harness::ModelChoice>,
        parent_tier: Option<crate::harness::Tier>,
    ) -> TaskId {
        let parent = match from {
            Party::Agent(a) => self.state.current_task(a).map(|t| t.task.id),
            Party::Builder => None,
        };
        let opening = Delegation {
            title: "t",
            ask: "a",
            effort,
            parent,
            models,
            parent_tier,
        };
        let conversation = match from {
            Party::Agent(a) => self.state().agent_thread(a),
            Party::Builder => None,
        };
        self.open_under(from, to, opening, conversation)
    }

    fn open_under(
        &mut self,
        from: Party,
        to: AgentId,
        o: Delegation<'_>,
        conversation: Option<MessageId>,
    ) -> TaskId {
        let id = self.id(TaskId::new);
        let task = Task {
            id,
            title: o.title.into(),
            ask: o.ask.into(),
            part: Some("Website".into()),
            conversation,
            raised_by: from,
            attachments: vec![],
            parent: o.parent,
            specs: vec![],
            codebases: vec![],
        };
        let opening = TaskOpening::Delegated(Assignment {
            reuse: None,
            delegator: from,
            parent_run: None,
            assignee: to,
            effort: o.effort,
            image_generation: false,
            models: o.models,
            parent_tier: o.parent_tier,
            handed_from: None,
        });
        self.push(from.into(), ProjectEvent::TaskOpened { task, opening });
        self.deliver(to, InboxItem::Task { task: id });
        self.task_event(Actor::Daemon, id, TaskEvent::Started);
        id
    }

    pub fn report(&mut self, lease: Lease, task: TaskId, summary: &str) {
        let agent = self.agent_of(lease);
        let call = ToolCall::Report {
            post: None,
            task,
            outcome: crate::tool::AgentOutcome::Completed,
            summary: summary.into(),
            no_evidence: None,
            evidence: Vec::new(),
            coverage: Vec::new(),
        };
        let report = Report {
            outcome: Outcome::Completed,
            summary: summary.into(),
            shown: crate::evidence::Shown::Nothing,
            change: None,
            coverage: Vec::new(),
        };
        self.tool(lease, call, |b| {
            b.task_event(Actor::Agent(agent), task, TaskEvent::Reported(report));
        });
        if let Party::Agent(_) = self.delegator(task) {
            self.open_review(task);
        }
    }

    fn open_review(&mut self, task: TaskId) {
        let (agent, run) = (self.id(AgentId::new), self.id(crate::id::RunId::new));
        let (reviewer, run) = self
            .state
            .review_opening(task, agent, run)
            .expect("a task an agent delegated");
        self.push(Actor::Daemon, ProjectEvent::AgentAdded(reviewer));
        self.push(Actor::Daemon, ProjectEvent::RunOpened(run));
        self.deliver(agent, InboxItem::Report { task });
    }

    pub fn review_lease(&mut self, task: TaskId, on: HarnessModel, effort: Effort) -> Lease {
        let run = self
            .state
            .runs()
            .find(|r| {
                r.is_open()
                    && r.run.purpose == crate::run::RunPurpose::Review
                    && r.run.task == Some(task)
            })
            .expect("an open Review run of the task")
            .run
            .id;
        let why = crate::run::LeaseStart::NewTask { task };
        self.grant_in(run, super::grant(on, effort, why))
    }

    pub fn review_turn<R>(
        &mut self,
        task: TaskId,
        on: HarnessModel,
        effort: Effort,
        cost: u64,
        verdict: impl FnOnce(&mut Self, Lease) -> R,
    ) -> R {
        let lease = self.review_lease(task, on, effort);
        let mut out = None;
        self.turn(lease, cost, |b| out = Some(verdict(b, lease)));
        let reviewer = self.agent_of(lease);
        self.went_idle(reviewer);
        let ended = LeaseEvent::Retired(crate::run::RetireReason::AssignmentEnded);
        self.lease_event(lease, ended);
        out.expect("the verdict ran")
    }

    fn reviewed(&mut self, task: TaskId, verdict: Verdict) {
        let run = self
            .state
            .review_run_on(task)
            .map(|r| (r.run.id, Party::Agent(r.run.agent)));
        if let (Party::Agent(d), Some((run, by))) = (self.delegator(task), run) {
            self.deliver(
                d,
                InboxItem::Reviewed {
                    task,
                    run,
                    verdict,
                    by,
                },
            );
        }
    }

    fn delegator(&self, task: TaskId) -> Party {
        let t = self.state.task(task).expect("a known task");
        t.state.assignment().expect("assigned").delegator
    }

    fn assignee(&self, task: TaskId) -> AgentId {
        let t = self.state.task(task).expect("a known task");
        t.state.assignment().expect("assigned").assignee
    }

    pub fn accept(&mut self, lease: Lease, task: TaskId) -> ActionId {
        let agent = self.agent_of(lease);
        let call = ToolCall::Review {
            task,
            verdict: Verdict::Accept,
        };
        self.tool(lease, call, |b| {
            b.task_event(
                Actor::Agent(agent),
                task,
                TaskEvent::Reviewed(Verdict::Accept),
            );
        });
        let Party::Agent(delegator) = self.delegator(task) else {
            panic!("a Review run reviews a task an agent delegated");
        };
        let run = self
            .state
            .merge_key(task)
            .expect("the author has a run")
            .run;
        let merge = self.propose(
            delegator,
            Request::Merge {
                run,
                task: Some(task),
            },
        );
        self.classify(
            merge,
            ActionKind::Merge,
            Risk::Low,
            ClassifiedBy::Rules,
            "A merge.",
        );
        self.action_event(Actor::Daemon, merge, ActionEvent::Allowed);
        merge
    }

    pub fn merge(&mut self, merge: ActionId, task: TaskId, conflict: Option<&str>) {
        match conflict {
            None => {
                let commit = commit("merge");
                self.task_event(Actor::Daemon, task, TaskEvent::Merged { commit });
                self.action_event(Actor::Daemon, merge, ActionEvent::CarriedOut);
                self.reviewed(task, Verdict::Accept);
            }
            Some(conflict) => {
                let failed = TaskEvent::MergeFailed {
                    conflict: conflict.into(),
                    by: crate::task::ChangesBy::Conflict,
                };
                self.task_event(Actor::Daemon, task, failed);
                let error = ActionEvent::Failed {
                    error: conflict.into(),
                };
                self.action_event(Actor::Daemon, merge, error);
                let assignee = self.assignee(task);
                self.deliver(assignee, InboxItem::Task { task });
            }
        }
    }

    pub fn send_back(&mut self, lease: Lease, task: TaskId, note: &str, effort: Option<Effort>) {
        let agent = self.agent_of(lease);
        let verdict = Verdict::SendBack {
            note: note.into(),
            effort,
        };
        let call = ToolCall::Review {
            task,
            verdict: verdict.clone(),
        };
        let verdict_given = verdict.clone();
        self.tool(lease, call, |b| {
            b.task_event(Actor::Agent(agent), task, TaskEvent::Reviewed(verdict));
            if let Some(effort) = effort {
                b.task_event(Actor::Daemon, task, TaskEvent::EffortChanged(effort));
            }
        });
        let assignee = self.assignee(task);
        self.deliver(assignee, InboxItem::Task { task });
        self.reviewed(task, verdict_given);
    }

    pub fn fire(&mut self, job: JobId) -> Option<TaskId> {
        let at = self.now() + Duration::from_secs(1);
        self.push(
            Actor::Daemon,
            ProjectEvent::Job {
                job,
                event: JobEvent::Fired { at },
            },
        );
        let does = self.state.job(job).expect("a known job").job.does.clone();
        match does {
            ProjectJob::Wake { agent, note, .. } => {
                self.deliver(agent, InboxItem::Job { job, note });
                None
            }
            ProjectJob::Delegate {
                conversation,
                scheduled_by,
                name,
                title,
                ask,
                effort,
                parent,
                ..
            } => {
                let from = Party::Agent(scheduled_by);
                let agent = self.id(AgentId::new);
                self.push(
                    Actor::Daemon,
                    ProjectEvent::AgentAdded(Agent { id: agent, name }),
                );
                let opening = Delegation {
                    title: &title,
                    ask: &ask,
                    effort,
                    parent,
                    models: Vec::new(),
                    parent_tier: None,
                };
                let task = self.open_under(from, agent, opening, conversation);
                let parent_run = self.state.latest_run(scheduled_by).map(|r| r.run.id);
                let run = self.id(crate::id::RunId::new);
                self.push(
                    Actor::Daemon,
                    ProjectEvent::RunOpened(crate::run::Run {
                        continues: None,
                        id: run,
                        agent,
                        purpose: crate::run::RunPurpose::Work,
                        task: Some(task),
                        parent: parent_run,
                    }),
                );
                Some(task)
            }
            ProjectJob::Routine(_) => None,
        }
    }

    pub(crate) fn warm_period_ends(&mut self, lease: Lease, after: Duration) {
        let job = self.schedule_routine(
            Schedule::Once {
                at: self.now() + after,
            },
            ProjectRoutine::EndWarmPeriod { lease },
        );
        self.advance(after);
        self.fire(job);
        let retired = LeaseEvent::Retired(crate::run::RetireReason::WarmTooLong);
        self.lease_event(lease, retired);
    }

    pub(crate) fn went_idle(&mut self, agent: AgentId) {
        self.agent_event(agent, AgentEvent::WentIdle);
    }
}

fn delegate_call(name: &str, title: &str, ask: &str, effort: Effort) -> ToolCall {
    ToolCall::Delegate {
        reuse: None,
        name: Some(name.into()),
        task: Delegated::New {
            title: title.into(),
            ask: ask.into(),
            attachments: vec![],
            parent: None,
            specs: vec![],
            codebases: vec![],
        },
        effort,
        priority: Default::default(),
        image_generation: false,
        models: vec![],
        size: None,
    }
}

struct Delegation<'a> {
    title: &'a str,
    ask: &'a str,
    effort: Effort,
    parent: Option<TaskId>,
    models: Vec<crate::harness::ModelChoice>,
    parent_tier: Option<crate::harness::Tier>,
}

pub fn a_question(options: [&str; 2]) -> Question {
    Question {
        header: "Your choice".into(),
        options: options
            .iter()
            .map(|label| Choice {
                label: (*label).into(),
                description: format!("Go with {label}."),
                recommended: false,
            })
            .collect(),
    }
}
