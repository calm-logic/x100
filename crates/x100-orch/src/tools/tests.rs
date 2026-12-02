//! Who may call what, decided from the folded state alone. The state is core's Fernleaf scenario:
//! a CEO, three leads, workers under two of them and a worker under a worker.

use std::time::Duration;

use x100_core::appearance::Appearance;
use x100_core::dice::SeededDice;
use x100_core::effort::{Effort, EffortRange};
use x100_core::event::{Envelope, Seq};
use x100_core::file::ContentHash;
use x100_core::fold::ProjectState;
use x100_core::id::{AgentId, JobId, TaskId};
use x100_core::job::{Interval, Schedule};
use x100_core::money::{Money, Percent};
use x100_core::process::ProcessName;
use x100_core::settings::DaemonSettings;
use x100_core::spec::{SpecKind, SpecStatus};
use x100_core::task::{Progress, TaskState, Verdict};
use x100_core::team::LeadSpec;
use x100_core::testing::{Fernleaf, fernleaf};
use x100_core::time::{Clock, FakeClock};
use x100_core::tool::{AgentOutcome, Delegated, Delegatee, JobRequest, Recipient, ToolCall};
use x100_core::wait::WaitOn;

use super::{Ctx, Plan, plan};

struct Scene {
    f: Fernleaf,
    state: ProjectState,
    clock: FakeClock,
    dice: SeededDice,
    settings: DaemonSettings,
    /// What the desk found the caller changed itself.
    own_changes: Vec<String>,
    /// The page files a report's work changed, as the desk would have read them.
    pages: Vec<String>,
}

/// A signal of the scene's log, for a chief's team change to cite: the fold takes the chief's own
/// change only with one.
fn signal() -> Seq {
    scene().state.signals()[0].seq
}

fn scene() -> Scene {
    let f = fernleaf();
    let state = ProjectState::fold(&f.log).expect("the scenario folds");
    let at = f.log.last().unwrap().at;
    Scene {
        f,
        state,
        clock: FakeClock::new(at),
        dice: SeededDice::new(7),
        settings: DaemonSettings::default(),
        own_changes: Vec::new(),
        pages: Vec::new(),
    }
}

impl Scene {
    fn call(&self, agent: AgentId, call: &ToolCall) -> Result<Plan, String> {
        let ctx = Ctx {
            project_id: None,
            agent,
            driver: None,
            action: self.action(),
            now: self.clock.now(),
            settings: &self.settings,
            clock: &self.clock,
            dice: &self.dice,
            file_stored: false,
            homebox: None,
            unmerged: false,
            own_changes: &self.own_changes,
            pages: &self.pages,
            found: None,
            file_read: None,
            daemon: None,
            suppress_comment_wake: false,
        };
        plan(&self.state, &ctx, call)
    }

    fn refused(&self, agent: AgentId, call: &ToolCall) -> String {
        match self.call(agent, call) {
            Err(e) => e,
            Ok(p) => panic!("{call:?} was allowed: {:?}", p.events),
        }
    }

    /// The action a call is carried out as: a new one for each state the scene reaches.
    fn action(&self) -> x100_core::id::ActionId {
        let at = self.state.seq().map_or(0, |s| s.0);
        x100_core::id::ActionId::from_u128(0xac00_0000 + u128::from(at))
    }

    /// Applies an allowed call's events to the state, as the store would, after the action that
    /// carries them, as the desk records it.
    fn folds(&self, agent: AgentId, call: &ToolCall) -> ProjectState {
        self.folds_as(agent, call, false)
    }

    /// As [`Scene::folds`], with the waits the events end closed in the same append, as the desk's
    /// writer closes them.
    fn settles(&self, agent: AgentId, call: &ToolCall) -> ProjectState {
        self.folds_as(agent, call, true)
    }

    fn folds_as(&self, agent: AgentId, call: &ToolCall, settle: bool) -> ProjectState {
        let plan = self
            .call(agent, call)
            .unwrap_or_else(|e| panic!("{call:?} refused: {e}"));
        let mut state = self.state.clone();
        let mut seq = state.seq().unwrap().0;
        let proposed = x100_core::event::ProjectEvent::ActionProposed(x100_core::action::Action {
            id: self.action(),
            agent,
            request: x100_core::action::Request::Tool {
                driver: x100_core::id::DriverId::from_u128(0xd),
                call: call.clone(),
            },
        });
        let ruled = |event| x100_core::event::ProjectEvent::Action {
            action: self.action(),
            event,
        };
        let classified =
            x100_core::action::ActionEvent::Classified(x100_core::action::Classification {
                kind: x100_core::action::ActionKind::Other,
                risk: x100_core::action::Risk::Low,
                by: x100_core::action::ClassifiedBy::Rules,
                why: "allowed".into(),
            });
        let head = [
            (x100_core::party::Actor::Agent(agent), proposed),
            (x100_core::party::Actor::Daemon, ruled(classified)),
            (
                x100_core::party::Actor::Daemon,
                ruled(x100_core::action::ActionEvent::Allowed),
            ),
        ];
        // An accept's merge lands in the same call when nothing holds it, as the desk does it.
        let landed = plan.merge.map(|m| {
            (
                x100_core::party::Actor::Daemon,
                x100_core::event::ProjectEvent::Task {
                    task: m.task,
                    event: x100_core::task::TaskEvent::Merged {
                        commit: x100_core::git::CommitId("0".repeat(40)),
                    },
                },
            )
        });
        let batch: Vec<_> = head.into_iter().chain(plan.events).chain(landed).collect();
        self.append(&mut state, &mut seq, batch, settle);
        // A slot the call freed takes the next queued task, in an append of its own, as the
        // desk's writer does it.
        if settle {
            let promoted = crate::tools::promoted(&state, &self.clock);
            self.append(&mut state, &mut seq, promoted, true);
        }
        state
    }

    fn append(
        &self,
        state: &mut ProjectState,
        seq: &mut u64,
        mut batch: crate::ctx::Events,
        settle: bool,
    ) {
        if settle {
            let closed = crate::settle::settle(state, &batch, &self.clock);
            batch.extend(closed);
        }
        for (by, event) in batch {
            *seq += 1;
            let e = Envelope {
                seq: Seq(*seq),
                at: self.clock.now(),
                by,
                event,
            };
            state.admit(&e).expect("the call's events are admitted");
            state.apply(&e).expect("the call's events fold");
        }
    }
}

#[test]
fn a_legacy_status_wait_cannot_resume_but_a_real_question_can() {
    use x100_core::event::ProjectEvent;
    use x100_core::party::Party;

    let mut s = scene();
    let id = s.f.budget_question;
    let call = ToolCall::Wait {
        on: WaitOn::Reply {
            message: id,
            from: Party::Builder,
        },
        deadline: None,
        task: s.f.brief,
        progress: Progress {
            note: "Still here.".into(),
            done: None,
        },
    };
    let plan = s
        .call(s.f.ceo, &call)
        .expect("the genuine builder question can resume");
    assert!(plan.reply.unwrap().contains("\"resumed\":true"));
    for e in &mut s.f.log {
        if let ProjectEvent::MessageSent(m) = &mut e.event
            && m.id == id
        {
            m.body = "The budget is set.".into();
        }
    }
    s.state = ProjectState::fold(&s.f.log).expect("the legacy status wait still folds");
    let refused = s.refused(s.f.ceo, &call);
    assert!(
        refused.contains("does not ask the builder a question"),
        "{refused}"
    );
}

#[test]
fn a_reply_to_an_agent_message_can_still_be_waited_on() {
    use x100_core::event::ProjectEvent;
    use x100_core::id::MessageId;
    use x100_core::message::{Message, Route};
    use x100_core::party::{Actor, Party};
    use x100_core::testing::LogBuilder;

    let mut s = scene();
    let message = MessageId::from_u128(91);
    let mut b = LogBuilder::after(s.f.log.clone());
    b.push(
        Actor::Agent(s.f.ceo),
        ProjectEvent::MessageSent(Message {
            id: message,
            route: Route::Between {
                from: s.f.ceo,
                to: s.f.tech,
            },
            body: "Please confirm receipt.".into(),
            attachments: vec![],
            in_reply_to: None,
        }),
    );
    s.state = ProjectState::fold(&b.finish()).unwrap();
    let on = WaitOn::Reply {
        message,
        from: Party::Agent(s.f.tech),
    };
    let call = ToolCall::Wait {
        on,
        deadline: None,
        task: s.f.brief,
        progress: Progress {
            note: "Waiting for Tech.".into(),
            done: None,
        },
    };
    let plan = s
        .call(s.f.ceo, &call)
        .expect("a reply from an agent can be waited on");
    assert!(plan.events.iter().any(|(_, event)| matches!(event,
        ProjectEvent::Agent { event: x100_core::agent::AgentEvent::WaitOpened(wait), .. }
            if wait.on == on
    )));
}

fn new_task(title: &str) -> Delegated {
    Delegated::New {
        title: title.into(),
        ask: "Do it.".into(),
        attachments: vec![],
        parent: None,
        spec_links: vec![],
        spec_ids: vec![],
        codebases: vec![],
    }
}

/// A new task under `parent`.
fn under(parent: TaskId, title: &str) -> Delegated {
    match new_task(title) {
        Delegated::New {
            title,
            ask,
            attachments,
            spec_links,
            spec_ids,
            codebases,
            ..
        } => Delegated::New {
            title,
            ask,
            attachments,
            parent: Some(parent),
            spec_links,
            spec_ids,
            codebases,
        },
        other => other,
    }
}

fn delegate(to: Delegatee, effort: Effort) -> ToolCall {
    ToolCall::Delegate {
        to,
        task: new_task("A task"),
        effort,
        priority: Default::default(),
        models: vec![],
        size: None,
    }
}

fn progress() -> Progress {
    Progress {
        note: "Halfway.".into(),
        done: Some(Percent::new(50).unwrap()),
    }
}

