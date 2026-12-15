use x100_core::action::{ActionKind, ActionState, AskMeAbout, ClassifiedBy, Risk};
use x100_core::agent::AgentState;
use x100_core::comment::{Comment, Target};
use x100_core::effort::Effort;
use x100_core::event::ProjectEvent;
use x100_core::fold::{ChatItem, ProjectPart, ProjectState, Record, RunPhase};
use x100_core::id::{AgentId, CommentId, FileId};
use x100_core::inbox::InboxItem;
use x100_core::job::JobState;
use x100_core::money::Money;
use x100_core::party::{Actor, Party};
use x100_core::process::ProcessName;
use x100_core::project::SettingChange;
use x100_core::run::{
    EndReason, Failure, HandoffCause, InFlight, LeaseStart, LeaseState, PlannedReason, RunPurpose,
    TakeoverCause,
};
use x100_core::task::TaskState;
use x100_core::testing::{Fernleaf, LogBuilder, MACHINE, fernleaf, gpt, opus, sonnet};

fn scenario() -> (Fernleaf, ProjectState) {
    let f = fernleaf();
    let state = ProjectState::fold(&f.log).expect("the scenario folds");
    (f, state)
}

fn dollars(micros: u64) -> Money {
    Money::from_micros(micros)
}

#[test]
fn the_team_tab_shows_the_lineage_of_runs_with_each_runs_task_and_lease() {
    let (f, s) = scenario();
    let reviewing = |a: AgentId| s.agent(a).unwrap().name.starts_with("Review of ");
    let workers = |of| -> Vec<AgentId> {
        s.children(of)
            .into_iter()
            .filter(|&a| !reviewing(a))
            .collect()
    };
    let reviewers = |of| -> Vec<String> {
        s.children(of)
            .into_iter()
            .filter(|&a| reviewing(a))
            .map(|a| s.agent(a).unwrap().name.clone())
            .collect()
    };
    assert_eq!(
        workers(f.lead),
        vec![f.tech, f.product, f.marketing, f.smoker]
    );
    assert_eq!(workers(f.tech), vec![f.backend, f.frontend]);
    assert_eq!(workers(f.backend), vec![f.migrations]);
    assert_eq!(workers(f.product), vec![f.research]);
    assert_eq!(workers(f.marketing), vec![]);
    assert_eq!(
        reviewers(f.lead),
        ["Review of T-003", "Review of T-010", "Review of T-007"]
    );
    assert_eq!(reviewers(f.tech), ["Review of T-005", "Review of T-004"]);
    assert_eq!(reviewers(f.backend), ["Review of T-008", "Review of T-008"]);
    assert_eq!(reviewers(f.product), ["Review of T-006"]);
    assert_eq!(reviewers(f.marketing), Vec::<String>::new());
    for run in s.runs().filter(|r| r.run.purpose == RunPurpose::Review) {
        let task = s.task(run.run.task.expect("a review run's task")).unwrap();
        let delegator = match task.state.assignment().map(|a| a.delegator) {
            Some(Party::Agent(d)) => d,
            other => panic!("a review run on a task an agent delegated: {other:?}"),
        };
        assert_eq!(s.parent_of(run.run.agent), Some(delegator));
        assert_ne!(Some(run.run.agent), task.state.worked_by());
        assert_eq!(
            run.closed.is_none(),
            task.state.review() == Some(x100_core::task::ReviewState::Requested),
            "a review run is open exactly while its task waits for review"
        );
    }

    let rows = s.run_rows();
    let row = |agent| {
        rows.iter()
            .rfind(|r| r.run.agent == agent)
            .expect("the agent has a run")
    };
    let lead = row(f.lead);
    assert_eq!(lead.name, "Lead");
    assert_eq!(lead.title, s.project().unwrap().identity.name);
    assert_eq!(lead.run.parent, None);
    assert_eq!(
        lead.lease.as_ref().map(|g| (g.harness, &g.model, g.effort)),
        Some((opus().harness, &opus().model, Effort::High))
    );

    let tech = row(f.tech);
    assert_eq!(tech.name, "Tech");
    assert_eq!(tech.title, "Build the site");
    assert_eq!(tech.run.parent, Some(lead.run.id));
    assert_eq!(tech.lease.as_ref().unwrap().model, gpt().model);

    let backend = row(f.backend);
    assert_eq!(backend.title, "Build the API");
    assert_eq!(backend.run.parent, Some(tech.run.id));
    assert_eq!(backend.phase, RunPhase::Warm);
    assert_eq!(backend.lease.as_ref().unwrap().effort, Effort::High);

    assert_eq!(row(f.research).phase, RunPhase::Ended);
    assert_eq!(
        s.trail(f.migrations),
        vec![f.lead, f.tech, f.backend, f.migrations]
    );
}

