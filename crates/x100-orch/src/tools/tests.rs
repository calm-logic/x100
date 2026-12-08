use std::time::Duration;

use x100_core::appearance::Appearance;
use x100_core::dice::SeededDice;
use x100_core::effort::{Effort, EffortRange};
use x100_core::event::{Envelope, Seq};
use x100_core::file::ContentHash;
use x100_core::fold::ProjectState;
use x100_core::id::{AgentId, JobId, RunId, TaskId};
use x100_core::job::{Interval, Schedule};
use x100_core::money::{Money, Percent};
use x100_core::process::ProcessName;
use x100_core::settings::DaemonSettings;
use x100_core::spec::{SpecKind, SpecStatus};
use x100_core::task::{Progress, TaskState, Verdict};
use x100_core::team::TeamLeadSpec;
use x100_core::testing::{Fernleaf, fernleaf};
use x100_core::time::{Clock, FakeClock};
use x100_core::tool::{AgentOutcome, Delegated, Delegatee, JobRequest, Recipient, ToolCall};

use super::{Ctx, Plan, plan};

struct Scene {
    f: Fernleaf,
    state: ProjectState,
    clock: FakeClock,
    dice: SeededDice,
    settings: DaemonSettings,
    pages: Vec<String>,
}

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
        pages: Vec::new(),
    }
}

impl Scene {
    fn call(&self, agent: AgentId, call: &ToolCall) -> Result<Plan, String> {
        let ctx = Ctx {
            project_id: None,
            agent,
            lease: None,
            action: self.action(),
            now: self.clock.now(),
            settings: &self.settings,
            clock: &self.clock,
            dice: &self.dice,
            file_stored: false,
            homebox: None,
            unmerged: false,
            pages: &self.pages,
            found: None,
            file_read: None,
            merge_request: None,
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

    fn action(&self) -> x100_core::id::ActionId {
        let at = self.state.seq().map_or(0, |s| s.0);
        x100_core::id::ActionId::from_u128(0xac00_0000 + u128::from(at))
    }

    fn folds(&self, agent: AgentId, call: &ToolCall) -> ProjectState {
        self.folds_as(agent, call, false)
    }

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
                lease: x100_core::run::Lease::first(RunId::from_u128(0xd)),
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
            state.apply(&e).expect("the call's events fold");
        }
    }
}

#[test]
fn a_wait_while_waiting_resumes_the_wait_it_has() {
    let s = scene();
    let lead = s.f.lead;
    let open = s.state.agent(lead).unwrap().waits.len();
    assert_eq!(open, 1, "fernleaf ends with the project lead waiting");
    let call = ToolCall::Wait {
        deadline: None,
        task: s.f.brief,
        progress: Progress {
            note: "Still here.".into(),
            done: None,
        },
        observe: None,
    };
    let plan = s.call(lead, &call).expect("resumed");
    assert!(plan.reply.unwrap().contains("\"resumed\":true"));
    assert_eq!(s.settles(lead, &call).agent(lead).unwrap().waits.len(), 1);
}

#[test]
fn a_wait_with_something_in_the_inbox_opens_none_and_is_over_at_once() {
    use x100_core::agent::AgentEvent;
    use x100_core::event::ProjectEvent;
    use x100_core::inbox::InboxItem;
    use x100_core::testing::LogBuilder;

    let mut s = scene();
    let tech = s.f.tech;
    let mut b = LogBuilder::after(s.f.log.clone());
    b.deliver(
        tech,
        InboxItem::Job {
            job: s.f.recheck_job,
            note: "Look again.".into(),
        },
    );
    s.state = ProjectState::fold(&b.finish()).unwrap();
    assert!(s.state.agent(tech).unwrap().waits.is_empty());
    let call = ToolCall::Wait {
        deadline: None,
        task: s.f.site,
        progress: progress(),
        observe: None,
    };
    let plan = s.call(tech, &call).expect("carried out");
    assert!(
        !plan.events.iter().any(|(_, e)| matches!(
            e,
            ProjectEvent::Agent {
                event: AgentEvent::WaitOpened(_),
                ..
            }
        )),
        "no wait is opened: {:?}",
        plan.events
    );
    let reply: serde_json::Value = serde_json::from_str(plan.reply.as_deref().unwrap()).unwrap();
    assert!(
        reply["over"]
            .as_str()
            .unwrap()
            .contains("nothing to wait for"),
        "{reply}"
    );
}

#[test]
fn wait_refuses_a_target_and_its_schema_has_none() {
    use crate::tools::Tool;
    let args = serde_json::json!({
        "on": { "report": TaskId::from_u128(1) },
        "task": TaskId::from_u128(1),
        "progress": { "note": "Waiting." },
    });
    let refused = Tool::Wait.parse(args).unwrap_err();
    assert!(refused.contains("takes no target"), "{refused}");
    let schema = crate::tools::schema::schema(Tool::Wait);
    assert!(schema["properties"].get("on").is_none(), "{schema}");
    assert!(
        Tool::Wait.description().contains("Wait on your inbox"),
        "{}",
        Tool::Wait.description()
    );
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
        fresh: false,
    }
}