#[test]
fn only_the_ceo_forms_the_team_and_only_the_first_time() {
    let s = scene();
    let call = ToolCall::FormTeam {
        leads: vec![LeadSpec {
            role: "Ops".into(),
            charter: "Ops.".into(),
            effort: EffortRange::FULL,
            budget: Money::from_dollars(1),
        }],
    };
    assert!(
        s.refused(s.f.tech, &call)
            .contains("only the chief calls `form_team`")
    );
    assert!(s.refused(s.f.backend, &call).contains("only the chief"));
    assert!(s.refused(s.f.ceo, &call).contains("formed already"));
}

/// Leads formed together, and a worker started beside others, each get the creator's colour and
/// an outline that is neither the creator's nor a sibling's while one is left.
#[test]
fn a_new_agent_takes_its_creators_colour_and_an_outline_no_sibling_has() {
    let mut s = scene();
    let first_lead =
        s.f.log
            .iter()
            .position(|e| matches!(e.event, x100_core::event::ProjectEvent::AgentAdded(_)))
            .unwrap();
    s.state = ProjectState::fold(&s.f.log[..first_lead]).unwrap();
    let leads = [
        "Tech",
        "Product",
        "Marketing",
        "Ops",
        "Legal",
        "Sales",
        "Data",
    ]
    .map(|role| LeadSpec {
        role: role.into(),
        charter: format!("{role}."),
        effort: EffortRange::FULL,
        budget: Money::from_dollars(1),
    })
    .to_vec();
    let after = s.folds(s.f.ceo, &ToolCall::FormTeam { leads });
    let ceo = after.agent(s.f.ceo).unwrap().appearance;
    assert_eq!(ceo, Appearance::default());
    let looks: Vec<Appearance> = after
        .children(s.f.ceo)
        .into_iter()
        .map(|a| after.agent(a).unwrap().appearance)
        .collect();
    assert_eq!(looks.len(), 7);
    let outlines: std::collections::BTreeSet<_> = looks.iter().map(|l| l.outline).collect();
    assert_eq!(
        outlines.len(),
        7,
        "seven outlines besides the CEO's: {looks:?}"
    );
    assert!(
        looks
            .iter()
            .all(|l| l.hue == ceo.hue && l.outline != ceo.outline)
    );

    // Under Tech, which runs Backend and Frontend, in Tech's colour.
    let s = scene();
    let tech = s.state.agent(s.f.tech).unwrap().appearance;
    let siblings: Vec<_> = s
        .state
        .children(s.f.tech)
        .into_iter()
        .map(|a| s.state.agent(a).unwrap().appearance.outline)
        .collect();
    let worker = Delegatee::NewWorker {
        role: "QA".into(),
        charter: "Test it.".into(),
        effort: None,
        manager: false,
        max_concurrency: None,
    };
    let after = s.folds(s.f.tech, &delegate(worker, Effort::Low));
    let qa = after.agents().find(|a| a.role == "QA").unwrap().appearance;
    assert_eq!(qa.hue, tech.hue);
    assert_ne!(qa.outline, tech.outline);
    assert!(!siblings.contains(&qa.outline), "{siblings:?} {qa:?}");
}

#[test]
fn only_the_ceo_sets_effort_and_budgets_and_budgets_stay_inside_the_total() {
    let s = scene();
    let effort = ToolCall::SetEffort {
        agent: s.f.backend,
        range: EffortRange::FULL,
    };
    assert!(
        s.refused(s.f.tech, &effort)
            .contains("only the chief calls `set_effort`")
    );
    assert!(s.call(s.f.ceo, &effort).is_ok());
    let budget = |lead, dollars| ToolCall::SetBudget {
        lead,
        budget: Money::from_dollars(dollars),
    };
    assert!(
        s.refused(s.f.tech, &budget(s.f.tech, 1))
            .contains("only the chief calls `set_budget`")
    );
    assert!(
        s.refused(s.f.ceo, &budget(s.f.tech, 500))
            .contains("more than the project's total")
    );
    assert!(
        s.refused(s.f.ceo, &budget(s.f.backend, 1))
            .contains("not a lead")
    );
    s.folds(s.f.ceo, &budget(s.f.tech, 10));
}

#[test]
fn only_the_ceo_messages_the_builder_and_worker_dms_are_disallowed() {
    let s = scene();
    let to_builder = ToolCall::Message {
        to: Recipient::Builder,
        body: "Hello".into(),
        attachments: vec![],
        in_reply_to: None,
    };
    assert!(
        s.refused(s.f.tech, &to_builder)
            .contains("direct worker-to-worker messages are not allowed")
    );
    assert!(
        s.refused(s.f.research, &to_builder)
            .contains("only the chief")
    );
    s.folds(s.f.ceo, &to_builder);
    // Worker-to-worker DMs are disallowed (Rule 6), even from the chief.
    let chief_to_lead = ToolCall::Message {
        to: Recipient::Agent(s.f.product),
        body: "Which framework?".into(),
        attachments: vec![],
        in_reply_to: None,
    };
    assert!(
        s.refused(s.f.ceo, &chief_to_lead)
            .contains("direct worker-to-worker messages are not allowed")
    );
    let lead_to_lead = ToolCall::Message {
        to: Recipient::Agent(s.f.product),
        body: "Which framework?".into(),
        attachments: vec![],
        in_reply_to: None,
    };
    assert!(
        s.refused(s.f.tech, &lead_to_lead)
            .contains("direct worker-to-worker messages are not allowed")
    );
}

#[test]
fn managers_delegate_to_own_workers_and_non_managers_cannot_delegate() {
    let s = scene();
    let research = Delegatee::Child(s.f.research);
    assert!(
        s.refused(s.f.tech, &delegate(research, Effort::Low))
            .contains("not one of your workers")
    );
    let lead = s.refused(
        s.f.tech,
        &delegate(Delegatee::Child(s.f.product), Effort::Low),
    );
    assert!(lead.contains("comments on a task thread"), "{lead}");
    assert!(
        s.refused(s.f.tech, &delegate(Delegatee::Child(s.f.tech), Effort::Low))
            .contains("itself")
    );
    // Non-manager workers are refused `delegate` (Rule 7).
    assert!(
        s.refused(
            s.f.backend,
            &delegate(Delegatee::Child(s.f.migrations), Effort::Low)
        )
        .contains("only managers")
    );
    // Down the tree from a manager, the task's effort is clamped into the assignee's range.
    let after = s.folds(
        s.f.tech,
        &delegate(Delegatee::Child(s.f.backend), Effort::Max),
    );
    let opened = after
        .tasks()
        .find(|t| t.task.title == "A task")
        .expect("opened");
    let range = after.project().unwrap().team.effort(s.f.backend).unwrap();
    assert_eq!(opened.state.assignment().unwrap().effort, range.max());
    // A new leaf defaults to Low through High.
    let worker = |effort| Delegatee::NewWorker {
        role: "QA".into(),
        charter: "Test it.".into(),
        effort,
        manager: false,
        max_concurrency: None,
    };
    let after = s.folds(s.f.tech, &delegate(worker(None), Effort::Low));
    let qa = after.agents().find(|a| a.role == "QA").expect("started").id;
    assert_eq!(after.project().unwrap().team.parent(qa), Some(s.f.tech));
    assert_eq!(
        after.project().unwrap().team.effort(qa),
        Some(EffortRange::LEAF_DEFAULT)
    );
    let ranged = s.refused(
        s.f.tech,
        &delegate(worker(Some(EffortRange::FULL)), Effort::Low),
    );
    assert!(ranged.contains("leave `effort` out"), "{ranged}");
    let explicit = s.folds(
        s.f.ceo,
        &delegate(worker(Some(EffortRange::FULL)), Effort::Low),
    );
    let qa = explicit.agents().find(|a| a.role == "QA").unwrap().id;
    assert_eq!(
        explicit.project().unwrap().team.effort(qa),
        Some(EffortRange::FULL)
    );
    let leaf = s.folds(
        s.f.tech,
        &ToolCall::CreateWorker {
            role: "QA".into(),
            charter: "Runs tests.".into(),
            manager: false,
            effort: None,
            budget: None,
            max_concurrency: None,
        },
    );
    let qa = leaf.agents().find(|a| a.role == "QA").unwrap().id;
    assert_eq!(
        leaf.project().unwrap().team.effort(qa),
        Some(EffortRange::LEAF_DEFAULT)
    );
}

/// The chief can create both manager and non-manager workers directly (Rule 3) and delegate to
/// its direct children, without being blocked by `form_team` or `through_a_lead`.
#[test]
fn the_chief_can_create_and_delegate_to_managers_and_non_managers() {
    let s = scene();
    // Chief can still delegate to an existing lead.
    let after = s.folds(s.f.ceo, &delegate(Delegatee::Child(s.f.tech), Effort::Low));
    let opened = after
        .tasks()
        .find(|t| t.task.title == "A task")
        .expect("opened");
    assert_eq!(opened.state.assignment().unwrap().assignee, s.f.tech);

    // Chief cannot delegate directly to another manager's child (`backend` reports to `tech`).
    let not_child = s.refused(
        s.f.ceo,
        &delegate(Delegatee::Child(s.f.backend), Effort::Low),
    );
    assert!(not_child.contains("not one of your workers"), "{not_child}");

    // Chief can directly create and delegate to a new non-manager or manager worker.
    let direct = Delegatee::NewWorker {
        role: "Optimizer".into(),
        charter: "Runs parallel strategies.".into(),
        effort: None,
        manager: false,
        max_concurrency: Some(3),
    };
    let after = s.folds(s.f.ceo, &delegate(direct, Effort::Medium));
    let opt = after
        .agents()
        .find(|a| a.role == "Optimizer")
        .expect("created");
    assert_eq!(opt.max_concurrency, 3);
    assert_eq!(after.project().unwrap().team.parent(opt.id), Some(s.f.ceo));
    assert!(!after.project().unwrap().team.is_manager(opt.id));

    // Chief can also create a manager worker via `create_worker` even before `form_team`.
    let after = s.folds(
        s.f.ceo,
        &ToolCall::CreateWorker {
            role: "Platform".into(),
            charter: "Owns platform.".into(),
            manager: true,
            effort: Some(EffortRange::FULL),
            budget: Some(Money::from_dollars(5)),
            max_concurrency: None,
        },
    );
    let plat = after
        .agents()
        .find(|a| a.role == "Platform")
        .expect("created");
    assert!(after.project().unwrap().team.is_manager(plat.id));

    let mut s_pre = scene();
    let first_lead = s_pre
        .f
        .log
        .iter()
        .position(|e| matches!(e.event, x100_core::event::ProjectEvent::AgentAdded(_)))
        .unwrap();
    s_pre.state = ProjectState::fold(&s_pre.f.log[..first_lead]).unwrap();
    let empty = s_pre.refused(s_pre.f.ceo, &ToolCall::FormTeam { leads: vec![] });
    assert!(empty.contains("at least one lead"), "{empty}");
}