#[test]
fn an_agents_view_shows_its_connections_and_why_each_ended() {
    let (f, s) = scenario();
    let backend = s.agent(f.backend).unwrap();
    assert_eq!(
        backend.leases,
        vec![f.failed_lease, f.takeover_lease, f.backend_lease]
    );
    let failed = s.lease(f.failed_lease).unwrap();
    assert_eq!(failed.state, LeaseState::Failed(Failure::StreamBroke));
    assert!(failed.ended.is_some());

    let takeover = s.lease(f.takeover_lease).unwrap();
    let LeaseStart::Handoff(h) = &takeover.grant.why else {
        panic!("a handoff");
    };
    assert_eq!(h.replaces, f.failed_lease);
    assert_eq!(
        h.cause,
        HandoffCause::Takeover(TakeoverCause::Failed(Failure::StreamBroke))
    );
    assert_eq!(
        h.in_flight,
        InFlight::Command {
            command: "cargo test".into()
        }
    );
    assert_ne!(takeover.grant.harness, failed.grant.harness);
    assert_eq!(
        takeover.state,
        LeaseState::Ended(EndReason::HandedOff(PlannedReason::EffortChanged))
    );

    let current = s.lease(f.backend_lease).unwrap();
    let LeaseStart::Handoff(h) = &current.grant.why else {
        panic!("a handoff");
    };
    assert_eq!(h.replaces, f.takeover_lease);
    assert_eq!(h.cause, HandoffCause::Planned(PlannedReason::EffortChanged));
    assert_eq!(s.acting_lease(f.backend), Some(f.backend_lease));
    let _ = backend;
}

#[test]
fn an_agents_view_shows_its_wait_its_inbox_jobs_and_processes() {
    let (f, s) = scenario();
    let lead = s.agent(f.lead).unwrap();
    assert_eq!(lead.waits.len(), 1, "{:?}", lead.waits);
    let unread: Vec<_> = s
        .agents()
        .filter(|a| !a.inbox.is_empty())
        .map(|a| {
            (
                a.name.as_str(),
                a.items.values().cloned().collect::<Vec<_>>(),
            )
        })
        .collect();
    let copy_report = InboxItem::Report { task: f.copy };
    assert_eq!(
        unread,
        vec![("Review of T-007", vec![copy_report])],
        "only the launch copy's review run, opened in the last commit and not yet started, holds its report"
    );

    let recheck = s.job(f.recheck_job).unwrap();
    assert_eq!((recheck.state, recheck.fired), (JobState::Done, 1));
    let smoke = s.job(f.smoke_job).unwrap();
    assert_eq!((smoke.state, smoke.fired), (JobState::Cancelled, 1));
    assert_eq!(smoke.cancelled_by, Some(Actor::Builder));
    assert_eq!(s.jobs_of(f.lead).count(), 0);

    let frontend = s.agent(f.frontend).unwrap();
    let running: Vec<_> = frontend.processes.keys().collect();
    assert_eq!(running, vec![&ProcessName("dev".into())]);
    assert_eq!(
        frontend.processes[&ProcessName("dev".into())].command,
        "npm run dev -- --port 4321"
    );
    assert_eq!(frontend.state, AgentState::Idle);
}