fn progress() -> Progress {
    Progress {
        note: "Halfway.".into(),
        done: Some(Percent::new(50).unwrap()),
    }
}

#[test]
fn only_the_lead_forms_the_team_and_only_the_first_time() {
    let s = scene();
    let call = ToolCall::FormTeam {
        team_leads: vec![TeamLeadSpec {
            role: "Ops".into(),
            charter: "Ops.".into(),
            effort: EffortRange::FULL,
            budget: Money::from_dollars(1),
        }],
    };
    assert!(
        s.refused(s.f.tech, &call)
            .contains("only the project lead calls `form_team`")
    );
    assert!(
        s.refused(s.f.backend, &call)
            .contains("only the project lead")
    );
    assert!(s.refused(s.f.lead, &call).contains("formed already"));
}

#[test]
fn a_new_agent_takes_its_creators_colour_and_an_outline_no_sibling_has() {
    let mut s = scene();
    let first_team_lead =
        s.f.log
            .iter()
            .position(|e| matches!(e.event, x100_core::event::ProjectEvent::AgentAdded(_)))
            .unwrap();
    s.state = ProjectState::fold(&s.f.log[..first_team_lead]).unwrap();
    let team_leads = [
        "Tech",
        "Product",
        "Marketing",
        "Ops",
        "Legal",
        "Sales",
        "Data",
    ]
    .map(|role| TeamLeadSpec {
        role: role.into(),
        charter: format!("{role}."),
        effort: EffortRange::FULL,
        budget: Money::from_dollars(1),
    })
    .to_vec();
    let after = s.folds(s.f.lead, &ToolCall::FormTeam { team_leads });
    let lead = after.agent(s.f.lead).unwrap().appearance;
    assert_eq!(lead, Appearance::default());
    let looks: Vec<Appearance> = after
        .children(s.f.lead)
        .into_iter()
        .map(|a| after.agent(a).unwrap().appearance)
        .collect();
    assert_eq!(looks.len(), 7);
    let outlines: std::collections::BTreeSet<_> = looks.iter().map(|l| l.outline).collect();
    assert_eq!(
        outlines.len(),
        7,
        "seven outlines besides the project lead's: {looks:?}"
    );
    assert!(
        looks
            .iter()
            .all(|l| l.hue == lead.hue && l.outline != lead.outline)
    );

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
fn only_the_lead_sets_effort_and_budgets_and_budgets_stay_inside_the_total() {
    let s = scene();
    let effort = ToolCall::SetEffort {
        agent: s.f.backend,
        range: EffortRange::FULL,
    };
    assert!(
        s.refused(s.f.tech, &effort)
            .contains("only the project lead calls `set_effort`")
    );
    assert!(s.call(s.f.lead, &effort).is_ok());
    let budget = |team_lead, dollars| ToolCall::SetBudget {
        team_lead,
        budget: Money::from_dollars(dollars),
    };
    assert!(
        s.refused(s.f.tech, &budget(s.f.tech, 1))
            .contains("only the project lead calls `set_budget`")
    );
    assert!(
        s.refused(s.f.lead, &budget(s.f.tech, 500))
            .contains("more than the project's total")
    );
    assert!(
        s.refused(s.f.lead, &budget(s.f.backend, 1))
            .contains("not a lead")
    );
    s.folds(s.f.lead, &budget(s.f.tech, 10));
}

#[test]
fn agents_message_their_manager_and_descendants_and_the_lead_posts_to_lead() {
    let s = scene();
    let to_lead = ToolCall::Post {
        to: x100_core::comment::PostTarget::Lead,
        text: "Hello".into(),
        attachments: vec![],
        in_reply_to: None,
        mentions: vec![],
        question: None,
    };
    assert!(
        s.refused(s.f.tech, &to_lead)
            .contains("only the project lead")
    );
    assert!(
        s.refused(s.f.research, &to_lead)
            .contains("only the project lead")
    );
    s.folds(s.f.lead, &to_lead);
    let message = |agent| ToolCall::Message {
        to: Recipient::Agent(agent),
        body: "Which framework?".into(),
        attachments: vec![],
        in_reply_to: None,
    };
    s.folds(s.f.lead, &message(s.f.backend));
    s.folds(s.f.backend, &message(s.f.tech));
    assert!(
        s.refused(s.f.tech, &message(s.f.product))
            .contains("immediate manager")
    );
}

#[test]
fn a_message_is_refused_to_another_branch_a_grandparent_or_oneself_and_a_reply_needs_a_part_in_it()
{
    let s = scene();
    let message = |agent, reply| ToolCall::Message {
        to: Recipient::Agent(agent),
        body: "Hello".into(),
        attachments: vec![],
        in_reply_to: reply,
    };
    for (from, to) in [
        (s.f.product, s.f.backend),
        (s.f.backend, s.f.product),
        (s.f.research, s.f.backend),
        (s.f.backend, s.f.lead),
        (s.f.backend, s.f.frontend),
        (s.f.tech, s.f.product),
        (s.f.tech, s.f.tech),
    ] {
        assert!(
            s.refused(from, &message(to, None))
                .contains("immediate manager"),
            "{from:?} to {to:?}"
        );
    }
    s.folds(s.f.lead, &message(s.f.backend, None));
    s.folds(s.f.backend, &message(s.f.tech, None));
    let reply = Some(s.f.lead_question);
    assert!(
        s.refused(s.f.backend, &message(s.f.tech, reply))
            .contains("cannot reply")
    );
    s.folds(s.f.tech, &message(s.f.lead, reply));
}

#[test]
fn managers_delegate_to_own_workers_and_non_managers_cannot_delegate() {
    let s = scene();
    let research = Delegatee::Child(s.f.research);
    assert!(
        s.refused(s.f.tech, &delegate(research, Effort::Low))
            .contains("not one of your workers")
    );
    let team_lead = s.refused(
        s.f.tech,
        &delegate(Delegatee::Child(s.f.product), Effort::Low),
    );
    assert!(
        team_lead.contains("comments on a task thread"),
        "{team_lead}"
    );
    assert!(
        s.refused(s.f.tech, &delegate(Delegatee::Child(s.f.tech), Effort::Low))
            .contains("itself")
    );
    assert!(
        s.refused(
            s.f.backend,
            &delegate(Delegatee::Child(s.f.migrations), Effort::Low)
        )
        .contains("only managers")
    );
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
        s.f.lead,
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

#[test]
fn the_lead_can_create_and_delegate_to_managers_and_non_managers() {
    let s = scene();
    let after = s.folds(s.f.lead, &delegate(Delegatee::Child(s.f.tech), Effort::Low));
    let opened = after
        .tasks()
        .find(|t| t.task.title == "A task")
        .expect("opened");
    assert_eq!(opened.state.assignment().unwrap().assignee, s.f.tech);

    let not_child = s.refused(
        s.f.lead,
        &delegate(Delegatee::Child(s.f.backend), Effort::Low),
    );
    assert!(not_child.contains("not one of your workers"), "{not_child}");

    let direct = Delegatee::NewWorker {
        role: "Optimizer".into(),
        charter: "Runs parallel strategies.".into(),
        effort: None,
        manager: false,
        max_concurrency: Some(3),
    };
    let after = s.folds(s.f.lead, &delegate(direct, Effort::Medium));
    let opt = after
        .agents()
        .find(|a| a.role == "Optimizer")
        .expect("created");
    assert_eq!(opt.max_concurrency, 3);
    assert_eq!(after.project().unwrap().team.parent(opt.id), Some(s.f.lead));
    assert!(!after.project().unwrap().team.is_manager(opt.id));

    let after = s.folds(
        s.f.lead,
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
    let first_team_lead = s_pre
        .f
        .log
        .iter()
        .position(|e| matches!(e.event, x100_core::event::ProjectEvent::AgentAdded(_)))
        .unwrap();
    s_pre.state = ProjectState::fold(&s_pre.f.log[..first_team_lead]).unwrap();
    let empty = s_pre.refused(s_pre.f.lead, &ToolCall::FormTeam { team_leads: vec![] });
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
        fresh: false,
    };
    let after = s.folds(s.f.tech, &raised(s.f.bug));
    assert!(matches!(
        after.task(s.f.bug).unwrap().state,
        TaskState::Pending(_)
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
        s.refused(s.f.lead, &job_to(s.f.backend))
            .contains("not one of your agents")
    );
    assert!(
        s.refused(s.f.tech, &job_to(s.f.tech))
            .contains("not one of your agents")
    );
    s.folds(s.f.lead, &job_to(s.f.tech));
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
        s.refused(s.f.lead, &cancel(s.f.smoke_job))
            .contains("not scheduled")
    );
    assert!(
        s.refused(s.f.lead, &cancel(JobId::from_u128(77)))
            .contains("no job")
    );
}

#[test]
fn only_the_delegator_reviews_and_only_a_reported_task() {
    let s = scene();
    let in_review = s
        .state
        .tasks()
        .find(|t| t.state.review() == Some(x100_core::task::ReviewState::Requested))
        .expect("a task in review");
    let review = |task| ToolCall::Review {
        task,
        verdict: Verdict::Accept,
    };
    assert!(
        s.refused(s.f.tech, &review(in_review.task.id))
            .contains("that you may see")
    );
    let early = s.call(s.f.tech, &review(s.f.api)).unwrap();
    assert!(early.events.is_empty() && early.merge.is_none());
    assert!(early.reply.unwrap().contains("changes requested"));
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
    assert_eq!(
        after.task(in_review.task.id).unwrap().state.review(),
        Some(x100_core::task::ReviewState::ChangesRequested(
            x100_core::task::ChangesBy::Reviewer
        )),
        "sent back, it stays In review"
    );
    let accept = s.call(delegator, &review(in_review.task.id)).unwrap();
    assert!(accept.merge.is_some_and(|m| m.by == delegator));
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
        coverage: Vec::new(),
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
        progress: Some(progress()),
        effort: None,
        spec_links: None,
        spec_ids: None,
    };
    assert!(s.refused(s.f.tech, &update).contains("not yours"));
    let wait = ToolCall::Wait {
        deadline: None,
        task: s.f.api,
        progress: progress(),
        observe: None,
    };
    assert!(s.refused(s.f.tech, &wait).contains("not yours"));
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
            .contains("only the project lead updates the specs")
    );
    assert!(
        s.refused(s.f.tech, &spec(SpecKind::Add))
            .contains("only the project lead updates the specs")
    );
    assert!(
        s.refused(s.f.backend, &spec(SpecKind::Prd))
            .contains("only the project lead updates the specs")
    );
    let after = s.folds(s.f.lead, &spec(SpecKind::Add));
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
            .any(|t| t.task.title == "Dark mode" && t.state == TaskState::Open)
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
    let nothing = s.call(s.f.frontend, &stop).unwrap();
    assert!(nothing.process.is_none() && nothing.events.is_empty());
    assert!(nothing.reply.unwrap().contains("nothing to stop"));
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

mod coverage;
mod evidence;
mod forgiving;
mod no_retired_title;
mod reflect;
mod reshape;
mod search;
mod skills;
mod spec_curation;
mod spec_refs;
mod tree;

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
            TaskState::Pending(a) | TaskState::InProgress(a) | TaskState::InReview(a, _, _) => {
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
        let report = || {
            (
                Actor::Agent(assignee),
                TaskEvent::Reported(Report {
                    outcome: Outcome::Completed,
                    summary: "Done.".into(),
                    shown: Shown::Nothing,
                    change: None,
                    coverage: Vec::new(),
                }),
            )
        };
        let events = match &rec.state {
            TaskState::Pending(_) => vec![(
                by_delegator,
                TaskEvent::Cancelled {
                    reason: "Not needed.".into(),
                },
            )],
            st if st.review().is_some_and(|r| r.workers_turn()) => {
                vec![report(), (by_delegator, discard)]
            }
            st if st.approved() => vec![(
                Actor::Daemon,
                TaskEvent::Merged {
                    commit: x100_core::git::CommitId("2".repeat(40)),
                },
            )],
            TaskState::InProgress(_) => vec![
                (
                    Actor::Agent(assignee),
                    TaskEvent::Reported(Report {
                        outcome: Outcome::Completed,
                        summary: "Done.".into(),
                        shown: Shown::Nothing,
                        change: None,
                        coverage: Vec::new(),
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

#[test]
fn a_completed_report_waits_for_the_work_delegated_under_it() {
    let mut s = scene();
    let (lead, epic) = (s.f.lead, s.f.brief);
    let report = |outcome| ToolCall::Report {
        task: epic,
        outcome,
        summary: "Launched.".into(),
        no_evidence: None,
        evidence: vec![],
        coverage: Vec::new(),
    };
    let refused = s.refused(lead, &report(AgentOutcome::Completed));
    let (site, copy) = (s.f.site, s.f.copy);
    let number = |t| s.state.task(t).unwrap().seq + 1;
    for words in [
        format!("task {epic} (Launch Fernleaf) still has work delegated under it that is not in"),
        format!(
            "- T-{:03} {site} (Build the site), in progress with {} (Tech): its report reaches \
             your inbox, so `wait` for it",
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
    s.call(lead, &report(failed)).expect("a failed report goes");

    all_in_below(&mut s, epic);
    s.state = s.folds(
        lead,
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
            .any(|t| t.task.title == "Dark mode" && matches!(t.state, TaskState::Open))
    );
    s.call(lead, &report(AgentOutcome::Completed))
        .expect("with the work under it in, the report goes");
}

#[test]
fn lead_can_resume_or_report_a_failed_builder_task_from_in_review() {
    use x100_core::event::ProjectEvent;
    use x100_core::evidence::Shown;
    use x100_core::party::Actor;
    use x100_core::signal::SignalKind;
    use x100_core::task::{Outcome, Report, TaskEvent, TaskFailure};

    let mut s = scene();
    let epic = s.f.brief;
    let lead = s.f.lead;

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
                    change: None,
                    coverage: Vec::new(),
                }),
            },
        })
        .expect("failed report folds");
    assert!(matches!(
        s.state.task(epic).unwrap().state,
        TaskState::InReview(_, _, _)
    ));
    assert!(!s.state.agent(lead).unwrap().open_tasks.contains(&epic));

    let sent_back_before = s
        .state
        .signals()
        .iter()
        .filter(|sig| sig.kind == SignalKind::SentBack)
        .count();

    let refusal = s.refused(
        lead,
        &ToolCall::UpdateTask {
            task: epic,
            progress: Some(progress()),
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

    let resumed = s.folds(lead, &ToolCall::StartTask { task: epic });
    assert_eq!(resumed.task(epic).unwrap().state.worked_by(), Some(lead));
    assert!(resumed.agent(lead).unwrap().open_tasks.contains(&epic));
    let sent_back_after_resume = resumed
        .signals()
        .iter()
        .filter(|sig| sig.kind == SignalKind::SentBack)
        .count();
    assert_eq!(sent_back_after_resume, sent_back_before);

    let report = ToolCall::Report {
        task: epic,
        outcome: AgentOutcome::Completed,
        summary: "All tests pass and the work is ready.".into(),
        no_evidence: None,
        evidence: vec![],
        coverage: Vec::new(),
    };
    let refused = s.refused(lead, &report);
    assert!(
        refused.contains("still has work delegated under it that is not in"),
        "{refused}"
    );
    let out = s.state.clone();
    all_in_below(&mut s, epic);
    let plan = s.call(lead, &report).expect("direct report allowed");
    assert_eq!(plan.merge.as_ref().map(|m| m.builders), Some(true));
    let after = s.folds(lead, &report);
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

    let child_in_review = s
        .state
        .tasks()
        .find(|t| {
            matches!(
                &t.state,
                TaskState::InReview(a, _, x100_core::task::ReviewState::Requested)
                    if a.delegator != x100_core::party::Party::Builder
            )
        })
        .expect("a child task in review");
    let child_id = child_in_review.task.id;
    let child_assignee = child_in_review.state.assignment().unwrap().assignee;
    assert!(
        s.refused(lead, &ToolCall::StartTask { task: child_id })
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
                coverage: Vec::new(),
            }
        )
        .contains("stands for this round")
    );
}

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
            lease: None,
            action: s.action(),
            now: s.clock.now(),
            settings: &s.settings,
            clock: &s.clock,
            dice: &s.dice,
            file_stored: false,
            homebox: None,
            unmerged: false,
            pages: &s.pages,
            found: None,
            file_read: None,
            merge_request: None,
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
        fresh: false,
    };
    let list = vec![on(opus(), Effort::High), on(gpt(), Effort::Medium)];
    let plan = call_with_daemon(s.f.tech, &with(list.clone())).expect("an allowed list");
    let opened = plan.events.iter().find_map(|(_, e)| match e {
        x100_core::event::ProjectEvent::TaskOpened {
            opening: x100_core::task::Opening::Delegated(a),
            ..
        } => Some(a.models.clone()),
        _ => None,
    });
    assert_eq!(opened, Some(list.clone()));

    let unknown = ModelChoice {
        harness: None,
        model: ModelName("nonexistent-model".into()),
        effort: Effort::High,
    };
    let refused = call_with_daemon(s.f.tech, &with(vec![unknown])).unwrap_err();
    assert!(refused.contains("no allowed harness offers"), "{refused}");
    assert!(refused.contains("gpt-codex"), "{refused}");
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

    let write_doc = ToolCall::WriteSpecDoc {
        id: None,
        title: "Architecture".into(),
        description: "Core architecture specs".into(),
        status: SpecStatus::Draft,
    };
    let err = s.refused(s.f.tech, &write_doc);
    assert!(err.contains("only the project lead"), "{err}");
    let err = s.refused(s.f.backend, &write_doc);
    assert!(err.contains("only the project lead"), "{err}");

    s.state = s.folds(s.f.lead, &write_doc);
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
    s.state = s.folds(s.f.lead, &upsert_a);
    s.state = s.folds(s.f.lead, &upsert_b);
    let specs = s.state.specs_in_doc(doc_id);
    assert_eq!(specs.len(), 2);
    let (spec_a, spec_b) = (specs[0].spec.id, specs[1].spec.id);

    let reorder = ToolCall::ReorderSpecs {
        doc: doc_id,
        order: vec![spec_b, spec_a],
    };
    assert!(
        s.refused(s.f.tech, &reorder)
            .contains("only the project lead")
    );
    s.state = s.folds(s.f.lead, &reorder);
    let reordered: Vec<_> = s
        .state
        .specs_in_doc(doc_id)
        .into_iter()
        .map(|r| r.spec.id)
        .collect();
    assert_eq!(reordered, vec![spec_b, spec_a]);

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

    let comment_plan = s
        .call(
            s.f.backend,
            &ToolCall::Post {
                to: x100_core::comment::PostTarget::Spec(spec_a),
                text: "@Tech should we compress snapshots?".into(),
                attachments: vec![],
                in_reply_to: None,
                mentions: vec![],
                question: None,
            },
        )
        .expect("worker can post on spec");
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
        delivered.contains(&s.f.lead),
        "Project lead alerted on spec comment"
    );
    assert!(
        delivered.contains(&s.f.tech),
        "@Tech alerted on spec comment"
    );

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

    let mut daemon = DaemonState::default();
    let now = s.clock.now();
    for (seq, cred) in [
        Credential {
            reference: CredentialRef::from_u128(1),
            name: "Global OpenAI".into(),
            vault: VaultScope::Global,
            scope: CredentialScope {
                hosts: ["api.openai.com".into()].into(),
                commands: Default::default(),
                projects: Projects::All,
            },
        },
        Credential {
            reference: CredentialRef::from_u128(2),
            name: "Project A Stripe".into(),
            vault: VaultScope::Project(project_a),
            scope: CredentialScope {
                hosts: ["api.stripe.com".into()].into(),
                commands: Default::default(),
                projects: Projects::Only([project_a].into()),
            },
        },
        Credential {
            reference: CredentialRef::from_u128(3),
            name: "Project B Secret".into(),
            vault: VaultScope::Project(project_b),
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
        lease: None,
        action: s.action(),
        now,
        settings: &s.settings,
        clock: &s.clock,
        dice: &s.dice,
        file_stored: false,
        homebox: None,
        unmerged: false,
        pages: &[],
        found: None,
        file_read: None,
        merge_request: None,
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

    let del_spec = ToolCall::DeleteSpec { spec: spec_a };
    assert!(
        s.refused(s.f.tech, &del_spec)
            .contains("only the project lead")
    );
    s.state = s.folds(s.f.lead, &del_spec);
    assert_eq!(s.state.specs_in_doc(doc_id).len(), 1);
    let del_doc = ToolCall::DeleteSpecDoc { doc: doc_id };
    assert!(
        s.refused(s.f.tech, &del_doc)
            .contains("only the project lead")
    );
    s.state = s.folds(s.f.lead, &del_doc);
    assert!(s.state.spec_doc(doc_id).is_none());
}

#[test]
fn post_never_interrupts_or_changes_task_state() {
    let s = scene();
    let post = ToolCall::Post {
        to: x100_core::comment::PostTarget::Task(s.f.api),
        text: "Check the edge case.".into(),
        attachments: vec![],
        in_reply_to: None,
        mentions: vec![],
        question: None,
    };
    let plan = s
        .call(s.f.tech, &post)
        .expect("Tech posts on Backend's task");
    assert_eq!(plan.interrupt, None);
    assert!(
        plan.events
            .iter()
            .all(|(_, e)| !matches!(e, x100_core::event::ProjectEvent::Task { .. }))
    );
    assert_eq!(s.call(s.f.product, &post).unwrap().interrupt, None);
}

#[test]
fn every_delegator_above_a_hand_on_waits_for_the_report_that_comes_to_it() {
    let mut s = scene();
    let merging: Vec<TaskId> = s
        .state
        .tasks()
        .filter(|t| {
            matches!(
                t.state,
                TaskState::InReview(_, _, x100_core::task::ReviewState::Approved)
            )
        })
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
        s.state.apply(&landed).unwrap();
    }
    let (lead, tech) = (s.f.lead, s.f.tech);
    let epic = s
        .state
        .current_task(lead)
        .expect("the project lead holds a task")
        .task
        .id;
    let story = ToolCall::Delegate {
        to: Delegatee::Child(tech),
        task: under(epic, "Ship the waiting story"),
        effort: Effort::High,
        priority: Default::default(),
        models: vec![],
        size: None,
        fresh: false,
    };
    s.state = s.settles(lead, &story);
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
        deadline: None,
        task,
        progress: note(text),
        observe: None,
    };
    let hand_on = |to| ToolCall::Delegate {
        to,
        task: Delegated::Held(story),
        effort: Effort::High,
        priority: Default::default(),
        models: vec![],
        size: None,
        fresh: false,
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
        coverage: Vec::new(),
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
    let told = |state: &ProjectState, agent| {
        state
            .agent(agent)
            .unwrap()
            .items
            .values()
            .filter(|i| **i == x100_core::inbox::InboxItem::Report { task: story })
            .count()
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

    s.state = s.settles(tech, &hand_on(hire("Story platform", true)));
    let backend = named(&s.state, "Story platform");
    s.state = s.settles(lead, &wait(epic, "Waiting on Tech's story."));
    s.state = s.settles(backend, &hand_on(hire("Story migrations", false)));
    let migrations = named(&s.state, "Story migrations");
    s.state = s.settles(tech, &wait(story, "Tech: waiting on Backend."));
    s.state = s.settles(backend, &wait(story, "Backend: waiting on Migrations."));
    assert_eq!(
        (
            told(&s.state, lead),
            told(&s.state, tech),
            told(&s.state, backend)
        ),
        (0, 0, 0)
    );

    s.state = s.settles(
        migrations,
        &ToolCall::UpdateTask {
            task: story,
            progress: Some(Progress {
                note: "Migrations: half done.".into(),
                done: Some(Percent::new(50).unwrap()),
            }),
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

    s.state = s.settles(migrations, &report);
    assert_eq!(told(&s.state, backend), 1, "the report came to Backend");
    assert_eq!((told(&s.state, tech), told(&s.state, lead)), (0, 0));
    s.state = s.settles(backend, &send_back());
    assert_eq!((told(&s.state, tech), told(&s.state, lead)), (0, 0));
    s.state = s.settles(migrations, &report);
    s.state = s.settles(backend, &review(Verdict::Accept));
    assert!(matches!(
        s.state.task(story).unwrap().state,
        TaskState::Done(..)
    ));
    assert_eq!(assignee(&s.state), migrations, "done as Migrations' work");
    assert_eq!((told(&s.state, tech), told(&s.state, lead)), (0, 0));
}

#[test]
fn a_task_delegated_is_pending_and_its_delegator_told_its_place() {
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
        fresh: false,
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
        "assigning delivers nothing: x100 starts the worker on it"
    );
    let reply: serde_json::Value = serde_json::from_str(plan.reply.as_deref().unwrap()).unwrap();
    assert_eq!(reply["pending"], 1, "{reply}");
    assert_eq!(reply["agent"], serde_json::json!(backend));
    assert!(
        reply["note"]
            .as_str()
            .unwrap()
            .contains("(0 of 1 in progress, 1 of 3 in review)"),
        "{reply}"
    );
    s.state = s.settles(tech, &give("Paginate", Priority::Normal));
    s.state = s.settles(tech, &give("Rate limit", Priority::Later));
    let urgent = s
        .call(tech, &give("Fix the outage", Priority::Urgent))
        .expect("delegated");
    let reply: serde_json::Value = serde_json::from_str(urgent.reply.as_deref().unwrap()).unwrap();
    assert_eq!(reply["pending"], 1, "urgent goes to the head: {reply}");
    let normal = s
        .call(tech, &give("Cache", Priority::Normal))
        .expect("delegated");
    let reply: serde_json::Value = serde_json::from_str(normal.reply.as_deref().unwrap()).unwrap();
    assert_eq!(
        reply["pending"], 2,
        "after Paginate, before Rate limit: {reply}"
    );
    let site = s.f.site;
    s.state = s.settles(
        tech,
        &ToolCall::Wait {
            deadline: None,
            task: site,
            progress: progress(),
            observe: None,
        },
    );
    assert!(
        s.state.agent(tech).unwrap().waits.len() == 1,
        "a queued task's report is still to come"
    );
}

#[test]
fn a_hand_on_that_names_the_size_the_task_has_is_accepted_and_another_is_refused() {
    use x100_core::event::ProjectEvent;
    use x100_core::size::Size;
    use x100_core::task::TaskEvent;

    let mut s = scene();
    let (lead, tech) = (s.f.lead, s.f.tech);
    let epic = s.state.current_task(lead).unwrap().task.id;
    let two = Size::new(2).unwrap();
    s.state = s.settles(
        lead,
        &ToolCall::Delegate {
            to: Delegatee::Child(tech),
            task: under(epic, "Sized story"),
            effort: Effort::High,
            priority: Default::default(),
            models: vec![],
            size: Some(two),
            fresh: false,
        },
    );
    let story = s
        .state
        .tasks()
        .find(|t| t.task.title == "Sized story")
        .unwrap()
        .task
        .id;
    assert_eq!(s.state.task(story).unwrap().size, Some(two));
    let hand_on = |size| ToolCall::Delegate {
        to: Delegatee::NewWorker {
            role: "Story worker".into(),
            charter: "Does the story.".into(),
            effort: None,
            manager: false,
            max_concurrency: None,
        },
        task: Delegated::Held(story),
        effort: Effort::High,
        priority: Default::default(),
        models: vec![],
        size: Some(size),
        fresh: false,
    };
    let refused = s.refused(tech, &hand_on(Size::new(3).unwrap()));
    assert!(
        refused.contains("already has size 2 (Simple) from its delegator"),
        "{refused}"
    );
    let plan = s
        .call(tech, &hand_on(two))
        .expect("the same size is accepted");
    assert!(
        !plan.events.iter().any(|(_, e)| matches!(
            e,
            ProjectEvent::Task {
                event: TaskEvent::SizeSet { .. },
                ..
            }
        )),
        "nothing is recorded for a size that does not change"
    );
    let after = s.settles(tech, &hand_on(two));
    assert_eq!(after.task(story).unwrap().size, Some(two));
    assert_ne!(
        after
            .task(story)
            .unwrap()
            .state
            .assignment()
            .unwrap()
            .assignee,
        tech,
        "handed on"
    );
}

#[test]
fn post_covers_every_target_and_enforces_lead_and_question_rules() {
    use x100_core::comment::{PostTarget, Target};
    use x100_core::event::ProjectEvent;
    use x100_core::message::{Choice, Question};
    use x100_core::spec::SpecStatus;

    let mut s = scene();
    let question = Question {
        header: "Palette".into(),
        options: vec![
            Choice {
                label: "Forest".into(),
                description: "Green tones".into(),
                recommended: true,
            },
            Choice {
                label: "Ocean".into(),
                description: "Blue tones".into(),
                recommended: false,
            },
        ],
    };

    let lead_card = ToolCall::Post {
        to: PostTarget::Lead,
        text: "Which palette?".into(),
        attachments: vec![s.f.sketch],
        in_reply_to: None,
        mentions: vec![],
        question: Some(question.clone()),
    };
    let lead_plan = s
        .call(s.f.lead, &lead_card)
        .expect("lead posts question card");
    assert!(lead_plan.events.iter().any(|(_, e)| matches!(
        e,
        ProjectEvent::MessageSent(m)
            if m.route == x100_core::message::Route::LeadToBuilder
                && m.question.as_ref() == Some(&question)
                && m.attachments == vec![s.f.sketch]
    )));
    assert!(
        s.refused(s.f.tech, &lead_card)
            .contains("only the project lead")
    );
    assert!(
        s.refused(
            s.f.lead,
            &ToolCall::Post {
                to: PostTarget::Lead,
                text: "Hi".into(),
                attachments: vec![],
                in_reply_to: None,
                mentions: vec![s.f.tech],
                question: None,
            },
        )
        .contains("mentions")
    );
    assert!(
        s.refused(
            s.f.lead,
            &ToolCall::Post {
                to: PostTarget::Task(s.f.api),
                text: "Pick".into(),
                attachments: vec![],
                in_reply_to: None,
                mentions: vec![],
                question: Some(question),
            },
        )
        .contains("lead")
    );

    let on_task = s
        .call(
            s.f.backend,
            &ToolCall::Post {
                to: PostTarget::Task(s.f.api),
                text: "API note".into(),
                attachments: vec![s.f.sketch],
                in_reply_to: None,
                mentions: vec![],
                question: None,
            },
        )
        .expect("task post");
    assert!(on_task.events.iter().any(|(_, e)| matches!(
        e,
        ProjectEvent::Commented(c)
            if c.on == Target::Task(s.f.api) && c.attachments == vec![s.f.sketch]
    )));

    let evidence_file_id = x100_core::id::FileId::from_u128(0xe7_0001);
    let evidence_task = s.f.api;
    let next_seq = x100_core::event::Seq(s.state.seq().map_or(1, |q| q.0 + 1));
    s.state
        .apply(&x100_core::event::Envelope {
            seq: next_seq,
            at: s.clock.now(),
            by: x100_core::party::Actor::Daemon,
            event: ProjectEvent::FileAdded(x100_core::file::FileRef {
                id: evidence_file_id,
                name: "demo.gif".into(),
                media_type: "image/gif".into(),
                size: 128,
                hash: x100_core::file::ContentHash("sha256:aa".into()),
                added_by: x100_core::party::Party::Agent(s.f.backend),
                attached_to: None,
                evidence: Some(x100_core::evidence::Evidence {
                    task: evidence_task,
                    of: "http://127.0.0.1:3000".into(),
                    steps: vec![],
                }),
            }),
        })
        .unwrap();
    let on_file = s
        .call(
            s.f.backend,
            &ToolCall::Post {
                to: PostTarget::File(evidence_file_id),
                text: "File note".into(),
                attachments: vec![],
                in_reply_to: None,
                mentions: vec![],
                question: None,
            },
        )
        .expect("evidence file post");
    assert!(on_file.events.iter().any(|(_, e)| matches!(
        e,
        ProjectEvent::Commented(c) if c.on == Target::Task(evidence_task)
    )));
    assert!(
        s.refused(
            s.f.backend,
            &ToolCall::Post {
                to: PostTarget::File(s.f.sketch),
                text: "Standalone file".into(),
                attachments: vec![],
                in_reply_to: None,
                mentions: vec![],
                question: None,
            },
        )
        .contains("not standalone files")
    );

    s.state = s.folds(
        s.f.lead,
        &ToolCall::WriteSpec {
            spec: SpecKind::Brd,
            status: SpecStatus::Draft,
            body: "# BRD\n- BRD-1 Waitlist\n".into(),
        },
    );
    let on_spec_item = s
        .call(
            s.f.tech,
            &ToolCall::Post {
                to: PostTarget::SpecItem {
                    spec: SpecKind::Brd,
                    item: "BRD-1".into(),
                },
                text: "Spec item note".into(),
                attachments: vec![],
                in_reply_to: None,
                mentions: vec![],
                question: None,
            },
        )
        .expect("spec_item post");
    assert!(on_spec_item.events.iter().any(|(_, e)| matches!(
        e,
        ProjectEvent::Commented(c)
            if c.on == Target::SpecItem { spec: SpecKind::Brd, item: "BRD-1".into() }
    )));

    s.state = s.folds(
        s.f.lead,
        &ToolCall::WriteSpecDoc {
            id: None,
            title: "Design".into(),
            description: String::new(),
            status: SpecStatus::Draft,
        },
    );
    let doc = s
        .state
        .spec_docs()
        .find(|d| d.doc.title == "Design")
        .unwrap()
        .doc
        .id;
    s.state = s.folds(
        s.f.lead,
        &ToolCall::UpsertSpec {
            id: None,
            doc,
            category: "Core".into(),
            subcategory: None,
            code: Some("D-1".into()),
            title: "Rule".into(),
            body: "Keep it simple.".into(),
            status: SpecStatus::Draft,
            order: None,
        },
    );
    let spec_id = s.state.specs_in_doc(doc)[0].spec.id;
    let on_spec = s
        .call(
            s.f.tech,
            &ToolCall::Post {
                to: PostTarget::Spec(spec_id),
                text: "Spec note".into(),
                attachments: vec![],
                in_reply_to: None,
                mentions: vec![],
                question: None,
            },
        )
        .expect("spec post");
    assert!(on_spec.events.iter().any(|(_, e)| matches!(
        e,
        ProjectEvent::Commented(c) if c.on == Target::Spec(spec_id)
    )));
}

#[test]
fn text_only_update_task_posts_without_changing_task_state() {
    use x100_core::event::ProjectEvent;
    use x100_core::task::TaskEvent;
    let s = scene();
    let plan = s
        .call(
            s.f.backend,
            &ToolCall::UpdateTask {
                task: s.f.api,
                progress: Some(Progress {
                    note: "Just checking the migration script.".into(),
                    done: None,
                }),
                effort: None,
                spec_links: None,
                spec_ids: None,
            },
        )
        .expect("text-only progress becomes a task post");
    assert!(plan.events.iter().any(|(_, e)| matches!(
        e,
        ProjectEvent::Commented(c)
            if c.on == x100_core::comment::Target::Task(s.f.api)
                && c.body == "Just checking the migration script."
    )));
    assert!(plan.events.iter().all(|(_, e)| !matches!(
        e,
        ProjectEvent::Task {
            event: TaskEvent::ProgressNoted(_),
            ..
        }
    )));
}