#[test]
fn a_raised_task_is_delegated_only_while_nobody_holds_it() {
    let s = scene();
    let raised = |task| ToolCall::Delegate {
        to: Delegatee::Child(s.f.frontend),
        task: Delegated::Raised(task),
        effort: Effort::Low,
        priority: Default::default(),
        models: vec![],
        size: None,
    };
    let after = s.folds(s.f.tech, &raised(s.f.bug));
    assert!(matches!(
        after.task(s.f.bug).unwrap().state,
        TaskState::InProgress(_)
    ));
    assert!(
        s.refused(s.f.tech, &raised(s.f.site))
            .contains("only a raised task")
    );
}

#[test]
fn an_agent_schedules_only_for_itself_and_its_own_agents() {
    let s = scene();
    let once = Schedule::Once {
        at: s.clock.now() + Duration::from_secs(60),
    };
    let wake = |agent| ToolCall::Schedule {
        when: once,
        does: JobRequest::Wake {
            agent,
            note: "Look again.".into(),
        },
    };
    assert!(
        s.refused(s.f.tech, &wake(s.f.research))
            .contains("not one of your agents")
    );
    s.folds(s.f.tech, &wake(s.f.tech));
    s.folds(s.f.tech, &wake(s.f.backend));
    let job_to = |to| ToolCall::Schedule {
        when: once,
        does: JobRequest::Delegate {
            to,
            title: "Smoke tests".into(),
            ask: "Run them.".into(),
            effort: Effort::Low,
        },
    };
    assert!(
        s.refused(s.f.ceo, &job_to(s.f.backend))
            .contains("not one of your agents")
    );
    assert!(
        s.refused(s.f.tech, &job_to(s.f.tech))
            .contains("not one of your agents")
    );
    s.folds(s.f.ceo, &job_to(s.f.tech));
    let often = ToolCall::Schedule {
        when: Schedule::Every {
            first: s.clock.now(),
            every: Interval::new(Duration::from_secs(60)).unwrap(),
        },
        does: JobRequest::Wake {
            agent: s.f.tech,
            note: "Again.".into(),
        },
    };
    assert!(s.refused(s.f.tech, &often).contains("too often"));
}

#[test]
fn an_agent_cancels_only_jobs_it_scheduled_and_only_while_they_can_fire() {
    let s = scene();
    let cancel = |job| ToolCall::CancelJob { job };
    assert!(
        s.refused(s.f.tech, &cancel(s.f.smoke_job))
            .contains("you did not schedule")
    );
    assert!(
        s.refused(s.f.ceo, &cancel(s.f.smoke_job))
            .contains("not scheduled")
    );
    assert!(
        s.refused(s.f.ceo, &cancel(JobId::from_u128(77)))
            .contains("no job")
    );
}

#[test]
fn only_the_delegator_reviews_and_only_a_reported_task() {
    let s = scene();
    let in_review = s
        .state
        .tasks()
        .find(|t| matches!(t.state, TaskState::InReview(..)))
        .expect("a task in review");
    let review = |task| ToolCall::Review {
        task,
        verdict: Verdict::Accept,
    };
    assert!(
        s.refused(s.f.tech, &review(in_review.task.id))
            .contains("you did not delegate")
    );
    assert!(
        s.refused(s.f.tech, &review(s.f.api))
            .contains("only a reported task")
    );
    let send_back = ToolCall::Review {
        task: in_review.task.id,
        verdict: Verdict::SendBack {
            note: "Warmer.".into(),
            effort: Some(Effort::Max),
        },
    };
    let delegator = match in_review.state.assignment().unwrap().delegator {
        x100_core::party::Party::Agent(a) => a,
        x100_core::party::Party::Builder => panic!("an agent's task"),
    };
    let after = s.folds(delegator, &send_back);
    assert!(matches!(
        after.task(in_review.task.id).unwrap().state,
        TaskState::InProgress(_)
    ));
    // Accepting names the merge of the assignee's branch into the delegator's.
    let accept = s.call(delegator, &review(in_review.task.id)).unwrap();
    assert!(accept.merge.is_some_and(|m| m.by == delegator));
}

#[test]
fn changes_of_its_own_stop_a_report_and_an_accept_but_not_a_send_back() {
    let mut s = scene();
    s.own_changes = vec!["index.html".into()];
    let held = |agent| {
        s.state
            .tasks()
            .find(|t| matches!(&t.state, TaskState::InProgress(a) if a.assignee == agent))
            .map(|t| t.task.id)
            .expect("a task in progress")
    };
    let report = ToolCall::Report {
        task: held(s.f.ceo),
        outcome: AgentOutcome::Completed,
        summary: "Done.".into(),
        no_evidence: None,
        evidence: vec![],
    };
    let refusal = s.refused(s.f.ceo, &report);
    assert!(refusal.contains("you changed these files yourself: index.html"));
    assert!(refusal.contains(&format!("git reset --hard refs/x100/settled/{}", s.f.ceo)));
    let in_review = s
        .state
        .tasks()
        .find(|t| matches!(t.state, TaskState::InReview(..)))
        .expect("a task in review");
    let delegator = match in_review.state.assignment().unwrap().delegator {
        x100_core::party::Party::Agent(a) => a,
        x100_core::party::Party::Builder => panic!("an agent's task"),
    };
    let accept = ToolCall::Review {
        task: in_review.task.id,
        verdict: Verdict::Accept,
    };
    assert!(
        s.refused(delegator, &accept)
            .contains("only their work is merged")
    );
    let send_back = ToolCall::Review {
        task: in_review.task.id,
        verdict: Verdict::SendBack {
            note: "Warmer.".into(),
            effort: None,
        },
    };
    assert!(s.call(delegator, &send_back).is_ok());
}

#[test]
fn only_the_assignee_reports_updates_or_waits_on_its_task() {
    let s = scene();
    let report = |task| ToolCall::Report {
        task,
        outcome: AgentOutcome::Completed,
        summary: "Done.".into(),
        no_evidence: None,
        evidence: vec![],
    };
    assert!(
        s.refused(s.f.product, &report(s.f.api))
            .contains("not yours")
    );
    assert!(
        s.refused(s.f.backend, &report(s.f.smoke))
            .contains("not in progress")
    );
    let after = s.folds(s.f.backend, &report(s.f.api));
    assert!(matches!(
        after.task(s.f.api).unwrap().state,
        TaskState::InReview(..)
    ));
    let update = ToolCall::UpdateTask {
        task: s.f.api,
        progress: progress(),
        effort: None,
        spec_links: None,
        spec_ids: None,
    };
    assert!(s.refused(s.f.tech, &update).contains("not yours"));
    let wait = |agent_task: TaskId, on| ToolCall::Wait {
        on,
        deadline: None,
        task: agent_task,
        progress: progress(),
    };
    let on_job = WaitOn::Job(s.f.smoke_job);
    assert!(
        s.refused(s.f.tech, &wait(s.f.api, on_job))
            .contains("not yours")
    );
    let unknown = WaitOn::Report(TaskId::from_u128(42));
    assert!(
        s.refused(s.f.backend, &wait(s.f.api, unknown))
            .contains("no task")
    );
    let not_mine = WaitOn::Report(s.f.copy);
    assert!(
        s.refused(s.f.backend, &wait(s.f.api, not_mine))
            .contains("did not delegate")
    );
}

#[test]
fn specs_files_and_previews_follow_their_rules() {
    let s = scene();
    let spec = |spec| ToolCall::WriteSpec {
        spec,
        status: SpecStatus::Draft,
        body: "# Draft".into(),
    };
    assert!(
        s.refused(s.f.tech, &spec(SpecKind::Brd))
            .contains("only the chief updates the specs")
    );
    assert!(
        s.refused(s.f.tech, &spec(SpecKind::Add))
            .contains("only the chief updates the specs")
    );
    assert!(
        s.refused(s.f.backend, &spec(SpecKind::Prd))
            .contains("only the chief updates the specs")
    );
    let after = s.folds(s.f.ceo, &spec(SpecKind::Add));
    let before = s.state.spec(SpecKind::Add).map_or(0, |r| r.spec.revision);
    assert_eq!(after.spec(SpecKind::Add).unwrap().spec.revision, before + 1);
    let file = ToolCall::AddFile {
        name: "shot.png".into(),
        media_type: "image/png".into(),
        size: 3,
        hash: ContentHash("sha256:none".into()),
    };
    assert!(s.refused(s.f.research, &file).contains("file store"));
    let empty = ToolCall::SetPreview { url: " ".into() };
    assert!(s.refused(s.f.frontend, &empty).contains("address"));
    let raise = |attachments| ToolCall::RaiseTask {
        title: "Dark mode".into(),
        ask: "Add it.".into(),
        part: None,
        attachments,
        parent: Some(s.f.brief),
        serves: None,
        spec_links: vec![],
        spec_ids: vec![],
        codebases: vec![],
        size: None,
    };
    assert!(
        s.refused(s.f.research, &raise(vec![]))
            .contains("only managers")
    );
    let ghost = x100_core::id::FileId::from_u128(404);
    assert!(s.refused(s.f.tech, &raise(vec![ghost])).contains("no file"));
    let after = s.folds(s.f.tech, &raise(vec![s.f.sketch]));
    assert!(
        after
            .tasks()
            .any(|t| t.task.title == "Dark mode" && t.state == TaskState::NewIdea)
    );
    let preview = ToolCall::SetPreview {
        url: "http://localhost:4321".into(),
    };
    let after = s.folds(s.f.frontend, &preview);
    assert_eq!(
        after.project().unwrap().preview.as_deref(),
        Some("http://localhost:4321")
    );
}

