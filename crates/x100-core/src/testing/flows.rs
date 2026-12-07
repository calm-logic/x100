use std::time::Duration;

use crate::action::{ActionEvent, ActionKind, ClassifiedBy, Request, Risk};
use crate::agent::{Agent, AgentEvent, Position};
use crate::comment::{PostTarget, ReplyId};
use crate::driver::DriverEvent;
use crate::effort::Effort;
use crate::event::ProjectEvent;
use crate::id::{ActionId, AgentId, DriverId, JobId, MessageId, TaskId};
use crate::inbox::InboxItem;
use crate::job::{JobEvent, ProjectJob, ProjectRoutine, Schedule};
use crate::message::{Message, Route};
use crate::money::Percent;
use crate::party::{Actor, Party};
use crate::task::{
    Assignment, Opening as TaskOpening, Outcome, Progress, Report, Task, TaskEvent, Verdict,
};
use crate::testing::{LogBuilder, commit};
use crate::tool::{Delegated, Delegatee, Recipient, ToolCall};

impl LogBuilder {
    pub fn update(&mut self, driver: DriverId, task: TaskId, note: &str, done: u8) {
        let agent = self.agent_of(driver);
        let progress = Progress {
            note: note.into(),
            done: Some(Percent::new(done).expect("a percentage")),
        };
        let call = ToolCall::UpdateTask {
            task,
            progress: Some(progress.clone()),
            effort: None,
            spec_links: None,
            spec_ids: None,
        };
        self.tool(driver, call, |b| {
            b.task_event(
                Actor::Agent(agent),
                task,
                TaskEvent::ProgressNoted(progress),
            );
        });
    }

    pub fn message(
        &mut self,
        driver: DriverId,
        to: Recipient,
        body: &str,
        in_reply_to: Option<MessageId>,
    ) -> MessageId {
        let from = self.agent_of(driver);
        let call = ToolCall::Message {
            to,
            body: body.into(),
            attachments: vec![],
            in_reply_to,
        };
        let id = self.id(MessageId::new);
        let Recipient::Agent(to) = to;
        let route = Route::Between { from, to };
        self.tool(driver, call, |b| {
            let m = Message {
                id,
                route,
                body: body.into(),
                attachments: vec![],
                in_reply_to,
                question: None,
            };
            b.push(Actor::Agent(from), ProjectEvent::MessageSent(m));
        });
        self.deliver(to, InboxItem::Message { message: id });
        id
    }

    pub fn post_lead(
        &mut self,
        driver: DriverId,
        body: &str,
        in_reply_to: Option<MessageId>,
    ) -> MessageId {
        let from = self.agent_of(driver);
        let call = ToolCall::Post {
            to: PostTarget::Lead,
            text: body.into(),
            attachments: vec![],
            in_reply_to: in_reply_to.map(ReplyId::Message),
            mentions: vec![],
            question: None,
        };
        let id = self.id(MessageId::new);
        self.tool(driver, call, |b| {
            let m = Message {
                id,
                route: Route::CeoToBuilder,
                body: body.into(),
                attachments: vec![],
                in_reply_to,
                question: None,
            };
            b.push(Actor::Agent(from), ProjectEvent::MessageSent(m));
        });
        id
    }

    pub fn builder_says(&mut self, body: &str, in_reply_to: Option<MessageId>) -> MessageId {
        let id = self.id(MessageId::new);
        let m = Message {
            id,
            route: Route::BuilderToCeo,
            body: body.into(),
            attachments: vec![],
            in_reply_to,
            question: None,
        };
        self.push(Actor::Builder, ProjectEvent::MessageSent(m));
        let ceo = self.state.project().expect("created").ceo;
        self.deliver(ceo, InboxItem::Message { message: id });
        id
    }

    pub fn delegate(
        &mut self,
        driver: DriverId,
        to: AgentId,
        title: &str,
        ask: &str,
        effort: Effort,
    ) -> TaskId {
        let from = self.agent_of(driver);
        let call = delegate_call(Delegatee::Child(to), title, ask, effort);
        let mut task = None;
        self.tool(driver, call, |b| {
            b.push(
                Actor::Daemon,
                ProjectEvent::BranchRefreshed {
                    agent: to,
                    from: Party::Agent(from),
                    commit: commit("refresh"),
                },
            );
            task = Some(b.open_delegated(Party::Agent(from), to, title, ask, effort));
        });
        task.expect("opened")
    }

    pub fn delegate_new(
        &mut self,
        driver: DriverId,
        role: &str,
        title: &str,
        ask: &str,
        effort: Effort,
    ) -> (TaskId, AgentId) {
        let from = self.agent_of(driver);
        let charter = format!("{role} for {title}.");
        let to = Delegatee::NewWorker {
            role: role.into(),
            charter: charter.clone(),
            effort: None,
            manager: false,
            max_concurrency: None,
        };
        let worker = self.id(AgentId::new);
        let mut task = None;
        self.tool(driver, delegate_call(to, title, ask, effort), |b| {
            let agent = Agent {
                id: worker,
                role: role.into(),
                charter,
                position: Position::Worker {
                    parent: from,
                    effort: None,
                    manager: false,
                    budget: None,
                },
                appearance: b.child_look(from, worker),
                max_concurrency: 1,
            };
            b.push(Actor::Agent(from), ProjectEvent::AgentAdded(agent));
            task = Some(b.open_delegated(Party::Agent(from), worker, title, ask, effort));
        });
        (task.expect("opened"), worker)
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
        self.open_under(from, to, title, ask, effort, parent, Vec::new())
    }

