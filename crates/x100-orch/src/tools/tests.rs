use std::time::Duration;

use x100_core::effort::{Effort, EffortRange};
use x100_core::event::{Envelope, ProjectEvent, Seq};
use x100_core::file::ContentHash;
use x100_core::fold::ProjectState;
use x100_core::id::{AgentId, JobId, RunId, TaskId};
use x100_core::job::{Interval, Schedule};
use x100_core::money::Percent;
use x100_core::process::ProcessName;
use x100_core::settings::DaemonSettings;
use x100_core::spec::SpecLink;
use x100_core::task::{Progress, TaskState, Verdict};
use x100_core::testing::{Fernleaf, fernleaf};
use x100_core::time::{Clock, FakeClock};
use x100_core::tool::{AgentOutcome, Delegated, JobRequest, Recipient, TaskOp, ToolCall};

use super::{Ctx, Plan, plan};

struct Scene {
    f: Fernleaf,
    lease: Option<x100_core::run::Lease>,
    state: ProjectState,
    clock: FakeClock,
    settings: DaemonSettings,
    pages: Vec<String>,
    texts: Option<Result<crate::specs::Texts, String>>,
}

fn scene() -> Scene {
    let f = fernleaf();
    let state = ProjectState::fold(&f.log).expect("the scenario folds");
    let at = f.log.last().unwrap().at;
    Scene {
        f,
        lease: None,
        state,
        clock: FakeClock::new(at),
        settings: DaemonSettings::default(),
        pages: Vec::new(),
        texts: None,
    }
}

fn minted(state: &ProjectState, name: &str) -> AgentId {
    state
        .agents()
        .filter(|a| a.name == name)
        .max_by_key(|a| a.joined)
        .unwrap_or_else(|| panic!("no agent named {name}"))
        .id
}

fn link(text: &str) -> SpecLink {
    SpecLink::parse(text).expect("a link")
}

fn launch_covered() -> x100_core::task::Covered {
    x100_core::task::Covered {
        requirement: "The launch".into(),
        spec: Some("specs/brief.md#launch".into()),
        met: true,
        how: "Opened the page.".into(),
        evidence: vec![],
        ran: None,
    }
}