#[test]
fn a_process_is_started_once_by_name_and_stopped_only_while_it_runs() {
    let s = scene();
    let start = |name: &str| ToolCall::StartProcess {
        name: ProcessName(name.into()),
        command: "npm run dev".into(),
        port: Some(5173),
    };
    let stop = ToolCall::StopProcess {
        name: ProcessName("web".into()),
    };
    for bad in ["", "../x", ".hidden", "a b"] {
        assert!(
            s.refused(s.f.frontend, &start(bad)).contains("name"),
            "{bad}"
        );
    }
    let empty = ToolCall::StartProcess {
        name: ProcessName("web".into()),
        command: "  ".into(),
        port: None,
    };
    assert!(s.refused(s.f.frontend, &empty).contains("empty"));
    let no_port = ToolCall::StartProcess {
        name: ProcessName("web".into()),
        command: "npm run dev".into(),
        port: Some(0),
    };
    assert!(s.refused(s.f.frontend, &no_port).contains("1 to 65535"));
    assert!(s.refused(s.f.frontend, &stop).contains("no process"));
    let plan = s.call(s.f.frontend, &start("web")).unwrap();
    assert_eq!(
        plan.process,
        Some(super::ProcessPlan::Start {
            name: ProcessName("web".into()),
            command: "npm run dev".into(),
            port: Some(5173),
        })
    );
    let running = Scene {
        state: s.folds(s.f.frontend, &start("web")),
        f: fernleaf(),
        clock: s.clock.clone(),
        dice: s.dice.clone(),
        settings: DaemonSettings::default(),
        own_changes: Vec::new(),
        pages: Vec::new(),
    };
    assert!(
        running
            .refused(running.f.frontend, &start("web"))
            .contains("already running")
    );
    let plan = running.call(running.f.frontend, &stop).unwrap();
    assert_eq!(
        plan.process,
        Some(super::ProcessPlan::Stop {
            name: ProcessName("web".into())
        })
    );
    let after = running.folds(running.f.frontend, &stop);
    let processes = &after.agent(running.f.frontend).unwrap().processes;
    assert!(!processes.contains_key(&ProcessName("web".into())));
}

mod evidence;
mod memory;
mod reflect;
mod reshape;
mod scratchpad;
mod search;
mod spec_curation;
mod spec_refs;
mod tree;

/// Pause, resume, stop and start again are the builder's own controls: the daemon serves them to
/// the builder's clients only, and no tool an agent is given reaches them. A stop is then fenced
/// at the desk, which refuses every call of an agent it holds.
#[test]
fn no_agent_tool_pauses_resumes_stops_or_starts_work_again() {
    let controls = [
        "pause",
        "pause_project",
        "resume",
        "resume_project",
        "stop",
        "stop_task",
        "stop_agent",
        "stop_work",
        "start_again",
        "stop_everything",
    ];
    for name in controls {
        assert_eq!(super::Tool::named(name), None, "{name} is no agent's tool");
    }
    for tool in super::Tool::ALL {
        let name = tool.name();
        // Stopping a process an agent started in its own sandbox is its own business.
        let control = name.contains("pause")
            || name.contains("resume")
            || name.contains("again")
            || (name.starts_with("stop") && name != "stop_process");
        assert!(
            !control,
            "{name} would let an agent use the builder's controls"
        );
    }
}

#[test]
fn a_wait_on_a_merge_that_ended_is_over_at_once_and_one_on_no_merge_is_refused() {
    use x100_core::agent::AgentEvent;
    use x100_core::event::ProjectEvent;
    use x100_core::inbox::InboxItem;
    use x100_core::wait::WaitEnd;
    let mut s = scene();
    let reported = s
        .state
        .tasks()
        .find(|t| matches!(t.state, TaskState::InReview(..)))
        .expect("a task in review")
        .task
        .id;
    let delegator = match s
        .state
        .task(reported)
        .unwrap()
        .state
        .assignment()
        .unwrap()
        .delegator
    {
        x100_core::party::Party::Agent(a) => a,
        x100_core::party::Party::Builder => panic!("an agent's task"),
    };
    let held = s.state.current_task(delegator).unwrap().task.id;
    let wait = |on| ToolCall::Wait {
        on: WaitOn::Merge(on),
        deadline: None,
        task: held,
        progress: progress(),
    };
    assert!(
        s.refused(delegator, &wait(reported))
            .contains("waits for your review, so nothing is being merged")
    );
    let accept = ToolCall::Review {
        task: reported,
        verdict: Verdict::Accept,
    };
    let base = s.state.clone();
    // The merge landed in the accept, before the wait.
    s.state = s.folds(delegator, &accept);
    let plan = s.call(delegator, &wait(reported)).expect("carried out");
    let reply: serde_json::Value = serde_json::from_str(plan.reply.as_deref().unwrap()).unwrap();
    assert_eq!(reply["merged"], "0".repeat(40));
    assert!(reply["over"].as_str().unwrap().contains("landed already"));
    let after = s.folds(delegator, &wait(reported));
    let waiter = after.agent(delegator).unwrap();
    let opened = waiter.waits.len();
    assert_eq!(
        opened,
        s.state.agent(delegator).unwrap().waits.len(),
        "the wait is over"
    );
    let ended = |state: &ProjectState| {
        let a = state.agent(delegator).unwrap();
        a.inbox
            .waiting()
            .filter(|i| {
                matches!(
                    a.items.get(i),
                    Some(InboxItem::WaitEnded {
                        end: WaitEnd::Satisfied,
                        ..
                    })
                )
            })
            .count()
    };
    assert_eq!(
        ended(&after),
        ended(&s.state) + 1,
        "and its agent has a turn to carry on in"
    );
    // The merge went back before the wait.
    let mut back = base.clone();
    let mut seq = back.seq().unwrap().0;
    for event in [
        ProjectEvent::Task {
            task: reported,
            event: x100_core::task::TaskEvent::Reviewed(Verdict::Accept),
        },
        ProjectEvent::Task {
            task: reported,
            event: x100_core::task::TaskEvent::MergeFailed {
                conflict: "site.html conflicts".into(),
            },
        },
    ] {
        seq += 1;
        back.apply(&Envelope {
            seq: Seq(seq),
            at: s.clock.now(),
            by: x100_core::party::Actor::Daemon,
            event,
        })
        .unwrap();
    }
    s.state = back;
    let plan = s.call(delegator, &wait(reported)).expect("carried out");
    let reply: serde_json::Value = serde_json::from_str(plan.reply.as_deref().unwrap()).unwrap();
    assert_eq!(reply["merge_failed"], "site.html conflicts");
    assert!(plan.events.iter().any(|(_, e)| matches!(
        e,
        ProjectEvent::Agent {
            event: AgentEvent::WaitEnded {
                end: WaitEnd::Satisfied,
                ..
            },
            ..
        }
    )));
    // A task with no merge: one its assignee still works on.
    let working = s
        .state
        .tasks()
        .find(|t| {
            matches!(&t.state, TaskState::InProgress(a)
                if a.delegator == x100_core::party::Party::Agent(delegator) && t.conflict.is_none())
        })
        .map(|t| t.task.id)
        .expect("a task its assignee works on");
    assert!(
        s.refused(delegator, &wait(working))
            .contains("is with its assignee and has no merge")
    );
}

/// The owner's decision of 2026-11-28: a wait on a report, a reply, a decision or a job that has
/// happened already is over at once, its answer saying what happened, so the turn has waited. One
/// on a job that can no longer fire is still refused.
#[test]
fn a_wait_on_what_has_happened_already_is_over_at_once_saying_what() {
    use x100_core::agent::AgentEvent;
    use x100_core::event::ProjectEvent;
    use x100_core::job::{JobEvent, JobState};
    use x100_core::party::{Actor, Party};
    use x100_core::wait::WaitEnd;
    let mut s = scene();
    let over = |s: &Scene, agent: AgentId, task: TaskId, on: WaitOn| -> serde_json::Value {
        let call = ToolCall::Wait {
            on,
            deadline: None,
            task,
            progress: progress(),
        };
        let plan = s
            .call(agent, &call)
            .unwrap_or_else(|e| panic!("{on:?} refused: {e}"));
        assert!(
            plan.events.iter().any(|(_, e)| matches!(
                e,
                ProjectEvent::Agent {
                    event: AgentEvent::WaitOpened(_),
                    ..
                }
            )) && plan.events.iter().any(|(_, e)| matches!(
                e,
                ProjectEvent::Agent {
                    event: AgentEvent::WaitEnded {
                        end: WaitEnd::Satisfied,
                        ..
                    },
                    ..
                }
            )),
            "{on:?} is opened and over at once"
        );
        let after = s.settles(agent, &call);
        assert_eq!(
            after.agent(agent).unwrap().waits.len(),
            s.state.agent(agent).unwrap().waits.len(),
            "{on:?} leaves no wait open"
        );
        serde_json::from_str(plan.reply.as_deref().unwrap()).unwrap()
    };

    // A report that has come.
    let (reported, by) = s
        .state
        .tasks()
        .find_map(|t| match &t.state {
            TaskState::InReview(a, _) => match a.delegator {
                Party::Agent(d) => Some((t.task.id, d)),
                Party::Builder => None,
            },
            _ => None,
        })
        .expect("a task in review");
    let held = s.state.current_task(by).unwrap().task.id;
    let answer = over(&s, by, held, WaitOn::Report(reported));
    assert_eq!(answer["task"], serde_json::json!(reported));
    assert_eq!(answer["reported"], "completed");
    assert!(!answer["summary"].as_str().unwrap().is_empty());
    assert!(
        answer["over"]
            .as_str()
            .unwrap()
            .contains("had come already")
    );

    // A reply that has come: the chief's first question to the builder was answered.
    let ceo = s.f.ceo;
    let (asked, reply) = s
        .state
        .messages()
        .find_map(|m| {
            (m.message.route == x100_core::message::Route::CeoToBuilder)
                .then_some(())
                .and(m.reply.map(|r| (m.message.id, r)))
        })
        .expect("a question the builder answered");
    let ceo_task = s.state.current_task(ceo).unwrap().task.id;
    let answer = over(
        &s,
        ceo,
        ceo_task,
        WaitOn::Reply {
            message: asked,
            from: Party::Builder,
        },
    );
    assert_eq!(answer["reply"]["message"], serde_json::json!(reply));
    assert_eq!(
        answer["reply"]["body"],
        s.state.message(reply).unwrap().message.body
    );

    // A decision made: an action of the agent's that is no longer held.
    let (decided, agent) = s
        .state
        .actions()
        .filter(|a| a.state != x100_core::action::ActionState::Held)
        .find_map(|a| {
            let me = a.action.agent;
            s.state.current_task(me).map(|_| (a.action.id, me))
        })
        .expect("a decided action of an agent at work");
    let task = s.state.current_task(agent).unwrap().task.id;
    let answer = over(&s, agent, task, WaitOn::Decision(decided));
    assert_eq!(answer["action"], serde_json::json!(decided));
    assert!(answer["decided"].is_string());

    // A job cancelled, which can no longer fire, and one that has fired.
    let cancelled = s.f.smoke_job;
    assert!(matches!(
        s.state.job(cancelled).unwrap().state,
        JobState::Cancelled
    ));
    let call = ToolCall::Wait {
        on: WaitOn::Job(cancelled),
        deadline: None,
        task: held,
        progress: progress(),
    };
    assert!(s.refused(by, &call).contains("become impossible"));
    let job = JobId::from_u128(0x10b);
    let mut seq = s.state.seq().unwrap().0;
    for event in [
        ProjectEvent::JobScheduled(x100_core::job::Job {
            id: job,
            when: Schedule::Once { at: s.clock.now() },
            does: x100_core::job::ProjectJob::Wake {
                scheduled_by: by,
                agent: by,
                note: "Look again.".into(),
            },
        }),
        ProjectEvent::Job {
            job,
            event: JobEvent::Fired { at: s.clock.now() },
        },
    ] {
        seq += 1;
        s.state
            .apply(&Envelope {
                seq: Seq(seq),
                at: s.clock.now(),
                by: Actor::Daemon,
                event,
            })
            .unwrap();
    }
    let answer = over(&s, by, held, WaitOn::Job(job));
    assert_eq!(answer["job"], serde_json::json!(job));
    assert!(answer["over"].as_str().unwrap().contains("fired already"));
}