#[test]
fn an_agents_view_shows_its_skills_and_the_trials_about_them() {
    let (f, s) = scenario();
    let tech = s.agent(f.tech).unwrap();
    assert_eq!(tech.skills.len(), 1);
    assert_eq!(tech.skills[0].skill.0, "deploy");
    assert_eq!(s.skills().len(), 1);
    assert_eq!(s.skills()[0].skill, tech.skills[0].skill);
}

#[test]
fn the_connections_list_shows_every_live_connection() {
    let (f, s) = scenario();
    let live: Vec<_> = s.live_leases().map(|d| d.run.agent).collect();
    let mut expected = vec![
        f.lead,
        f.tech,
        f.product,
        f.frontend,
        f.backend,
        f.marketing,
    ];
    let mut got = live.clone();
    got.sort();
    expected.sort();
    assert_eq!(got, expected);
    for d in s.live_leases() {
        assert_eq!(d.grant.machine, MACHINE);
        assert_eq!(d.state, LeaseState::Warm);
        if d.run.agent == f.product {
            assert_eq!(d.context, None);
        } else {
            assert_eq!(d.context.unwrap().window, 200_000);
        }
        assert!(d.spent.cost > Money::ZERO);
    }
    let marketing = s
        .live_leases()
        .find(|d| d.run.agent == f.marketing)
        .unwrap();
    assert_eq!(
        (&marketing.grant.model, marketing.grant.effort),
        (&sonnet().model, Effort::Low)
    );
    assert_eq!(marketing.spent.cost, dollars(5_000_000));
}

#[test]
fn the_tasks_tab_lists_every_task_with_its_status_and_a_live_dot() {
    let (f, s) = scenario();
    let status = |t| s.task(t).unwrap().state.name();
    assert_eq!(status(f.bug), "Open");
    assert_eq!(status(f.brief), "InProgress");
    assert_eq!(status(f.site), "InProgress");
    assert_eq!(status(f.api), "InReview");
    assert!(matches!(
        s.task(f.api).unwrap().state.review(),
        Some(x100_core::task::ReviewState::ChangesRequested(_))
    ));
    assert_eq!(status(f.copy), "InReview");
    assert_eq!(status(f.landing), "InReview");
    assert!(s.task(f.landing).unwrap().state.approved());
    for done in [f.prd, f.competitors, f.schema, f.smoke] {
        assert_eq!(status(done), "Done");
    }
    assert_eq!(s.tasks().count(), 10);

    let live: Vec<_> = s.tasks().filter(|t| s.task_is_live(t.task.id)).collect();
    assert_eq!(live.len(), 1);
    assert_eq!(live[0].task.title, "Build the API");

    let bug = s.task(f.bug).unwrap();
    assert_eq!(bug.task.raised_by, Party::Agent(f.frontend));
    assert_eq!(bug.task.part.as_deref(), Some("Website"));
    assert_eq!(bug.task.attachments, vec![f.screenshot]);

    let api = s.task(f.api).unwrap();
    let TaskState::InReview(a, ..) = &api.state else {
        panic!("in review");
    };
    assert_eq!(a.effort, Effort::High);
    assert_eq!(
        api.sent_back.as_deref(),
        Some("Add rate limiting to the public routes.")
    );
    assert!(s.task(f.schema).unwrap().merged.is_some());
}