impl Scene {
    fn ctx(&self, agent: AgentId) -> Ctx<'_> {
        Ctx {
            project_id: None,
            agent,
            lease: self.lease,
            action: self.action(),
            now: self.clock.now(),
            settings: &self.settings,
            clock: &self.clock,
            file_stored: false,
            homebox: None,
            unmerged: false,
            pages: &self.pages,
            found: None,
            file_read: None,
            merge_request: None,
            spec_texts: self.texts.as_ref(),
            daemon: None,
            installed: None,
            suppress_comment_wake: false,
        }
    }

    fn call(&self, agent: AgentId, call: &ToolCall) -> Result<Plan, String> {
        plan(&self.state, &self.ctx(agent), call)
    }

    fn on(&self, state: ProjectState) -> Scene {
        Scene {
            state,
            lease: None,
            f: fernleaf(),
            clock: self.clock.clone(),
            settings: DaemonSettings::default(),
            pages: Vec::new(),
            texts: None,
        }
    }

    fn with_spec(&mut self, path: &str, text: &str) {
        let texts = self
            .texts
            .get_or_insert_with(|| Ok(crate::specs::Texts::default()));
        let texts = texts.as_mut().expect("the scene reads its specs");
        texts.files.insert(path.into(), [None, Some(text.into())]);
        if let Some(file) = crate::specs::SpecFile::of(path, text)
            && !texts.on_record.iter().any(|f| f.path == path)
        {
            texts.on_record.push(file);
        }
    }

    fn as_reviewer(&self, task: TaskId) -> (Scene, AgentId) {
        let run = self
            .state
            .runs()
            .find(|r| {
                r.is_open()
                    && r.run.purpose == x100_core::run::RunPurpose::Review
                    && r.run.task == Some(task)
            })
            .expect("x100 opened a Review run for the task's report")
            .run
            .clone();
        let lease = x100_core::run::Lease::first(run.id);
        let why = x100_core::run::LeaseStart::NewTask { task };
        let grant = x100_core::testing::grant(x100_core::testing::opus(), Effort::High, why);
        let granted = ProjectEvent::Run {
            run: run.id,
            event: x100_core::run::RunEvent::LeaseGranted {
                generation: lease.generation,
                grant,
            },
        };
        let mut state = self.state.clone();
        let mut seq = state.seq().unwrap().0;
        self.append(
            &mut state,
            &mut seq,
            vec![(x100_core::party::Actor::Daemon, granted)],
            false,
        );
        let mut scene = self.on(state);
        scene.lease = Some(lease);
        (scene, run.agent)
    }

    fn reviews(&self, task: TaskId, verdict: Verdict) -> ProjectState {
        let (scene, reviewer) = self.as_reviewer(task);
        scene.folds(reviewer, &ToolCall::Review { task, verdict })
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
        let landed = plan.merge.and_then(|m| m.task).map(|task| {
            (
                x100_core::party::Actor::Daemon,
                x100_core::event::ProjectEvent::Task {
                    task,
                    event: x100_core::task::TaskEvent::Merged {
                        commit: x100_core::git::CommitId("0".repeat(40)),
                    },
                },
            )
        });
        let batch: Vec<_> = head.into_iter().chain(plan.events).chain(landed).collect();
        self.append(&mut state, &mut seq, batch, settle);
        state
    }

    fn accepted(&self, task: TaskId) -> ProjectState {
        let mut state = self.state.clone();
        let mut seq = state.seq().unwrap().0;
        let event = x100_core::task::TaskEvent::Started;
        let started = ProjectEvent::Task { task, event };
        let batch = vec![(x100_core::party::Actor::Daemon, started)];
        self.append(&mut state, &mut seq, batch, false);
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

#[test]
fn every_schema_pattern_is_one_go_harnesses_accept() {
    fn patterns(value: &serde_json::Value, found: &mut Vec<String>) {
        match value {
            serde_json::Value::Object(map) => {
                if let Some(serde_json::Value::String(p)) = map.get("pattern") {
                    found.push(p.clone());
                }
                map.values().for_each(|v| patterns(v, found));
            }
            serde_json::Value::Array(items) => items.iter().for_each(|v| patterns(v, found)),
            _ => {}
        }
    }
    for tool in crate::tools::Tool::ALL {
        let mut found = Vec::new();
        patterns(&crate::tools::schema::schema(tool), &mut found);
        for pattern in found {
            assert!(
                !pattern.contains("\\u") && !pattern.contains("\\p"),
                "{}: {pattern}",
                tool.name()
            );
        }
    }
}

fn new_task(title: &str) -> Delegated {
    Delegated::New {
        title: title.into(),
        ask: "Do it.".into(),
        attachments: vec![],
        parent: None,
        specs: vec![],
        codebases: vec![],
    }
}

fn under(parent: TaskId, title: &str) -> Delegated {
    match new_task(title) {
        Delegated::New {
            title,
            ask,
            attachments,
            specs,
            codebases,
            ..
        } => Delegated::New {
            title,
            ask,
            attachments,
            parent: Some(parent),
            specs,
            codebases,
        },
        other => other,
    }
}

fn delegate(effort: Effort) -> ToolCall {
    named(None, "A task", effort)
}

fn named(name: Option<&str>, title: &str, effort: Effort) -> ToolCall {
    ToolCall::Delegate {
        reuse: None,
        name: name.map(Into::into),
        task: new_task(title),
        effort,
        priority: Default::default(),
        image_generation: false,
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

fn narrowed(s: &mut Scene, range: EffortRange) {
    let mut seq = s.state.seq().unwrap().0;
    let mut state = s.state.clone();
    s.append(
        &mut state,
        &mut seq,
        vec![(
            x100_core::party::Actor::Builder,
            ProjectEvent::SettingChanged(x100_core::project::SettingChange::Effort(range)),
        )],
        false,
    );
    s.state = state;
}

#[test]
fn a_delegate_mints_a_fresh_agent_and_opens_its_run_with_the_task_in_one_commit() {
    let mut s = scene();
    let range = EffortRange::new(Effort::Low, Effort::Medium).unwrap();
    narrowed(&mut s, range);
    s.lease = Some(s.f.backend_lease);
    let call = named(Some("Docs"), "Write the API docs", Effort::Max);
    let plan = s.call(s.f.backend, &call).expect("a delegate");
    let events: Vec<ProjectEvent> = plan.events.iter().map(|(_, e)| e.clone()).collect();
    let added = events
        .iter()
        .find_map(|e| match e {
            ProjectEvent::AgentAdded(a) => Some(a.clone()),
            _ => None,
        })
        .expect("an agent is minted");
    assert_eq!(added.name, "Docs");
    let (task, assignment) = events
        .iter()
        .find_map(|e| match e {
            ProjectEvent::TaskOpened {
                task,
                opening: x100_core::task::Opening::Delegated(a),
            } => Some((task.id, a.clone())),
            _ => None,
        })
        .expect("the task opens");
    assert_eq!(assignment.assignee, added.id);
    assert_eq!(
        assignment.effort,
        Effort::Medium,
        "clamped into the project's range"
    );
    let run = events
        .iter()
        .find_map(|e| match e {
            ProjectEvent::RunOpened(r) => Some(r.clone()),
            _ => None,
        })
        .expect("the run opens in the same commit");
    assert_eq!(run.agent, added.id);
    assert_eq!(run.task, Some(task));
    assert_eq!(run.purpose, x100_core::run::RunPurpose::Work);
    assert_eq!(run.parent, Some(s.f.backend_lease.run));
    let reply: serde_json::Value = serde_json::from_str(&super::reply(&call, &events)).unwrap();
    assert_eq!(reply["run"], serde_json::json!(run.id));
    assert_eq!(reply["agent"], serde_json::json!(added.id));
    assert_eq!(reply["task"], serde_json::json!(task));

    let after = s.folds(s.f.backend, &call);
    let docs = minted(&after, "Docs");
    assert_eq!(after.parent_of(docs), Some(s.f.backend));
    assert!(after.descends_from(docs, s.f.tech));
    let opened = after.latest_run(docs).expect("its run");
    assert!(opened.is_open());
    assert_eq!(opened.run.parent, Some(s.f.backend_lease.run));

    let unnamed = s.folds(s.f.backend, &delegate(Effort::Low));
    assert_eq!(
        unnamed.agent(minted(&unnamed, "A task")).unwrap().name,
        "A task"
    );
    let blank = s.folds(
        s.f.backend,
        &named(Some("  "), "Check the links", Effort::Low),
    );
    assert_eq!(
        blank.agent(minted(&blank, "Check the links")).unwrap().name,
        "Check the links"
    );
    for lead in ["Lead", " lead "] {
        let refused = s.refused(s.f.backend, &named(Some(lead), "Docs", Effort::Low));
        assert!(refused.contains("project lead's name"), "{refused}");
    }
}

#[test]
fn two_delegates_mint_two_agents_even_under_one_name() {
    let mut s = scene();
    s.lease = Some(s.f.backend_lease);
    let first = s.folds(s.f.backend, &named(Some("Scout"), "Look left", Effort::Low));
    s.state = first;
    let second = s.folds(
        s.f.backend,
        &named(Some("Scout"), "Look right", Effort::Low),
    );
    let scouts: Vec<_> = second
        .agents()
        .filter(|a| a.name == "Scout")
        .map(|a| a.id)
        .collect();
    assert_eq!(scouts.len(), 2, "no reuse: {scouts:?}");
    for scout in scouts {
        assert_eq!(second.parent_of(scout), Some(s.f.backend));
        assert_eq!(second.runs().filter(|r| r.run.agent == scout).count(), 1);
    }
}

#[test]
fn messages_go_along_the_lineage_and_an_unrelated_agent_is_refused() {
    let mut s = scene();
    s.lease = Some(s.f.backend_lease);
    s.state = s.folds(
        s.f.backend,
        &named(Some("Docs"), "Write the API docs", Effort::Low),
    );
    s.lease = None;
    let docs = minted(&s.state, "Docs");
    let message = |agent| ToolCall::Message {
        to: Recipient::Agent(agent),
        body: "Which framework?".into(),
        attachments: vec![],
        in_reply_to: None,
    };
    s.folds(s.f.lead, &message(docs));
    s.folds(s.f.tech, &message(docs));
    s.folds(s.f.backend, &message(docs));
    s.folds(docs, &message(s.f.backend));
    for (from, to) in [
        (s.f.product, docs),
        (docs, s.f.product),
        (docs, s.f.tech),
        (docs, s.f.lead),
        (s.f.frontend, docs),
        (docs, docs),
    ] {
        let refused = s.refused(from, &message(to));
        assert!(
            refused.contains("delegated to you"),
            "{from:?} to {to:?}: {refused}"
        );
    }
}

#[test]
fn agents_message_their_manager_and_descendants_and_only_the_lead_asks_the_builder() {
    let s = scene();
    let to_lead = ask_palette();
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
            .contains("delegated to you")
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
                .contains("delegated to you"),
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
fn a_raised_task_is_delegated_only_while_nobody_holds_it() {
    let s = scene();
    let raised = |task| ToolCall::Delegate {
        reuse: None,
        name: None,
        task: Delegated::Raised(task),
        effort: Effort::Low,
        priority: Default::default(),
        image_generation: false,
        models: vec![],
        size: None,
    };
    let after = s.folds(s.f.tech, &raised(s.f.bug));
    assert!(matches!(
        after.task(s.f.bug).unwrap().state,
        TaskState::Pending(_)
    ));
    assert!(
        s.refused(s.f.tech, &raised(s.f.api))
            .contains("only a raised task")
    );
    assert!(
        s.refused(s.f.tech, &raised(s.f.site))
            .contains("so it is not handed on whole"),
        "a task it holds is handed on, and one with parts is not"
    );
}

fn raised_and_started_by_the_lead(s: &mut Scene) -> TaskId {
    s.state = s.folds(
        s.f.lead,
        &ToolCall::Task(TaskOp::Raise {
            title: "Fourier tutor".into(),
            ask: "Teach Fourier series.".into(),
            part: None,
            attachments: vec![],
            parent: None,
            specs: vec![],
            codebases: vec![],
            size: None,
        }),
    );
    let task = s
        .state
        .tasks()
        .find(|t| t.task.title == "Fourier tutor")
        .expect("raised")
        .task
        .id;
    let TaskState::Pending(a) = &s.state.task(task).unwrap().state else {
        panic!("{:?}", s.state.task(task).unwrap().state)
    };
    assert_eq!(a.delegator, x100_core::party::Party::Builder);
    assert_eq!(a.assignee, s.f.lead);
    s.state = s.accepted(task);
    assert_eq!(
        s.state.task(task).unwrap().state.worked_by(),
        Some(s.f.lead)
    );
    task
}

#[test]
fn a_task_its_caller_holds_named_as_raised_is_handed_on_whole() {
    let mut s = scene();
    let task = raised_and_started_by_the_lead(&mut s);
    let delegate = ToolCall::Delegate {
        reuse: None,
        name: Some("Fourier tutor build".into()),
        task: Delegated::Raised(task),
        effort: Effort::Low,
        priority: Default::default(),
        image_generation: false,
        models: vec![],
        size: None,
    };
    let after = s.folds(s.f.lead, &delegate);
    let TaskState::Pending(a) = &after.task(task).unwrap().state else {
        panic!("{:?}", after.task(task).unwrap().state)
    };
    assert_eq!(a.delegator, x100_core::party::Party::Agent(s.f.lead));
    assert_eq!(a.assignee, minted(&after, "Fourier tutor build"));
    assert_eq!(a.handed_from.as_ref().map(|h| h.assignee), Some(s.f.lead));
    assert_eq!(after.task(task).unwrap().children, vec![], "no task opened");
}

#[test]
fn the_leads_raised_top_level_task_is_pending_with_it_and_no_call_starts_it() {
    let mut s = scene();
    s.state = s.folds(
        s.f.lead,
        &ToolCall::Task(TaskOp::Raise {
            title: "Fourier tutor".into(),
            ask: "Teach Fourier series.".into(),
            part: None,
            attachments: vec![],
            parent: None,
            specs: vec![],
            codebases: vec![],
            size: None,
        }),
    );
    let task = s
        .state
        .tasks()
        .find(|t| t.task.title == "Fourier tutor")
        .expect("raised")
        .task
        .id;
    let pending = |s: &Scene| match &s.state.task(task).unwrap().state {
        TaskState::Pending(a) => {
            a.delegator == x100_core::party::Party::Builder && a.assignee == s.f.lead
        }
        _ => false,
    };
    assert!(pending(&s), "{:?}", s.state.task(task).unwrap().state);
    s.state = s.settles(
        s.f.lead,
        &ToolCall::Task(TaskOp::Update {
            task,
            progress: Some(progress()),
            effort: None,
            specs: None,
        }),
    );
    assert!(pending(&s), "progress does not start it");
    s.state = s.settles(
        s.f.lead,
        &ToolCall::Delegate {
            reuse: None,
            name: Some("Series".into()),
            task: Delegated::New {
                title: "Series".into(),
                ask: "The series page.".into(),
                attachments: vec![],
                parent: Some(task),
                specs: vec![],
                codebases: vec![],
            },
            effort: Effort::Low,
            priority: Default::default(),
            image_generation: false,
            models: vec![],
            size: None,
        },
    );
    assert!(pending(&s), "a part delegated under it does not start it");
    let child = s.state.task(task).unwrap().children[0];
    assert!(matches!(
        s.state.task(child).unwrap().state,
        TaskState::Pending(_)
    ));
    let started = |state: &ProjectState| {
        state
            .tasks()
            .filter(|t| t.task.id == task || t.task.id == child)
            .filter(|t| matches!(t.state, TaskState::InProgress(_)))
            .count()
    };
    assert_eq!(started(&s.state), 0);
    assert_eq!(started(&s.accepted(task)), 1);
}

#[test]
fn a_report_on_a_merged_task_says_it_is_done_and_how_to_tell_the_builder() {
    let s = scene();
    let refused = s.refused(
        s.f.lead,
        &ToolCall::Report {
            post: None,
            task: s.f.smoke,
            outcome: AgentOutcome::Completed,
            summary: "Smoke tests pass.".into(),
            no_evidence: None,
            evidence: vec![],
            coverage: Vec::new(),
        },
    );
    assert!(
        refused.contains("is done and merged on main at")
            && refused.contains("no report follows a merge")
            && refused.contains("To tell the builder, write it"),
        "{refused}"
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
    let job_named = |name: Option<&str>| ToolCall::Schedule {
        when: once,
        does: JobRequest::Delegate {
            reuse: None,
            name: name.map(Into::into),
            title: "Smoke tests".into(),
            ask: "Run them.".into(),
            effort: Effort::Low,
        },
    };
    assert!(
        s.refused(s.f.tech, &job_named(Some("Lead")))
            .contains("project lead's name")
    );
    s.folds(s.f.lead, &job_named(None));
    s.folds(s.f.tech, &job_named(Some("Smoke")));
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
fn only_the_tasks_review_run_reviews_it_and_its_verdict_is_final() {
    let s = scene();
    let in_review = s
        .state
        .tasks()
        .find(|t| t.state.review() == Some(x100_core::task::ReviewState::Requested))
        .expect("a task in review");
    let task = in_review.task.id;
    let assignment = in_review.state.assignment().unwrap().clone();
    let delegator = match assignment.delegator {
        x100_core::party::Party::Agent(a) => a,
        x100_core::party::Party::Builder => panic!("an agent's task"),
    };
    let review = |task| ToolCall::Review {
        task,
        verdict: Verdict::Accept,
    };
    for agent in [delegator, assignment.assignee, s.f.tech] {
        let why = s.refused(agent, &review(task));
        assert!(why.contains("`review` is not offered to you"), "{why}");
        assert!(why.contains("Reviewed"), "{why}");
    }
    let (r, reviewer) = s.as_reviewer(task);
    assert!(![delegator, assignment.assignee].contains(&reviewer));
    let other = r.refused(reviewer, &review(s.f.api));
    assert!(
        other.contains(&format!("so you cannot review task {}", s.f.api)),
        "{other}"
    );
    let send_back = ToolCall::Review {
        task,
        verdict: Verdict::SendBack {
            note: "Warmer.".into(),
            effort: Some(Effort::Max),
        },
    };
    let after = r.folds(reviewer, &send_back);
    assert_eq!(
        after.task(task).unwrap().state.review(),
        Some(x100_core::task::ReviewState::ChangesRequested(
            x100_core::task::ChangesBy::Reviewer
        )),
        "sent back, it stays In review"
    );
    let heard = |agent| {
        after
            .agent(agent)
            .unwrap()
            .items
            .values()
            .cloned()
            .collect::<Vec<_>>()
    };
    assert!(heard(delegator).iter().any(|i| matches!(
        i,
        x100_core::inbox::InboxItem::Reviewed { task: t, verdict: Verdict::SendBack { .. }, .. } if *t == task
    )));
    assert!(heard(assignment.assignee).contains(&x100_core::inbox::InboxItem::Task { task }));
    assert!(
        after
            .review_run_of(reviewer)
            .is_some_and(|run| !run.is_open()),
        "the Review run closes with its verdict"
    );
    let accept = r.call(reviewer, &review(task)).unwrap();
    assert!(
        accept
            .merge
            .is_some_and(|m| m.by == delegator && m.from == assignment.assignee)
    );
}

#[test]
fn a_review_run_changes_no_task_and_works_on_no_task_but_its_own() {
    let s = scene();
    let task = s
        .state
        .tasks()
        .find(|t| t.state.review() == Some(x100_core::task::ReviewState::Requested))
        .expect("a task in review")
        .task
        .id;
    let other = s.f.api;
    assert_ne!(task, other);
    let (r, reviewer) = s.as_reviewer(task);
    let progress = Progress {
        note: "Halfway.".into(),
        done: Some(Percent::new(50).unwrap()),
    };
    let comment = |on| ToolCall::Comment {
        contains_evidence: false,
        on,
        text: "A note.".into(),
        attachments: vec![],
        in_reply_to: None,
        mentions: vec![],
    };
    let changes = [
        ToolCall::Task(TaskOp::Update {
            task,
            progress: Some(progress.clone()),
            effort: None,
            specs: None,
        }),
        ToolCall::Task(TaskOp::Raise {
            title: "A follow-up".into(),
            ask: "More.".into(),
            part: None,
            attachments: vec![],
            parent: None,
            specs: vec![],
            codebases: vec![],
            size: None,
        }),
        ToolCall::Task(TaskOp::Cancel {
            task,
            reason: "Not wanted.".into(),
        }),
    ];
    for call in &changes {
        let why = r.refused(reviewer, call);
        assert!(
            why.contains(
                "a Review run reads tasks and searches them with `task`, and changes none"
            ),
            "{call:?}: {why}"
        );
    }
    let file = r.refused(
        reviewer,
        &comment(x100_core::comment::Target::File(s.f.sketch)),
    );
    assert!(
        file.contains(&format!(
            "a Review run comments only on the task it reviews, {task}"
        )),
        "{file}"
    );
    let ask = r.refused(reviewer, &ask_palette());
    assert!(ask.contains("only the project lead"), "{ask}");
    let thread = r.refused(reviewer, &start_thread("Launch", "Ready."));
    assert!(thread.contains("not offered to a Review run"), "{thread}");
    let elsewhere = [
        (
            comment(x100_core::comment::Target::Task(other)),
            "comment on",
        ),
        (
            ToolCall::ReadMergeRequest {
                task: other,
                page: None,
                file: None,
            },
            "read the merge request of",
        ),
        (
            ToolCall::RecordEvidence {
                task: other,
                target: x100_core::evidence::Target::Page("index.html".into()),
                steps: vec![],
            },
            "record evidence on",
        ),
    ];
    for (call, doing) in &elsewhere {
        let why = r.refused(reviewer, call);
        assert!(
            why.contains(&format!("so you cannot {doing} task {other}")),
            "{call:?}: {why}"
        );
    }
    let not_offered = [
        ToolCall::Delegate {
            name: Some("Helper".into()),
            reuse: None,
            task: Delegated::New {
                title: "Help".into(),
                ask: "Help.".into(),
                attachments: vec![],
                parent: None,
                specs: vec![],
                codebases: vec![],
            },
            effort: Effort::Low,
            priority: Default::default(),
            size: None,
            image_generation: false,
            models: vec![],
        },
        ToolCall::Report {
            post: None,
            task,
            outcome: AgentOutcome::Completed,
            summary: "Reviewed.".into(),
            no_evidence: None,
            evidence: vec![],
            coverage: vec![],
        },
        ToolCall::Wait {
            deadline: None,
            task,
            progress,
            observe: None,
        },
    ];
    for call in &not_offered {
        let why = r.refused(reviewer, call);
        assert!(
            why.contains("is not offered to a Review run"),
            "{call:?}: {why}"
        );
    }
    let on_its_task = comment(x100_core::comment::Target::Task(task));
    assert!(
        r.call(reviewer, &on_its_task).is_ok(),
        "it comments on the task it reviews"
    );
}

#[test]
fn only_the_assignee_reports_updates_or_waits_on_its_task() {
    let s = scene();
    let report = |task| ToolCall::Report {
        post: None,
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
    let done = s.refused(s.f.backend, &report(s.f.smoke));
    assert!(
        done.contains("is done and merged on main at") && done.contains("`comment` on the task"),
        "{done}"
    );
    let after = s.folds(s.f.backend, &report(s.f.api));
    assert!(matches!(
        after.task(s.f.api).unwrap().state,
        TaskState::InReview(..)
    ));
    let update = ToolCall::Task(TaskOp::Update {
        task: s.f.api,
        progress: Some(progress()),
        effort: None,
        specs: None,
    });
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
fn files_and_previews_follow_their_rules() {
    let s = scene();
    let file = ToolCall::AddFile {
        name: "shot.png".into(),
        media_type: "image/png".into(),
        size: 3,
        hash: ContentHash("sha256:none".into()),
    };
    assert!(s.refused(s.f.research, &file).contains("file store"));
    let empty = ToolCall::SetPreview { url: " ".into() };
    assert!(s.refused(s.f.frontend, &empty).contains("address"));
    let raise = |attachments| {
        ToolCall::Task(TaskOp::Raise {
            title: "Dark mode".into(),
            ask: "Add it.".into(),
            part: None,
            attachments,
            parent: Some(s.f.brief),
            specs: vec![],
            codebases: vec![],
            size: None,
        })
    };
    s.folds(s.f.research, &raise(vec![]));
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
    let running = s.on(s.folds(s.f.frontend, &start("web")));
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
mod open_children;
mod reflect;
mod reuse;
mod search;
mod skills;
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
        post: None,
        task: epic,
        outcome,
        summary: "Launched.".into(),
        no_evidence: None,
        evidence: vec![],
        coverage: vec![launch_covered()],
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
        &ToolCall::Task(TaskOp::Raise {
            title: "Dark mode".into(),
            ask: "Add it.".into(),
            part: None,
            attachments: vec![],
            parent: Some(epic),
            specs: vec![],
            codebases: vec![],
            size: None,
        }),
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
        &ToolCall::Task(TaskOp::Update {
            task: epic,
            progress: None,
            effort: Some(Effort::High),
            specs: None,
        }),
    );
    assert!(
        refusal.contains("failed and is In review")
            && refusal.contains("resume it with `progress`")
            && refusal.contains("report"),
        "{refusal}"
    );
    let refusal = s.refused(
        lead,
        &ToolCall::Wait {
            deadline: None,
            task: epic,
            progress: progress(),
            observe: None,
        },
    );
    assert!(
        refusal.contains("not in progress")
            && refusal.contains("`task` `update`")
            && refusal.contains("report"),
        "{refusal}"
    );

    let resume = ToolCall::Task(TaskOp::Update {
        task: epic,
        progress: Some(progress()),
        effort: None,
        specs: None,
    });
    let resumed = s.folds(lead, &resume);
    assert_eq!(resumed.task(epic).unwrap().state.worked_by(), Some(lead));
    assert!(resumed.agent(lead).unwrap().open_tasks.contains(&epic));
    let sent_back_after_resume = resumed
        .signals()
        .iter()
        .filter(|sig| sig.kind == SignalKind::SentBack)
        .count();
    assert_eq!(sent_back_after_resume, sent_back_before);

    let report = ToolCall::Report {
        post: None,
        task: epic,
        outcome: AgentOutcome::Completed,
        summary: "All tests pass and the work is ready.".into(),
        no_evidence: None,
        evidence: vec![],
        coverage: vec![launch_covered()],
    };
    let refused = s.refused(lead, &report);
    assert!(
        refused.contains("still has work delegated under it that is not in"),
        "{refused}"
    );
    let out = s.state.clone();
    all_in_below(&mut s, epic);
    let plan = s.call(lead, &report).expect("direct report allowed");
    assert!(plan.merge.is_none(), "a whole waits for its final review");
    let whole = s.on(s.folds(lead, &report));
    let (reviewing, reviewer) = whole.as_reviewer(epic);
    let refused = reviewing.refused(
        reviewer,
        &ToolCall::Review {
            task: epic,
            verdict: Verdict::Discard {
                reason: "Not wanted.".into(),
            },
        },
    );
    assert!(
        refused.contains("which only the builder drops"),
        "{refused}"
    );
    let accept = ToolCall::Review {
        task: epic,
        verdict: Verdict::Accept,
    };
    let refused = reviewing.refused(reviewer, &accept);
    assert!(refused.contains("look at the work first"), "{refused}");
    let look = ToolCall::Comment {
        contains_evidence: false,
        on: x100_core::comment::Target::Task(epic),
        text: "One picture, with nothing over anything else.".into(),
        attachments: vec![],
        in_reply_to: None,
        mentions: vec![],
    };
    let reply = |s: &Scene| s.call(reviewer, &look).expect("it comments").reply;
    let answer = reply(&reviewing).expect("the answer to the look");
    assert!(
        answer.contains("Now use it.") && answer.contains("Give your verdict with `review`"),
        "{answer}"
    );
    let reviewing = Scene {
        lease: reviewing.lease,
        ..reviewing.on(reviewing.folds(reviewer, &look))
    };
    assert_eq!(reply(&reviewing), None, "the second half is given once");
    let plan = reviewing.call(reviewer, &accept).expect("it accepts");
    assert_eq!(plan.merge.as_ref().map(|m| m.builders), Some(true));
    let after = reviewing.folds(reviewer, &accept);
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
    let noted = s
        .call(
            lead,
            &ToolCall::Task(TaskOp::Update {
                task: child_id,
                progress: Some(progress()),
                effort: None,
                specs: None,
            }),
        )
        .expect("a note on a task the lead reviews");
    assert!(
        noted.events.iter().all(|(_, e)| !matches!(
            e,
            ProjectEvent::Task {
                event: TaskEvent::Reviewed(_),
                ..
            }
        )),
        "only the lead's own failed builder task is resumed: {:?}",
        noted.events
    );
    assert!(
        s.refused(
            child_assignee,
            &ToolCall::Report {
                post: None,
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
            file_stored: false,
            homebox: None,
            unmerged: false,
            pages: &s.pages,
            found: None,
            file_read: None,
            merge_request: None,
            spec_texts: None,
            daemon: Some(&daemon),
            installed: None,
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
        reuse: None,
        name: None,
        task: new_task("A task"),
        effort: Effort::Medium,
        priority: Default::default(),
        image_generation: false,
        models,
        size: None,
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
fn first_class_codebases_environments_evidence_and_vault_scopes() {
    use x100_core::credential::{Credential, CredentialScope, Projects, VaultScope};
    use x100_core::environment::{EnvironmentKind, EnvironmentPurpose, EnvironmentStatus};
    use x100_core::event::DaemonEvent;
    use x100_core::evidence::EvidenceKind;
    use x100_core::fold::DaemonState;
    use x100_core::id::{CredentialRef, ProjectId};

    let mut s = scene();
    let project_a = ProjectId::from_u128(0xAA);
    let project_b = ProjectId::from_u128(0xBB);

    let add_cb = ToolCall::AddCodebase {
        name: "mobile-app".into(),
        path: "/tmp/mobile-app".into(),
        default_branch: Some("main".into()),
        repository: Some("org/mobile-app".into()),
    };
    for agent in [s.f.backend, s.f.tech] {
        let why = s.refused(agent, &add_cb);
        assert!(
            why.contains("only the project lead calls `add_codebase`"),
            "{why}"
        );
    }
    s.state = s.folds(s.f.lead, &add_cb);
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
    for agent in [s.f.backend, s.f.tech] {
        let why = s.refused(agent, &add_env);
        assert!(
            why.contains("only the project lead calls `upsert_environment`"),
            "{why}"
        );
    }
    let on_a_machine = ToolCall::UpsertEnvironment {
        id: None,
        name: "mac".into(),
        kind: EnvironmentKind::Machine {
            machine: x100_core::id::MachineId::from_u128(70),
            workdir: ".".into(),
        },
        purpose: EnvironmentPurpose::Development,
        url: None,
        status: EnvironmentStatus::Active,
    };
    let why = s.refused(s.f.lead, &on_a_machine);
    assert!(why.contains("only the builder"), "{why}");
    s.state = s.folds(s.f.lead, &add_env);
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
        file_stored: false,
        homebox: None,
        unmerged: false,
        pages: &[],
        found: None,
        file_read: None,
        merge_request: None,
        spec_texts: None,
        daemon: Some(&daemon),
        installed: None,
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
}

#[test]
fn a_comment_never_interrupts_or_changes_task_state() {
    let s = scene();
    let comment = ToolCall::Comment {
        contains_evidence: false,
        on: x100_core::comment::Target::Task(s.f.api),
        text: "Check the edge case.".into(),
        attachments: vec![],
        in_reply_to: None,
        mentions: vec![],
    };
    let plan = s
        .call(s.f.tech, &comment)
        .expect("Tech comments on Backend's task");
    assert_eq!(plan.interrupt, None);
    assert!(
        plan.events
            .iter()
            .all(|(_, e)| !matches!(e, x100_core::event::ProjectEvent::Task { .. }))
    );
    assert_eq!(s.call(s.f.product, &comment).unwrap().interrupt, None);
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
    let lead = s.f.lead;
    let epic = s
        .state
        .current_task(lead)
        .expect("the project lead holds a task")
        .task
        .id;
    let story = ToolCall::Delegate {
        reuse: None,
        name: None,
        task: under(epic, "Ship the waiting story"),
        effort: Effort::High,
        priority: Default::default(),
        image_generation: false,
        models: vec![],
        size: None,
    };
    s.state = s.settles(lead, &story);
    let story = s
        .state
        .tasks()
        .find(|t| t.task.title == "Ship the waiting story")
        .expect("the story")
        .task
        .id;
    let tech = minted(&s.state, "Ship the waiting");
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
    let hand_on = |name: &str| ToolCall::Delegate {
        reuse: None,
        name: Some(name.into()),
        task: Delegated::Held(story),
        effort: Effort::High,
        priority: Default::default(),
        image_generation: false,
        models: vec![],
        size: None,
    };
    let named =
        |state: &ProjectState, role: &str| state.agents().find(|a| a.name == role).expect(role).id;
    let report = ToolCall::Report {
        post: None,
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
    let send_back = || Verdict::SendBack {
        note: "Once more.".into(),
        effort: None,
    };
    let holds = |state: &ProjectState, agent, item: x100_core::inbox::InboxItem| {
        state
            .agent(agent)
            .unwrap()
            .items
            .values()
            .filter(|i| **i == item)
            .count()
    };
    let told = |state: &ProjectState, agent| {
        state
            .agent(agent)
            .unwrap()
            .items
            .values()
            .filter(|i| {
                matches!(
                    i,
                    x100_core::inbox::InboxItem::Report { task }
                        | x100_core::inbox::InboxItem::Reviewed { task, .. } if *task == story
                )
            })
            .count()
    };
    let reviewed = |s: &Scene, verdict| {
        let (r, reviewer) = s.as_reviewer(story);
        let report = x100_core::inbox::InboxItem::Report { task: story };
        assert_eq!(
            holds(&r.state, reviewer, report),
            1,
            "the report came to its Review run"
        );
        (r.settles(reviewer, &review(verdict)), reviewer)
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

    s.state = s.settles(tech, &hand_on("Story platform"));
    let backend = named(&s.state, "Story platform");
    s.state = s.settles(lead, &wait(epic, "Waiting on Tech's story."));
    s.state = s.settles(backend, &hand_on("Story migrations"));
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
        &ToolCall::Task(TaskOp::Update {
            task: story,
            progress: Some(Progress {
                note: "Migrations: half done.".into(),
                done: Some(Percent::new(50).unwrap()),
            }),
            effort: None,
            specs: None,
        }),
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
    assert_eq!(
        (
            told(&s.state, backend),
            told(&s.state, tech),
            told(&s.state, lead)
        ),
        (0, 0, 0),
        "the report goes to its Review run, not up the chain"
    );
    let (state, first) = reviewed(&s, send_back());
    s.state = state;
    assert_eq!(told(&s.state, backend), 1, "the verdict came to Backend");
    assert_eq!((told(&s.state, tech), told(&s.state, lead)), (0, 0));
    s.state = s.settles(migrations, &report);
    let (state, second) = reviewed(&s, Verdict::Accept);
    s.state = state;
    assert_ne!(first, second, "a second report has a Review run of its own");
    assert!(matches!(
        s.state.task(story).unwrap().state,
        TaskState::Done(..)
    ));
    assert_eq!(assignee(&s.state), migrations, "done as Migrations' work");
    assert_eq!((told(&s.state, tech), told(&s.state, lead)), (0, 0));
}

#[test]
fn a_task_delegated_is_pending_with_its_fresh_agent_and_the_reply_names_both() {
    use x100_core::agent::AgentEvent;
    use x100_core::capacity::Priority;
    let mut s = scene();
    let tech = s.f.tech;
    let give = |title: &str, priority| ToolCall::Delegate {
        reuse: None,
        name: None,
        task: new_task(title),
        effort: Effort::Low,
        priority,
        image_generation: false,
        models: vec![],
        size: None,
    };
    let plan = s
        .call(tech, &give("Paginate the API", Priority::Normal))
        .expect("delegated");
    assert_eq!(
        plan.events
            .iter()
            .filter(|(_, e)| matches!(
                e,
                ProjectEvent::Agent {
                    event: AgentEvent::Delivered { .. },
                    ..
                }
            ))
            .count(),
        1,
        "the delegation's own commit delivers the task to its agent"
    );
    let reply: serde_json::Value = serde_json::from_str(plan.reply.as_deref().unwrap()).unwrap();
    assert_eq!(reply["pending"], true, "{reply}");
    let note = reply["note"].as_str().unwrap();
    assert!(note.contains("Pending with a new agent"), "{reply}");
    assert!(!note.contains(" priority."), "{reply}");
    s.state = s.settles(tech, &give("Paginate the API", Priority::Normal));
    let minted = minted(&s.state, "Paginate the API");
    let task = s
        .state
        .tasks()
        .find(|t| t.task.title == "Paginate the API")
        .unwrap();
    assert!(matches!(task.state, TaskState::Pending(_)));
    assert_eq!(task.state.assignment().unwrap().assignee, minted);
    let urgent = s
        .call(tech, &give("Fix the outage", Priority::Urgent))
        .expect("delegated");
    let reply: serde_json::Value = serde_json::from_str(urgent.reply.as_deref().unwrap()).unwrap();
    assert!(
        reply["note"]
            .as_str()
            .unwrap()
            .contains("at urgent priority"),
        "{reply}"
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
        "a pending task's report is still to come"
    );
}

#[test]
fn a_hand_on_that_names_the_size_the_task_has_is_accepted_and_another_is_refused() {
    use x100_core::size::Size;
    use x100_core::task::TaskEvent;

    let mut s = scene();
    let lead = s.f.lead;
    let epic = s.state.current_task(lead).unwrap().task.id;
    let two = Size::new(2).unwrap();
    s.state = s.settles(
        lead,
        &ToolCall::Delegate {
            reuse: None,
            name: None,
            task: under(epic, "Sized story"),
            effort: Effort::High,
            priority: Default::default(),
            image_generation: false,
            models: vec![],
            size: Some(two),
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
    let tech = minted(&s.state, "Sized story");
    let hand_on = |size| ToolCall::Delegate {
        reuse: None,
        name: Some("Story worker".into()),
        task: Delegated::Held(story),
        effort: Effort::High,
        priority: Default::default(),
        image_generation: false,
        models: vec![],
        size: Some(size),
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

fn start_thread(title: &str, body: &str) -> ToolCall {
    ToolCall::StartThread {
        title: title.into(),
        body: body.into(),
    }
}

#[test]
fn a_worker_opens_one_attributed_conversation_without_waking_anyone() {
    use x100_core::message::Route;
    use x100_core::party::Actor;

    let s = scene();
    let agent = s.f.tech;
    let call = start_thread(" Launch timing ", "The venue moved.\nCan we meet earlier?");
    let plan = s.call(agent, &call).unwrap();
    let [(by, ProjectEvent::MessageSent(m))] = plan.events.as_slice() else {
        panic!("expected only the opening message, got {:?}", plan.events);
    };
    assert_eq!(*by, Actor::Agent(agent));
    assert_eq!(m.route, Route::DaemonToBuilder);
    assert_eq!(m.thread, Some(m.id));
    assert!(m.in_reply_to.is_none() && m.written.is_none() && m.question.is_none());
    let name = &s.state.agent(agent).unwrap().name;
    assert_eq!(
        m.body,
        format!("Launch timing\nFrom {name} ({agent})\n\nThe venue moved.\nCan we meet earlier?")
    );
    let reply = super::reply(&call, &[ProjectEvent::MessageSent(m.clone())]);
    assert_eq!(reply, serde_json::json!({ "thread": m.id }).to_string());
    let after = s.on(s.folds(agent, &call));
    let repeated = start_thread("launch timing", "More news.");
    assert!(
        after
            .refused(s.f.lead, &repeated)
            .contains("already exists")
    );
}

#[test]
fn a_thread_needs_a_started_chat_a_short_title_and_an_opening_message() {
    let s = scene();
    let lead = s.f.lead;
    let before = s.on(ProjectState::fold(&s.f.log[..1]).unwrap());
    let call = |title: &str| start_thread(title, "A new subject.");
    assert!(
        before
            .refused(lead, &call("Launch"))
            .contains("builder must start")
    );
    for title in [
        "",
        "  ",
        "two\nlines",
        "ends\r",
        "a\u{2028}b",
        "a\u{2029}b",
        &"x".repeat(121),
    ] {
        assert!(s.refused(lead, &call(title)).contains("title"), "{title:?}");
    }
    assert!(s.call(lead, &call(&"花".repeat(120))).is_ok());
    assert!(
        s.refused(lead, &start_thread("Launch", " \n "))
            .contains("body")
    );
}

#[test]
fn a_private_reflection_cannot_open_a_thread_even_when_approved_afterwards() {
    use x100_core::action::{ActionKind, ClassifiedBy, Decision, Request};
    use x100_core::party::{Actor, Party};
    use x100_core::signal::{Reflection, Trigger};
    use x100_core::testing::LogBuilder;

    let s = scene();
    let lead = s.f.lead;
    let lease = s
        .state
        .live_leases()
        .find(|d| d.run.agent == lead)
        .unwrap()
        .lease;
    let call = start_thread("Reflection notes", "Private.");
    let mut b = LogBuilder::after(s.f.log.clone());
    let task = b.open_delegated(Party::Builder, lead, "Reflect", "Look back.", Effort::High);
    b.push(
        Actor::Builder,
        ProjectEvent::ReflectionStarted(Reflection {
            task,
            trigger: Trigger::Builder,
        }),
    );
    b.turn(lease, 1_000, |_| {});
    let mut ctx = s.ctx(lead);
    ctx.lease = Some(lease);
    assert!(
        plan(b.state(), &ctx, &call)
            .unwrap_err()
            .contains("private reflection")
    );
    ctx.action = b.held(
        lead,
        Request::Tool {
            lease,
            call: call.clone(),
        },
        ActionKind::Other,
        ClassifiedBy::Rules,
        "Held during reflection.",
    );
    b.builder_says("How is the launch going?", None);
    b.turn(lease, 1_000, |_| {});
    b.decide(ctx.action, Decision::Approved);
    assert!(!b.state().reflecting_now(lead));
    assert!(b.state().action(ctx.action).unwrap().reflects);
    assert!(
        plan(b.state(), &ctx, &call)
            .unwrap_err()
            .contains("private reflection")
    );
}

fn ask_palette() -> ToolCall {
    let choice = |label: &str, description: &str, recommended| x100_core::message::Choice {
        label: label.into(),
        description: description.into(),
        recommended,
    };
    ToolCall::Ask {
        text: "Which palette?".into(),
        header: "Palette".into(),
        options: vec![
            choice("Forest", "Green tones", true),
            choice("Ocean", "Blue tones", false),
        ],
    }
}

#[test]
fn ask_is_one_decision_card_from_the_lead() {
    let s = scene();
    let card = ask_palette();
    let ToolCall::Ask {
        header, options, ..
    } = &card
    else {
        unreachable!()
    };
    let plan = s.call(s.f.lead, &card).expect("the lead asks");
    assert!(plan.events.iter().any(|(_, e)| matches!(
        e,
        ProjectEvent::MessageSent(m)
            if m.route == x100_core::message::Route::LeadToBuilder
                && m.question.as_ref().is_some_and(|q| q.header == *header && q.options == *options)
                && m.written.is_none()
    )));
    assert!(s.refused(s.f.tech, &card).contains("only the project lead"));
    let one = ToolCall::Ask {
        text: "Which palette?".into(),
        header: "Palette".into(),
        options: options[..1].to_vec(),
    };
    assert!(s.refused(s.f.lead, &one).contains("2"));
    let blank = ToolCall::Ask {
        text: " ".into(),
        header: "Palette".into(),
        options: options.clone(),
    };
    assert!(s.refused(s.f.lead, &blank).contains("needs some text"));
}

#[test]
fn a_comment_goes_on_a_task_or_its_evidence_and_nowhere_else() {
    use x100_core::comment::Target;

    let mut s = scene();
    let on_task = s
        .call(
            s.f.backend,
            &ToolCall::Comment {
                contains_evidence: false,
                on: x100_core::comment::Target::Task(s.f.api),
                text: "API note".into(),
                attachments: vec![s.f.sketch],
                in_reply_to: None,
                mentions: vec![],
            },
        )
        .expect("a comment on the task");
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
            &ToolCall::Comment {
                contains_evidence: false,
                on: x100_core::comment::Target::File(evidence_file_id),
                text: "File note".into(),
                attachments: vec![],
                in_reply_to: None,
                mentions: vec![],
            },
        )
        .expect("a comment on evidence");
    assert!(on_file.events.iter().any(|(_, e)| matches!(
        e,
        ProjectEvent::Commented(c) if c.on == Target::Task(evidence_task)
    )));
    assert!(
        s.refused(
            s.f.backend,
            &ToolCall::Comment {
                contains_evidence: false,
                on: x100_core::comment::Target::File(s.f.sketch),
                text: "Standalone file".into(),
                attachments: vec![],
                in_reply_to: None,
                mentions: vec![]
            },
        )
        .contains("not standalone files")
    );
}

#[test]
fn text_only_task_update_posts_without_changing_task_state() {
    use x100_core::task::TaskEvent;
    let s = scene();
    let plan = s
        .call(
            s.f.backend,
            &ToolCall::Task(TaskOp::Update {
                task: s.f.api,
                progress: Some(Progress {
                    note: "Just checking the migration script.".into(),
                    done: None,
                }),
                effort: None,
                specs: None,
            }),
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