/// Brings in every task delegated under `task` that is still out, as its delegator would: one in
/// progress is reported and discarded, one reported is discarded, one merging lands.
fn all_in_below(s: &mut Scene, task: TaskId) {
    use x100_core::event::ProjectEvent;
    use x100_core::evidence::Shown;
    use x100_core::party::{Actor, Party};
    use x100_core::task::{Outcome, Report, TaskEvent};

    let mut below = s.state.task(task).unwrap().children.clone();
    while let Some(t) = below.pop() {
        let rec = s.state.task(t).unwrap();
        below.extend(rec.children.iter().copied());
        let (assignee, delegator) = match &rec.state {
            TaskState::InProgress(a) | TaskState::InReview(a, _) | TaskState::Promoting(a, _) => {
                (a.assignee, a.delegator)
            }
            _ => continue,
        };
        let by_delegator = match delegator {
            Party::Agent(d) => Actor::Agent(d),
            Party::Builder => Actor::Builder,
        };
        let discard = TaskEvent::Reviewed(Verdict::Discard {
            reason: "Not needed.".into(),
        });
        let events = match &rec.state {
            TaskState::InProgress(_) => vec![
                (
                    Actor::Agent(assignee),
                    TaskEvent::Reported(Report {
                        outcome: Outcome::Completed,
                        summary: "Done.".into(),
                        shown: Shown::Nothing,
                    }),
                ),
                (by_delegator, discard),
            ],
            TaskState::InReview(..) => vec![(by_delegator, discard)],
            _ => vec![(
                Actor::Daemon,
                TaskEvent::Merged {
                    commit: x100_core::git::CommitId("2".repeat(40)),
                },
            )],
        };
        for (by, event) in events {
            let seq = s.state.seq().unwrap().0 + 1;
            s.state
                .apply(&Envelope {
                    seq: Seq(seq),
                    at: s.clock.now(),
                    by,
                    event: ProjectEvent::Task { task: t, event },
                })
                .expect("folds");
        }
    }
}

/// What keeps a completed report back: the tasks delegated under it that are in progress, or
/// reported and not yet reviewed, each named with its number, its assignee and what to do. A task
/// only planned holds no work, and a discarded one is done with, so neither does; and a failed
/// report goes whatever is out, so an agent can always give up.
#[test]
fn a_completed_report_waits_for_the_work_delegated_under_it() {
    let mut s = scene();
    let (ceo, epic) = (s.f.ceo, s.f.brief);
    let report = |outcome| ToolCall::Report {
        task: epic,
        outcome,
        summary: "Launched.".into(),
        no_evidence: None,
        evidence: vec![],
    };
    let refused = s.refused(ceo, &report(AgentOutcome::Completed));
    let (site, copy) = (s.f.site, s.f.copy);
    let number = |t| s.state.task(t).unwrap().seq + 1;
    for words in [
        format!("task {epic} (Launch Fernleaf) still has work delegated under it that is not in"),
        format!(
            "- T-{:03} {site} (Build the site), in progress with {} (Tech): wait on its report \
             with `wait` on `report` = {site}",
            number(site),
            s.f.tech
        ),
        format!(
            "- T-{:03} {copy} (Write the launch copy), reported by {} (Marketing): review it \
             with `review`",
            number(copy),
            s.f.marketing
        ),
        "If the task cannot be done, report it failed.".to_owned(),
    ] {
        assert!(refused.contains(&words), "{words:?} is not in: {refused}");
    }
    let failed = AgentOutcome::Failed {
        reason: "The launch is off.".into(),
    };
    s.call(ceo, &report(failed)).expect("a failed report goes");

    // Discarded, and planned under it, the report goes.
    all_in_below(&mut s, epic);
    s.state = s.folds(
        ceo,
        &ToolCall::RaiseTask {
            title: "Dark mode".into(),
            ask: "Add it.".into(),
            part: None,
            attachments: vec![],
            parent: Some(epic),
            serves: None,
            spec_links: vec![],
            spec_ids: vec![],
            codebases: vec![],
            size: None,
        },
    );
    assert!(
        s.state
            .tasks()
            .any(|t| t.task.title == "Dark mode" && matches!(t.state, TaskState::NewIdea))
    );
    s.call(ceo, &report(AgentOutcome::Completed))
        .expect("with the work under it in, the report goes");
}

#[test]
fn chief_can_resume_or_report_a_failed_builder_task_from_in_review() {
    use x100_core::event::ProjectEvent;
    use x100_core::evidence::Shown;
    use x100_core::party::Actor;
    use x100_core::signal::SignalKind;
    use x100_core::task::{Outcome, Report, TaskEvent, TaskFailure};

    let mut s = scene();
    let epic = s.f.brief;
    let ceo = s.f.ceo;

    // Put the chief's top-level builder task into InReview(Failed), as a daemon failure does.
    let seq = s.state.seq().unwrap().0 + 1;
    s.state
        .apply(&Envelope {
            seq: Seq(seq),
            at: s.clock.now(),
            by: Actor::Daemon,
            event: ProjectEvent::Task {
                task: epic,
                event: TaskEvent::Reported(Report {
                    outcome: Outcome::Failed(TaskFailure::NoProgress { turns: 3 }),
                    summary: "stopped without progress".into(),
                    shown: Shown::Nothing,
                }),
            },
        })
        .expect("failed report folds");
    assert!(matches!(
        s.state.task(epic).unwrap().state,
        TaskState::InReview(_, _)
    ));
    assert!(!s.state.agent(ceo).unwrap().open_tasks.contains(&epic));

    let sent_back_before = s
        .state
        .signals()
        .iter()
        .filter(|sig| sig.kind == SignalKind::SentBack)
        .count();

    // Tools that strictly need InProgress point the chief at start_task or report.
    let refusal = s.refused(
        ceo,
        &ToolCall::UpdateTask {
            task: epic,
            progress: progress(),
            effort: None,
            spec_links: None,
            spec_ids: None,
        },
    );
    assert!(
        refusal.contains("not in progress")
            && refusal.contains("start_task")
            && refusal.contains("report"),
        "{refusal}"
    );

    // Path 1: start_task resumes the failed builder task back into InProgress without a
    // spurious SentBack signal.
    let resumed = s.folds(ceo, &ToolCall::StartTask { task: epic });
    assert!(matches!(
        resumed.task(epic).unwrap().state,
        TaskState::InProgress(_)
    ));
    assert!(resumed.agent(ceo).unwrap().open_tasks.contains(&epic));
    let sent_back_after_resume = resumed
        .signals()
        .iter()
        .filter(|sig| sig.kind == SignalKind::SentBack)
        .count();
    assert_eq!(sent_back_after_resume, sent_back_before);

    // Path 2: report submits a completed report directly from InReview(Failed) and plans a
    // merge to main without emitting a SentBack signal. Not while the team's work under it is
    // still out: once all of it is in, it goes.
    let report = ToolCall::Report {
        task: epic,
        outcome: AgentOutcome::Completed,
        summary: "All tests pass and the work is ready.".into(),
        no_evidence: None,
        evidence: vec![],
    };
    let refused = s.refused(ceo, &report);
    assert!(
        refused.contains("still has work delegated under it that is not in"),
        "{refused}"
    );
    let out = s.state.clone();
    all_in_below(&mut s, epic);
    let plan = s.call(ceo, &report).expect("direct report allowed");
    assert_eq!(
        plan.merge.as_ref().map(|m| m.into),
        Some(crate::branches::Target::Main)
    );
    let after = s.folds(ceo, &report);
    assert!(matches!(
        &after.task(epic).unwrap().state,
        TaskState::Done(_, r) if r.outcome == Outcome::Completed
    ));
    assert!(after.task(epic).unwrap().merged.is_some());
    let sent_back_after_report = after
        .signals()
        .iter()
        .filter(|sig| sig.kind == SignalKind::SentBack)
        .count();
    assert_eq!(sent_back_after_report, sent_back_before);
    s.state = out;

    // A non-builder task in InReview (delegated by an agent) is still refused by start_task
    // and by report from its assignee.
    let child_in_review = s
        .state
        .tasks()
        .find(|t| {
            matches!(
                &t.state,
                TaskState::InReview(a, _) if a.delegator != x100_core::party::Party::Builder
            )
        })
        .expect("a child task in review");
    let child_id = child_in_review.task.id;
    let child_assignee = child_in_review.state.assignment().unwrap().assignee;
    assert!(
        s.refused(ceo, &ToolCall::StartTask { task: child_id })
            .contains("failed builder task in review")
    );
    assert!(
        s.refused(
            child_assignee,
            &ToolCall::Report {
                task: child_id,
                outcome: AgentOutcome::Completed,
                summary: "retry".into(),
                no_evidence: None,
                evidence: vec![],
            }
        )
        .contains("not in progress")
    );
}

