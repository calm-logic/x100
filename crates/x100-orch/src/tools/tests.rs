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
            agent,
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
        let plan = self.call(agent, call).expect("allowed");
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
        for (by, event) in head.into_iter().chain(plan.events).chain(landed) {
            seq += 1;
            let e = Envelope {
                seq: Seq(seq),
                at: self.clock.now(),
                by,
                event,
            };
            state.apply(&e).expect("the call's events fold");
        }
        state
    }
}

fn new_task(title: &str) -> Delegated {
    Delegated::New {
        title: title.into(),
        ask: "Do it.".into(),
        attachments: vec![],
        parent: None,
    }
}

fn delegate(to: Delegatee, effort: Effort) -> ToolCall {
    ToolCall::Delegate {
        to,
        task: new_task("A task"),
        effort,
        priority: Default::default(),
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
fn only_the_ceo_messages_the_builder() {
    let s = scene();
    let to_builder = ToolCall::Message {
        to: Recipient::Builder,
        body: "Hello".into(),
        attachments: vec![],
        in_reply_to: None,
    };
    assert!(
        s.refused(s.f.tech, &to_builder)
            .contains("only the chief messages the builder")
    );
    assert!(
        s.refused(s.f.research, &to_builder)
            .contains("only the chief")
    );
    s.folds(s.f.ceo, &to_builder);
    // Leads message each other directly.
    let lead_to_lead = ToolCall::Message {
        to: Recipient::Agent(s.f.product),
        body: "Which framework?".into(),
        attachments: vec![],
        in_reply_to: None,
    };
    let after = s.folds(s.f.tech, &lead_to_lead);
    assert!(!after.agent(s.f.product).unwrap().inbox.is_empty());
}

#[test]
fn an_agent_delegates_only_to_its_own_agents_or_a_new_worker() {
    let s = scene();
    let research = Delegatee::Child(s.f.research);
    assert!(
        s.refused(s.f.tech, &delegate(research, Effort::Low))
            .contains("not one of your agents")
    );
    let lead = s.refused(
        s.f.tech,
        &delegate(Delegatee::Child(s.f.product), Effort::Low),
    );
    assert!(lead.contains("by message"), "{lead}");
    assert!(
        s.refused(s.f.tech, &delegate(Delegatee::Child(s.f.tech), Effort::Low))
            .contains("itself")
    );
    // Down the tree, the task's effort is clamped into the assignee's range.
    let after = s.folds(
        s.f.backend,
        &delegate(Delegatee::Child(s.f.migrations), Effort::Max),
    );
    let opened = after
        .tasks()
        .find(|t| t.task.title == "A task")
        .expect("opened");
    let range = after
        .project()
        .unwrap()
        .team
        .effort(s.f.migrations)
        .unwrap();
    assert_eq!(opened.state.assignment().unwrap().effort, range.max());
    // A new worker is started under the delegator, with the delegator's range.
    let worker = |effort| Delegatee::NewWorker {
        role: "QA".into(),
        charter: "Test it.".into(),
        effort,
    };
    let after = s.folds(s.f.backend, &delegate(worker(None), Effort::Low));
    let qa = after.agents().find(|a| a.role == "QA").expect("started").id;
    assert_eq!(after.project().unwrap().team.parent(qa), Some(s.f.backend));
    let ranged = s.refused(
        s.f.backend,
        &delegate(worker(Some(EffortRange::FULL)), Effort::Low),
    );
    assert!(ranged.contains("leave `effort` out"), "{ranged}");
}

/// The chief hands work to its leads alone: a new worker or a lead's worker is refused, with the
/// leads it could hand the work to named, and a chief with no lead yet is told to form one.
#[test]
fn the_chief_delegates_only_to_its_leads() {
    let s = scene();
    for to in [
        Delegatee::NewWorker {
            role: "QA".into(),
            charter: "Test it.".into(),
            effort: None,
        },
        Delegatee::Child(s.f.backend),
    ] {
        let refused = s.refused(s.f.ceo, &delegate(to, Effort::Low));
        assert!(
            refused.contains("you hand work only to your leads"),
            "{refused}"
        );
        assert!(
            refused.contains(&format!("Tech ({})", s.f.tech)),
            "{refused}"
        );
    }
    let after = s.folds(s.f.ceo, &delegate(Delegatee::Child(s.f.tech), Effort::Low));
    let opened = after
        .tasks()
        .find(|t| t.task.title == "A task")
        .expect("opened");
    assert_eq!(opened.state.assignment().unwrap().assignee, s.f.tech);

    let mut s = scene();
    let first_lead =
        s.f.log
            .iter()
            .position(|e| matches!(e.event, x100_core::event::ProjectEvent::AgentAdded(_)))
            .unwrap();
    s.state = ProjectState::fold(&s.f.log[..first_lead]).unwrap();
    let worker = Delegatee::NewWorker {
        role: "Page".into(),
        charter: "Writes the page.".into(),
        effort: None,
    };
    let refused = s.refused(s.f.ceo, &delegate(worker, Effort::Low));
    assert!(
        refused.contains("You have no lead yet: form one with `form_team`"),
        "{refused}"
    );
    let empty = s.refused(s.f.ceo, &ToolCall::FormTeam { leads: vec![] });
    assert!(empty.contains("at least one lead"), "{empty}");
    assert!(!empty.contains("start workers"), "{empty}");
}

#[test]
fn a_raised_task_is_delegated_only_while_nobody_holds_it() {
    let s = scene();
    let raised = |task| ToolCall::Delegate {
        to: Delegatee::Child(s.f.frontend),
        task: Delegated::Raised(task),
        effort: Effort::Low,
        priority: Default::default(),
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
            .contains("only the chief writes the BRD")
    );
    assert!(
        s.refused(s.f.backend, &spec(SpecKind::Prd))
            .contains("the chief or a lead")
    );
    let after = s.folds(s.f.tech, &spec(SpecKind::Add));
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
    };
    let ghost = x100_core::id::FileId::from_u128(404);
    assert!(
        s.refused(s.f.research, &raise(vec![ghost]))
            .contains("no file")
    );
    let after = s.folds(s.f.research, &raise(vec![s.f.sketch]));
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