#[test]
fn the_files_tab_shows_what_the_project_holds_and_the_log_the_removal() {
    let (f, s) = scenario();
    let files: Vec<_> = s.files().map(|r| r.file.id).collect();
    assert_eq!(files, vec![f.sketch, f.screenshot]);
    let sketch = s.file(f.sketch).unwrap();
    assert_eq!(sketch.file.name, "sketch.png");
    assert_eq!(sketch.file.media_type, "image/png");
    assert_eq!(sketch.file.size, 48_213);
    assert_eq!(sketch.file.added_by, Party::Builder);
    assert_eq!(
        s.file(f.screenshot).unwrap().file.added_by,
        Party::Agent(f.frontend)
    );
    assert!(s.file(f.competitors_png).is_none());
    assert!(f.log.iter().any(|e| e.by == Actor::Builder
        && e.event
            == ProjectEvent::FileRemoved {
                file: f.competitors_png
            }));
}

#[test]
fn the_budget_tab_shows_spend_against_the_project_budget() {
    let (f, s) = scenario();
    let b = s.budget().unwrap();
    assert_eq!(b.project.budget, Money::from_dollars(60));
    assert_eq!(b.project.spent, dollars(7_455_090));
    assert!(!b.project.stopped);

    assert_eq!(b.agents[&f.lead].cost, dollars(710_000));
    assert_eq!(b.agents[&f.marketing].cost, dollars(5_000_000));
    assert_eq!(b.agents[&f.backend].cost, dollars(410_000));
    assert!(b.usage.input > 0 && b.usage.cache_read > b.usage.input);
}

#[test]
fn the_log_has_a_line_for_every_event_with_who_and_when() {
    let (f, s) = scenario();
    assert_eq!(s.seq().map(|s| s.0 as usize), Some(f.log.len()));
    assert!(f.log.len() >= 300, "a few hundred events");
    assert_eq!(f.log[0].by, Actor::Builder);
    assert!(f.log.windows(2).all(|w| w[0].at < w[1].at));
    let fired = |job| {
        f.log.iter().any(|e| {
            matches!(e.event, ProjectEvent::Job { job: j, event: x100_core::job::JobEvent::Fired { .. } } if j == job)
        })
    };
    assert!(fired(f.smoke_job) && fired(f.recheck_job));
    let handoffs = f
        .log
        .iter()
        .filter(|e| {
            e.event
                .granted()
                .is_some_and(|(_, g)| matches!(g.why, LeaseStart::Handoff(_)))
        })
        .count();
    assert_eq!(handoffs, 2);
}

#[test]
fn the_chat_holds_the_builder_and_lead_messages_and_the_open_question() {
    let (f, s) = scenario();
    let messages: Vec<_> = s
        .chat()
        .iter()
        .map(|c| match &c.item {
            ChatItem::Message(m) => s.message(*m).unwrap().message.body.clone(),
            ChatItem::Report { report, .. } => report.summary.clone(),
        })
        .collect();
    assert_eq!(messages.len(), 5);
    assert!(messages[0].starts_with("A landing page for Fernleaf"));
    assert_eq!(messages[3], "Forest greens.");

    let brief = s.message(match s.chat()[0].item {
        ChatItem::Message(m) => m,
        _ => panic!("a message"),
    });
    assert_eq!(brief.unwrap().message.attachments, vec![f.sketch]);
    assert_eq!(s.message(f.question).unwrap().reply, Some(f.answer));
    let open: Vec<_> = s.open_questions().map(|m| m.message.id).collect();
    assert_eq!(open, vec![f.budget_question]);
    assert!(s.message(f.lead_question).unwrap().reply.is_some());
}

#[test]
fn held_actions_show_what_they_are_why_and_how_they_were_decided() {
    let (f, s) = scenario();
    assert_eq!(s.held_actions().count(), 0);
    let deploy = s.action(f.deploy).unwrap();
    assert_eq!(deploy.state, ActionState::CarriedOut);
    let c = deploy.classification.as_ref().unwrap();
    assert_eq!(
        (c.kind, c.risk),
        (ActionKind::DeployToProduction, Risk::High)
    );
    assert_eq!(c.why, "Deploys to production.");
    assert!(deploy.decided.is_some());

    let email = s.action(f.email).unwrap();
    assert_eq!(email.state, ActionState::Denied);
    let c = email.classification.as_ref().unwrap();
    assert_eq!(c.kind, ActionKind::SendOutside);
    assert!(matches!(c.by, ClassifiedBy::Classifier(_)));
}