/// PRD-83: a manager hands a task on with the models to run it on, in order. The list is checked
/// against what the allowed harnesses offer, at the efforts they offer, and kept with the task.
#[test]
fn delegate_takes_an_ordered_list_of_models_checked_against_what_is_allowed() {
    use x100_core::harness::{ModelChoice, ModelName};
    use x100_core::testing::{gpt, opus};

    let s = scene();
    let daemon = x100_core::fold::DaemonState::fold(&x100_core::testing::daemon_log(
        x100_core::testing::START,
    ))
    .unwrap();
    let call_with_daemon = |agent, call: &ToolCall| {
        let ctx = Ctx {
            project_id: None,
            agent,
            driver: None,
            action: s.action(),
            now: s.clock.now(),
            settings: &s.settings,
            clock: &s.clock,
            dice: &s.dice,
            file_stored: false,
            homebox: None,
            unmerged: false,
            own_changes: &s.own_changes,
            pages: &s.pages,
            found: None,
            file_read: None,
            daemon: Some(&daemon),
            suppress_comment_wake: false,
        };
        plan(&s.state, &ctx, call)
    };
    let on = |of: x100_core::harness::HarnessModel, effort| ModelChoice {
        harness: Some(of.harness),
        model: of.model,
        effort,
    };
    let with = |models: Vec<ModelChoice>| ToolCall::Delegate {
        to: Delegatee::Child(s.f.backend),
        task: new_task("A task"),
        effort: Effort::Medium,
        priority: Default::default(),
        models,
        size: None,
    };
    let list = vec![on(opus(), Effort::High), on(gpt(), Effort::Medium)];
    let plan = call_with_daemon(s.f.tech, &with(list.clone())).expect("an allowed list");
    // Backend has the API in progress, so the task waits in its queue, with its models.
    let opened = plan.events.iter().find_map(|(_, e)| match e {
        x100_core::event::ProjectEvent::TaskOpened {
            opening: x100_core::task::Opening::Queued(a),
            ..
        } => Some(a.models.clone()),
        _ => None,
    });
    assert_eq!(opened, Some(list.clone()));

    // A model no allowed harness offers is refused, with what is allowed.
    let unknown = ModelChoice {
        harness: None,
        model: ModelName("nonexistent-model".into()),
        effort: Effort::High,
    };
    let refused = call_with_daemon(s.f.tech, &with(vec![unknown])).unwrap_err();
    assert!(refused.contains("no allowed harness offers"), "{refused}");
    assert!(refused.contains("gpt-codex"), "{refused}");
    // So is an effort the model does not offer, and the same entry twice.
    let refused = call_with_daemon(s.f.tech, &with(vec![on(opus(), Effort::Low)]));
    assert!(refused.is_err(), "{refused:?}");
    let twice = vec![on(gpt(), Effort::Medium), on(gpt(), Effort::Medium)];
    let refused = call_with_daemon(s.f.tech, &with(twice)).unwrap_err();
    assert!(refused.contains("twice"), "{refused}");
}