    pub fn open_delegated_on(
        &mut self,
        from: Party,
        to: AgentId,
        effort: Effort,
        models: Vec<crate::harness::ModelChoice>,
    ) -> TaskId {
        let parent = match from {
            Party::Agent(a) => self.state.current_task(a).map(|t| t.task.id),
            Party::Builder => None,
        };
        self.open_under(from, to, "t", "a", effort, parent, models)
    }

    #[allow(clippy::too_many_arguments)]
    fn open_under(
        &mut self,
        from: Party,
        to: AgentId,
        title: &str,
        ask: &str,
        effort: Effort,
        parent: Option<TaskId>,
        models: Vec<crate::harness::ModelChoice>,
    ) -> TaskId {
        let id = self.id(TaskId::new);
        let task = Task {
            id,
            title: title.into(),
            ask: ask.into(),
            part: Some("Website".into()),
            raised_by: from,
            attachments: vec![],
            parent,
            serves: None,
            also_serves: vec![],
            spec_ids: vec![],
            codebases: vec![],
        };
        let opening = TaskOpening::Delegated(Assignment {
            delegator: from,
            parent_run: None,
            assignee: to,
            effort,
            models,
            parent_tier: None,
            handed_from: None,
            fresh: false,
        });
        self.push(from.into(), ProjectEvent::TaskOpened { task, opening });
        let pending = from != Party::Builder;
        if pending {
            self.task_event(Actor::Daemon, id, TaskEvent::Scheduled);
        }
        self.deliver(to, InboxItem::Task { task: id });
        if pending {
            self.task_event(Actor::Agent(to), id, TaskEvent::Started);
        }
        id
    }

    pub fn report(&mut self, driver: DriverId, task: TaskId, summary: &str) {
        let agent = self.agent_of(driver);
        let call = ToolCall::Report {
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
        self.tool(driver, call, |b| {
            b.task_event(Actor::Agent(agent), task, TaskEvent::Reported(report));
        });
        let delegator = self.delegator(task);
        if let Party::Agent(d) = delegator {
            self.deliver(d, InboxItem::Report { task });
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

    pub fn accept(&mut self, driver: DriverId, task: TaskId) -> ActionId {
        let agent = self.agent_of(driver);
        let call = ToolCall::Review {
            task,
            verdict: Verdict::Accept,
        };
        self.tool(driver, call, |b| {
            b.task_event(
                Actor::Agent(agent),
                task,
                TaskEvent::Reviewed(Verdict::Accept),
            );
        });
        let merge = self.propose(agent, Request::Merge { task });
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

    pub fn send_back(
        &mut self,
        driver: DriverId,
        task: TaskId,
        note: &str,
        effort: Option<Effort>,
    ) {
        let agent = self.agent_of(driver);
        let verdict = Verdict::SendBack {
            note: note.into(),
            effort,
        };
        let call = ToolCall::Review {
            task,
            verdict: verdict.clone(),
        };
        self.tool(driver, call, |b| {
            b.task_event(Actor::Agent(agent), task, TaskEvent::Reviewed(verdict));
            if let Some(effort) = effort {
                b.task_event(Actor::Daemon, task, TaskEvent::EffortChanged(effort));
            }
        });
        let assignee = self.assignee(task);
        self.deliver(assignee, InboxItem::Task { task });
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
                scheduled_by,
                to,
                title,
                ask,
                effort,
                parent,
                ..
            } => {
                let from = Party::Agent(scheduled_by);
                Some(self.open_under(from, to, &title, &ask, effort, parent, Vec::new()))
            }
            ProjectJob::Routine(_) => None,
        }
    }

    pub(crate) fn warm_period_ends(&mut self, driver: DriverId, after: Duration) {
        let job = self.schedule_routine(
            Schedule::Once {
                at: self.now() + after,
            },
            ProjectRoutine::EndWarmPeriod { driver },
        );
        self.advance(after);
        self.fire(job);
        let retired = DriverEvent::Retired(crate::driver::RetireReason::WarmTooLong);
        self.driver_event(driver, retired);
    }

    pub(crate) fn went_idle(&mut self, agent: AgentId) {
        self.agent_event(agent, AgentEvent::WentIdle);
    }
}

fn delegate_call(to: Delegatee, title: &str, ask: &str, effort: Effort) -> ToolCall {
    ToolCall::Delegate {
        to,
        task: Delegated::New {
            title: title.into(),
            ask: ask.into(),
            attachments: vec![],
            parent: None,
            spec_links: vec![],
            spec_ids: vec![],
            codebases: vec![],
        },
        effort,
        priority: Default::default(),
        models: vec![],
        size: None,
        fresh: false,
    }
}