#[test]
fn specs_settings_preview_and_the_sidebar() {
    let (f, s) = scenario();
    assert_eq!(
        s.task(f.brief).unwrap().task.specs,
        [x100_core::spec::SpecLink::parse("specs/brief.md#launch").unwrap()]
    );

    let project = s.project().unwrap();
    assert_eq!(project.name(), "Fernleaf");
    assert_eq!(
        project.code_dir.as_deref(),
        Some(std::path::Path::new("/home/builder/x100/fernleaf"))
    );
    assert_eq!(project.settings.ask_me_about, AskMeAbout::MediumAndUp);
    assert_eq!(project.settings.allowed.len(), 2);
    assert!(project.settings.specs);
    assert_eq!(project.settings.spec_dir, "specs");
    assert_eq!(project.preview.as_deref(), Some("http://localhost:4321"));

    assert!(s.is_live());
    assert_eq!(s.agent_count(), 17);
}

#[test]
fn each_event_says_which_parts_of_the_interface_it_changed() {
    let f = fernleaf();
    let mut s = ProjectState::default();
    let mut seen_builder_message = false;
    for e in &f.log {
        let ch = s.apply(e).unwrap();
        assert!(ch.parts.contains(&ProjectPart::Log));
        match &e.event {
            ProjectEvent::Charged(_) => assert!(ch.parts.contains(&ProjectPart::Budget)),
            ProjectEvent::MessageSent(m) if e.by == Actor::Builder => {
                seen_builder_message = true;
                assert!(ch.parts.contains(&ProjectPart::Chat));
                assert!(ch.records.contains(&Record::Message(m.id)));
            }
            ProjectEvent::FileRemoved { file } => {
                assert!(ch.parts.contains(&ProjectPart::Files));
                assert!(ch.records.contains(&Record::File(*file)));
            }
            ProjectEvent::SettingChanged(SettingChange::Budget(_)) => {
                assert_eq!(
                    ch.parts.iter().copied().collect::<Vec<_>>(),
                    vec![ProjectPart::Budget, ProjectPart::Log, ProjectPart::Settings]
                );
            }
            ProjectEvent::SettingChanged(_) => {
                assert_eq!(
                    ch.parts.iter().copied().collect::<Vec<_>>(),
                    vec![ProjectPart::Log, ProjectPart::Settings]
                );
            }
            ProjectEvent::Lease { lease, .. } => {
                assert!(ch.records.contains(&Record::Lease(*lease)));
                assert!(!ch.parts.contains(&ProjectPart::Chat));
            }
            _ => {}
        }
    }
    assert!(seen_builder_message);
}

#[test]
fn a_file_is_in_use_once_a_message_or_a_comment_names_it() {
    let f = fernleaf();
    let (sketch, brief) = (f.sketch, f.brief);
    let mut b = LogBuilder::after(f.log);
    assert!(b.state().file_in_use(sketch), "the first message has it");
    let mut upload = b.state().file(sketch).unwrap().file.clone();
    upload.id = FileId::from_u128(9001);
    let file = upload.id;
    b.push(Actor::Builder, ProjectEvent::FileAdded(upload));
    assert!(
        !b.state().file_in_use(file),
        "the same content is not a use"
    );
    b.push(
        Actor::Builder,
        ProjectEvent::Commented(Comment {
            id: CommentId::from_u128(9002),
            on: Target::Task(brief),
            by: Party::Builder,
            body: "As drawn".into(),
            in_reply_to: None,
            at: None,
            attachments: vec![file],
            mentions: vec![],
            evidence: vec![],
        }),
    );
    assert!(b.state().file_in_use(file));
}