#[test]
fn first_class_spec_docs_specs_codebases_environments_evidence_and_vault_scopes() {
    use x100_core::credential::{Credential, CredentialScope, Projects, VaultScope};
    use x100_core::environment::{EnvironmentKind, EnvironmentPurpose, EnvironmentStatus};
    use x100_core::event::DaemonEvent;
    use x100_core::evidence::EvidenceKind;
    use x100_core::fold::DaemonState;
    use x100_core::id::{CredentialRef, ProjectId};

    let mut s = scene();
    let project_a = ProjectId::from_u128(0xAA);
    let project_b = ProjectId::from_u128(0xBB);

    // 1. Chief-only SpecDocument & Specification writes, ordering, and non-chief refusal.
    let write_doc = ToolCall::WriteSpecDoc {
        id: None,
        title: "Architecture".into(),
        description: "Core architecture specs".into(),
        status: SpecStatus::Draft,
    };
    let err = s.refused(s.f.tech, &write_doc);
    assert!(err.contains("only the chief"), "{err}");
    let err = s.refused(s.f.backend, &write_doc);
    assert!(err.contains("only the chief"), "{err}");

    s.state = s.folds(s.f.ceo, &write_doc);
    let doc_id = s
        .state
        .spec_docs()
        .find(|d| d.doc.title == "Architecture")
        .expect("doc created")
        .doc
        .id;

    let upsert_a = ToolCall::UpsertSpec {
        id: None,
        doc: doc_id,
        code: Some("ARCH-1".into()),
        title: "Event log".into(),
        body: "All state derives from append-only events.".into(),
        category: "Storage".into(),
        subcategory: Some("Durability".into()),
        order: Some(0),
        status: SpecStatus::Approved,
    };
    let upsert_b = ToolCall::UpsertSpec {
        id: None,
        doc: doc_id,
        code: Some("ARCH-2".into()),
        title: "Sandbox".into(),
        body: "Workers run inside isolated sandboxes.".into(),
        category: "Security".into(),
        subcategory: None,
        order: Some(1),
        status: SpecStatus::Draft,
    };
    s.state = s.folds(s.f.ceo, &upsert_a);
    s.state = s.folds(s.f.ceo, &upsert_b);
    let specs = s.state.specs_in_doc(doc_id);
    assert_eq!(specs.len(), 2);
    let (spec_a, spec_b) = (specs[0].spec.id, specs[1].spec.id);

    // Reorder specs (Chief only).
    let reorder = ToolCall::ReorderSpecs {
        doc: doc_id,
        order: vec![spec_b, spec_a],
    };
    assert!(s.refused(s.f.tech, &reorder).contains("only the chief"));
    s.state = s.folds(s.f.ceo, &reorder);
    let reordered: Vec<_> = s
        .state
        .specs_in_doc(doc_id)
        .into_iter()
        .map(|r| r.spec.id)
        .collect();
    assert_eq!(reordered, vec![spec_b, spec_a]);

    // All workers can read spec docs.
    let list_plan = s
        .call(s.f.backend, &ToolCall::ListSpecDocs {})
        .expect("worker can list spec docs");
    let list_val: serde_json::Value =
        serde_json::from_str(list_plan.reply.as_deref().unwrap()).unwrap();
    assert_eq!(list_val["spec_docs"].as_array().unwrap().len(), 4);
    let read_plan = s
        .call(s.f.backend, &ToolCall::ReadSpecDoc { doc: doc_id })
        .expect("worker can read spec doc");
    let read_val: serde_json::Value =
        serde_json::from_str(read_plan.reply.as_deref().unwrap()).unwrap();
    assert_eq!(read_val["specs"].as_array().unwrap().len(), 2);

    // Comment on Target::Spec routes to Chief + @mentioned worker.
    let comment_plan = s
        .call(
            s.f.backend,
            &ToolCall::Comment {
                on: x100_core::comment::Target::Spec(spec_a),
                body: "@Tech should we compress snapshots?".into(),
                in_reply_to: None,
                mentions: vec![],
                evidence: vec![],
                request_review: false,
                no_evidence: None,
                stop: false,
            },
        )
        .expect("worker can comment on spec");
    let delivered: Vec<_> = comment_plan
        .events
        .iter()
        .filter_map(|(_, e)| match e {
            x100_core::event::ProjectEvent::Agent {
                agent,
                event: x100_core::agent::AgentEvent::Delivered { .. },
            } => Some(*agent),
            _ => None,
        })
        .collect();
    assert!(
        delivered.contains(&s.f.ceo),
        "Chief alerted on spec comment"
    );
    assert!(
        delivered.contains(&s.f.tech),
        "@Tech alerted on spec comment"
    );

    // 2. Manager-only add_codebase and upsert_environment; non-managers refused.
    let add_cb = ToolCall::AddCodebase {
        name: "mobile-app".into(),
        path: "/tmp/mobile-app".into(),
        default_branch: Some("main".into()),
        repository: Some("org/mobile-app".into()),
    };
    assert!(s.refused(s.f.backend, &add_cb).contains("only managers"));
    s.state = s.folds(s.f.tech, &add_cb);
    assert!(s.state.codebases().any(|c| c.name == "mobile-app"));

    let add_env = ToolCall::UpsertEnvironment {
        id: None,
        name: "prod-homebox".into(),
        kind: EnvironmentKind::Homebox {
            instance: "https://hb.example".into(),
            project_id: "hb_prod".into(),
            project_name: "fernleaf".into(),
            environment: "production".into(),
        },
        purpose: EnvironmentPurpose::Production,
        url: Some("https://fernleaf.hb.example".into()),
        status: EnvironmentStatus::Active,
    };
    assert!(s.refused(s.f.backend, &add_env).contains("only managers"));
    s.state = s.folds(s.f.tech, &add_env);
    let env_id = s
        .state
        .environments()
        .find(|e| e.name == "prod-homebox")
        .expect("env recorded")
        .id;

    // 3. First-class EvidenceItem across all 5 EvidenceKind variants linked to EnvironmentId.
    let kinds = [
        EvidenceKind::BrowserRecording {
            of: "http://127.0.0.1:3000".into(),
            steps: vec![],
        },
        EvidenceKind::Screenshot {
            of: "http://127.0.0.1:3000/home".into(),
        },
        EvidenceKind::CommandLog {
            command: "cargo test".into(),
            exit_code: Some(0),
        },
        EvidenceKind::Metric {
            name: "throughput".into(),
            value: "12500".into(),
            unit: Some("req/s".into()),
        },
        EvidenceKind::Artifact {
            media_type: "application/pdf".into(),
        },
    ];
    for (i, kind) in kinds.into_iter().enumerate() {
        let ev_call = ToolCall::AddEvidence {
            task: s.f.api,
            captured_on: Some(env_id),
            kind,
            file: None,
            summary: format!("Evidence item #{i}"),
        };
        s.state = s.folds(s.f.backend, &ev_call);
    }
    assert_eq!(s.state.task_evidences(s.f.api).count(), 5);
    assert!(
        s.state
            .task_evidences(s.f.api)
            .all(|e| e.item.captured_on == env_id)
    );

    // 4. Global Vault vs Project Vault visibility in list_secrets.
    let mut daemon = DaemonState::default();
    let now = s.clock.now();
    for (seq, cred) in [
        Credential {
            reference: CredentialRef::from_u128(1),
            name: "Global OpenAI".into(),
            vault: Some(VaultScope::Global),
            scope: CredentialScope {
                hosts: ["api.openai.com".into()].into(),
                commands: Default::default(),
                projects: Projects::All,
            },
        },
        Credential {
            reference: CredentialRef::from_u128(2),
            name: "Project A Stripe".into(),
            vault: Some(VaultScope::Project(project_a)),
            scope: CredentialScope {
                hosts: ["api.stripe.com".into()].into(),
                commands: Default::default(),
                projects: Projects::Only([project_a].into()),
            },
        },
        Credential {
            reference: CredentialRef::from_u128(3),
            name: "Project B Secret".into(),
            vault: Some(VaultScope::Project(project_b)),
            scope: CredentialScope {
                hosts: ["api.secret-b.example".into()].into(),
                commands: Default::default(),
                projects: Projects::Only([project_b].into()),
            },
        },
    ]
    .into_iter()
    .enumerate()
    {
        daemon
            .apply(&Envelope {
                seq: Seq(seq as u64 + 1),
                at: now,
                by: x100_core::party::Actor::Builder,
                event: DaemonEvent::CredentialAdded(cred),
            })
            .unwrap();
    }
    let ctx = Ctx {
        project_id: Some(project_a),
        agent: s.f.backend,
        driver: None,
        action: s.action(),
        now,
        settings: &s.settings,
        clock: &s.clock,
        dice: &s.dice,
        file_stored: false,
        homebox: None,
        unmerged: false,
        own_changes: &[],
        pages: &[],
        found: None,
        file_read: None,
        daemon: Some(&daemon),
        suppress_comment_wake: false,
    };
    let listed = plan(&s.state, &ctx, &ToolCall::ListSecrets {}).expect("worker can list secrets");
    let listed_val: serde_json::Value =
        serde_json::from_str(listed.reply.as_deref().unwrap()).unwrap();
    let secrets = listed_val["secrets"].as_array().unwrap();
    let names: Vec<&str> = secrets
        .iter()
        .map(|v| v["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, vec!["Global OpenAI", "Project A Stripe"]);
    assert_eq!(secrets[0]["vault"], "global");
    assert_eq!(secrets[1]["vault"], "project");

    // 5. DeleteSpec and DeleteSpecDoc (Chief only).
    let del_spec = ToolCall::DeleteSpec { spec: spec_a };
    assert!(s.refused(s.f.tech, &del_spec).contains("only the chief"));
    s.state = s.folds(s.f.ceo, &del_spec);
    assert_eq!(s.state.specs_in_doc(doc_id).len(), 1);
    let del_doc = ToolCall::DeleteSpecDoc { doc: doc_id };
    assert!(s.refused(s.f.tech, &del_doc).contains("only the chief"));
    s.state = s.folds(s.f.ceo, &del_doc);
    assert!(s.state.spec_doc(doc_id).is_none());
}

/// Fernleaf as a build before initialization stored it: the same run and team, with no
/// `ProjectInitialized`. That build wrote nothing where it stands, so a checkpoint takes its place
/// and every later event keeps its number. Replayed, as opening the stored log does.
fn scene_before_initialization() -> Scene {
    let mut s = scene();
    let ceo = s.f.ceo;
    for e in &mut s.f.log {
        if matches!(e.event, x100_core::event::ProjectEvent::ProjectInitialized) {
            e.event = x100_core::event::ProjectEvent::Checkpointed {
                agent: ceo,
                commit: x100_core::git::CommitId("0".repeat(40)),
            };
        }
    }
    s.state = ProjectState::fold(&s.f.log).expect("a stored log folds");
    s
}

#[test]
fn a_project_from_before_initialization_keeps_its_team_at_work_and_grows_it_once_initialized() {
    let s = scene_before_initialization();
    let project = s.state.project().unwrap();
    assert!(!project.is_initialized(), "it reads as not initialized");
    assert!(
        project.team.members().any(|(m, _)| m == s.f.backend),
        "its team stands as it was"
    );

    // No new team, lead or worker until the chief initializes it, and the refusal says so.
    let wanted = "Initialize the project first: call `initialize_project`, the team waits for it";
    let form = ToolCall::FormTeam {
        leads: vec![LeadSpec {
            role: "Design".into(),
            charter: "Draws it.".into(),
            effort: EffortRange::FULL,
            budget: Money::from_dollars(1),
        }],
    };
    assert_eq!(s.refused(s.f.ceo, &form), wanted);
    let create = ToolCall::CreateWorker {
        role: "Copy".into(),
        charter: "Writes the words.".into(),
        manager: false,
        effort: None,
        budget: None,
        max_concurrency: None,
    };
    assert_eq!(s.refused(s.f.tech, &create), wanted);
    let to_new = delegate(
        Delegatee::NewWorker {
            role: "Copy".into(),
            charter: "Writes the words.".into(),
            effort: None,
            manager: false,
            max_concurrency: None,
        },
        Effort::Medium,
    );
    assert_eq!(s.refused(s.f.tech, &to_new), wanted);
    let add_lead = ToolCall::ProposeChange(x100_core::tool::Proposal::Team {
        changes: vec![x100_core::team::TeamChange::AddLead(LeadSpec {
            role: "Design".into(),
            charter: "Draws it.".into(),
            effort: EffortRange::FULL,
            budget: Money::from_dollars(1),
        })],
        telemetry: "Two pages wait on a designer.".into(),
        team_toml: String::new(),
        signals: vec![signal()],
    });
    assert_eq!(s.refused(s.f.ceo, &add_lead), wanted);

    // Its existing agents keep working: a lead delegates to a worker it has, which reports.
    let existing = s.f.backend;
    s.folds(
        s.f.tech,
        &delegate(Delegatee::Child(existing), Effort::Medium),
    );
    let report = ToolCall::Report {
        task: s.f.api,
        outcome: AgentOutcome::Completed,
        summary: "Done.".into(),
        no_evidence: None,
        evidence: vec![],
    };
    let after = s.folds(s.f.backend, &report);
    assert!(matches!(
        after.task(s.f.api).unwrap().state,
        TaskState::InReview(..)
    ));

    // Once the chief initializes it, the team grows again.
    let initialized = Scene {
        state: s.folds(s.f.ceo, &ToolCall::InitializeProject {}),
        ..scene_before_initialization()
    };
    assert!(initialized.state.project().unwrap().is_initialized());
    initialized.folds(s.f.tech, &create);
    initialized.folds(s.f.ceo, &add_lead);
}

#[test]
fn only_the_assignees_supervisor_stops_its_turn() {
    let s = scene();
    let stop = |on| ToolCall::Comment {
        on: x100_core::comment::Target::Task(on),
        body: "Stop now.".into(),
        in_reply_to: None,
        mentions: vec![],
        evidence: vec![],
        request_review: false,
        no_evidence: None,
        stop: true,
    };
    // Backend holds the API task, and Tech is its supervisor.
    let plan = s
        .call(s.f.tech, &stop(s.f.api))
        .expect("Tech stops Backend's turn");
    assert_eq!(plan.interrupt, Some(s.f.backend));
    let stopping = plan.events.iter().any(|(_, e)| {
        matches!(e, x100_core::event::ProjectEvent::Commented(c) if c.stop && c.body == "Stop now.")
    });
    assert!(stopping, "the comment records that it stopped the turn");
    // Another lead, the assignee itself and the chief above its supervisor are refused.
    for who in [s.f.product, s.f.backend, s.f.ceo] {
        let refused = s.refused(who, &stop(s.f.api));
        assert!(refused.contains("only the supervisor"), "{who}: {refused}");
    }
    // A plain comment from any of them stops nothing.
    let mut plain = stop(s.f.api);
    if let ToolCall::Comment { stop, .. } = &mut plain {
        *stop = false;
    }
    assert_eq!(s.call(s.f.product, &plain).unwrap().interrupt, None);
}

/// A task handed on whole keeps the waits of everyone above it: the chief gives Tech a story and
/// Tech hands it on whole to a new manager worker, Platform, which hands it on to a worker of its
/// own, Migrations. Each delegator waits on the story, and each wait ends with the report that
/// comes to it, made once the work below is accepted, and not with a report made further down or
/// with a send-back.
#[test]
fn every_delegator_above_a_hand_on_waits_for_the_report_that_comes_to_it() {
    let mut s = scene();
    // The scenario's merges still being made land first, so Tech's own report can go up.
    let merging: Vec<TaskId> = s
        .state
        .tasks()
        .filter(|t| matches!(t.state, TaskState::Promoting(..)))
        .map(|t| t.task.id)
        .collect();
    for task in merging {
        let seq = Seq(s.state.seq().unwrap().0 + 1);
        let landed = Envelope {
            seq,
            at: s.clock.now(),
            by: x100_core::party::Actor::Daemon,
            event: x100_core::event::ProjectEvent::Task {
                task,
                event: x100_core::task::TaskEvent::Merged {
                    commit: x100_core::git::CommitId("1".repeat(40)),
                },
            },
        };
        s.state.admit(&landed).unwrap();
        s.state.apply(&landed).unwrap();
    }
    let (ceo, tech) = (s.f.ceo, s.f.tech);
    let epic = s
        .state
        .current_task(ceo)
        .expect("the chief holds a task")
        .task
        .id;
    let story = ToolCall::Delegate {
        to: Delegatee::Child(tech),
        task: under(epic, "Ship the waiting story"),
        effort: Effort::High,
        priority: Default::default(),
        models: vec![],
        size: None,
    };
    s.state = s.settles(ceo, &story);
    let story = s
        .state
        .tasks()
        .find(|t| t.task.title == "Ship the waiting story")
        .expect("the story")
        .task
        .id;
    let note = |text: &str| Progress {
        note: text.into(),
        done: None,
    };
    let wait = |task, text: &str| ToolCall::Wait {
        on: WaitOn::Report(story),
        deadline: None,
        task,
        progress: note(text),
    };
    let hand_on = |to| ToolCall::Delegate {
        to,
        task: Delegated::Held(story),
        effort: Effort::High,
        priority: Default::default(),
        models: vec![],
        size: None,
    };
    let hire = |role: &str, manager| Delegatee::NewWorker {
        role: role.into(),
        charter: "Do the story.".into(),
        effort: None,
        manager,
        max_concurrency: None,
    };
    let named =
        |state: &ProjectState, role: &str| state.agents().find(|a| a.role == role).expect(role).id;
    let report = ToolCall::Report {
        task: story,
        outcome: AgentOutcome::Completed,
        summary: "Done.".into(),
        no_evidence: None,
        evidence: vec![],
    };
    let review = |verdict| ToolCall::Review {
        task: story,
        verdict,
    };
    let send_back = || {
        review(Verdict::SendBack {
            note: "Once more.".into(),
            effort: None,
        })
    };
    let waiting = |state: &ProjectState, agent| {
        state
            .agent(agent)
            .unwrap()
            .waits
            .values()
            .any(|w| w.on == WaitOn::Report(story))
    };
    let assignee = |state: &ProjectState| {
        state
            .task(story)
            .unwrap()
            .state
            .assignment()
            .unwrap()
            .assignee
    };

    // Tech hands the story on whole, and then the chief waits on it in the task above.
    s.state = s.settles(tech, &hand_on(hire("Story platform", true)));
    let backend = named(&s.state, "Story platform");
    s.state = s.settles(ceo, &wait(epic, "Waiting on Tech's story."));
    // Two levels down: Platform hands it on again. Tech and Platform wait in the story itself.
    s.state = s.settles(backend, &hand_on(hire("Story migrations", false)));
    let migrations = named(&s.state, "Story migrations");
    s.state = s.settles(tech, &wait(story, "Tech: waiting on Backend."));
    s.state = s.settles(backend, &wait(story, "Backend: waiting on Migrations."));
    assert!(waiting(&s.state, ceo) && waiting(&s.state, tech) && waiting(&s.state, backend));

    // Each delegator's note is its own; the task's note is the agent's doing the work.
    s.state = s.settles(
        migrations,
        &ToolCall::UpdateTask {
            task: story,
            progress: note("Migrations: half done."),
            effort: None,
            spec_links: None,
            spec_ids: None,
        },
    );
    s.state = s.settles(tech, &wait(story, "Tech: still waiting."));
    let rec = s.state.task(story).unwrap();
    assert_eq!(
        rec.progress.as_ref().unwrap().note,
        "Migrations: half done."
    );
    assert_eq!(rec.handed_notes[&tech].note, "Tech: still waiting.");
    assert_eq!(
        rec.handed_notes[&backend].note,
        "Backend: waiting on Migrations."
    );

    // Migrations' report is Backend's: it ends Backend's wait and no one else's.
    s.state = s.settles(migrations, &report);
    assert!(!waiting(&s.state, backend), "the report came to Backend");
    assert!(waiting(&s.state, tech) && waiting(&s.state, ceo));
    // A send-back is not a report.
    s.state = s.settles(backend, &send_back());
    assert!(waiting(&s.state, tech) && waiting(&s.state, ceo));
    s.state = s.settles(migrations, &report);
    s.state = s.settles(backend, &review(Verdict::Accept));
    assert_eq!(
        assignee(&s.state),
        backend,
        "accepted, the story is Backend's again"
    );
    assert_eq!(
        s.state.task(story).unwrap().progress.as_ref().unwrap().note,
        "Backend: waiting on Migrations.",
        "back with Backend, its own note is the story's"
    );
    assert!(waiting(&s.state, tech) && waiting(&s.state, ceo));

    // Backend's report is Tech's.
    s.state = s.settles(backend, &report);
    assert!(!waiting(&s.state, tech), "the report came to Tech");
    assert!(waiting(&s.state, ceo));
    s.state = s.settles(tech, &send_back());
    s.state = s.settles(backend, &report);
    assert!(
        waiting(&s.state, ceo),
        "neither a send-back nor Backend's report is the chief's"
    );
    s.state = s.settles(tech, &review(Verdict::Accept));
    assert_eq!(assignee(&s.state), tech);

    // Tech's report is the chief's.
    s.state = s.settles(tech, &report);
    assert!(!waiting(&s.state, ceo), "the report came to the chief");
}

/// A delegator above a hand-on that waits after the work below was reported is not told it is over:
/// the report that comes to it is still to be made.
#[test]
fn a_wait_opened_after_a_report_below_a_hand_on_is_not_over() {
    let mut s = scene();
    let (ceo, tech, backend) = (s.f.ceo, s.f.tech, s.f.backend);
    let epic = s.state.current_task(ceo).unwrap().task.id;
    // Backend's one slot is free, so the task handed on to it below is delivered, not queued.
    s.state = s.settles(
        backend,
        &ToolCall::Report {
            task: s.f.api,
            outcome: AgentOutcome::Completed,
            summary: "Rate limited.".into(),
            no_evidence: None,
            evidence: vec![],
        },
    );
    s.state = s.settles(
        ceo,
        &ToolCall::Delegate {
            to: Delegatee::Child(tech),
            task: under(epic, "Report below first"),
            effort: Effort::High,
            priority: Default::default(),
            models: vec![],
            size: None,
        },
    );
    let story = s
        .state
        .tasks()
        .find(|t| t.task.title == "Report below first")
        .unwrap()
        .task
        .id;
    s.state = s.settles(
        tech,
        &ToolCall::Delegate {
            to: Delegatee::Child(s.f.backend),
            task: Delegated::Held(story),
            effort: Effort::High,
            priority: Default::default(),
            models: vec![],
            size: None,
        },
    );
    s.state = s.settles(
        backend,
        &ToolCall::Report {
            task: story,
            outcome: AgentOutcome::Completed,
            summary: "Done.".into(),
            no_evidence: None,
            evidence: vec![],
        },
    );
    let wait = ToolCall::Wait {
        on: WaitOn::Report(story),
        deadline: None,
        task: epic,
        progress: progress(),
    };
    s.state = s.settles(ceo, &wait);
    assert!(
        s.state
            .agent(ceo)
            .unwrap()
            .waits
            .values()
            .any(|w| w.on == WaitOn::Report(story)),
        "the chief's report is Tech's, still to come"
    );
}

/// A task delegated to a worker whose one slot is taken waits in its queue: nothing is delivered,
/// and its delegator is told its place, counting what is queued at its priority or above.
#[test]
fn a_task_delegated_to_a_busy_worker_is_queued_and_its_delegator_told_its_place() {
    use x100_core::agent::AgentEvent;
    use x100_core::capacity::Priority;
    use x100_core::event::ProjectEvent;
    let mut s = scene();
    let (tech, backend) = (s.f.tech, s.f.backend);
    let give = |title: &str, priority| ToolCall::Delegate {
        to: Delegatee::Child(backend),
        task: new_task(title),
        effort: Effort::Low,
        priority,
        models: vec![],
        size: None,
    };
    let plan = s
        .call(tech, &give("Paginate", Priority::Normal))
        .expect("delegated");
    assert!(
        !plan.events.iter().any(|(_, e)| matches!(
            e,
            ProjectEvent::Agent {
                event: AgentEvent::Delivered { .. },
                ..
            }
        )),
        "nothing is delivered to a full worker"
    );
    let reply: serde_json::Value = serde_json::from_str(plan.reply.as_deref().unwrap()).unwrap();
    assert_eq!(reply["queued"], 1, "{reply}");
    assert_eq!(reply["agent"], serde_json::json!(backend));
    assert!(
        reply["note"].as_str().unwrap().contains("(1 of 1 active)"),
        "{reply}"
    );
    s.state = s.settles(tech, &give("Paginate", Priority::Normal));
    s.state = s.settles(tech, &give("Rate limit", Priority::Later));
    let urgent = s
        .call(tech, &give("Fix the outage", Priority::Urgent))
        .expect("delegated");
    let reply: serde_json::Value = serde_json::from_str(urgent.reply.as_deref().unwrap()).unwrap();
    assert_eq!(reply["queued"], 1, "urgent goes to the head: {reply}");
    let normal = s
        .call(tech, &give("Cache", Priority::Normal))
        .expect("delegated");
    let reply: serde_json::Value = serde_json::from_str(normal.reply.as_deref().unwrap()).unwrap();
    assert_eq!(
        reply["queued"], 2,
        "after Paginate, before Rate limit: {reply}"
    );
    // Its report is still to come, so a wait on it waits.
    let paginate = s
        .state
        .tasks()
        .find(|t| t.task.title == "Paginate")
        .unwrap()
        .task
        .id;
    let site = s.f.site;
    s.state = s.settles(
        tech,
        &ToolCall::Wait {
            on: WaitOn::Report(paginate),
            deadline: None,
            task: site,
            progress: progress(),
        },
    );
    assert!(
        s.state
            .agent(tech)
            .unwrap()
            .waits
            .values()
            .any(|w| w.on == WaitOn::Report(paginate)),
        "a queued task's report is still to come"
    );
}
