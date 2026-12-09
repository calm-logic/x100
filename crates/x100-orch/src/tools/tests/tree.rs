use x100_core::comment::Target;
use x100_core::inbox::InboxItem;
use x100_core::party::Party;
use x100_core::task::{Level, TaskEvent, TaskState};

use super::*;

fn raise(title: &str, parent: Option<TaskId>, specs: &[&str]) -> ToolCall {
    ToolCall::RaiseTask {
        title: title.into(),
        ask: "Do it.".into(),
        part: None,
        attachments: vec![],
        parent,
        specs: specs.iter().map(|l| link(l)).collect(),
        codebases: vec![],
        size: None,
    }
}

fn delegate_under(to: AgentId, title: &str, parent: Option<TaskId>) -> ToolCall {
    ToolCall::Delegate {
        to: Delegatee::Child(to),
        task: Delegated::New {
            title: title.into(),
            ask: "Do it.".into(),
            attachments: vec![],
            parent,
            specs: vec![],
            codebases: vec![],
        },
        effort: Effort::Low,
        priority: Default::default(),
        models: vec![],
        size: None,
        fresh: false,
    }
}

fn opened(s: &ProjectState, title: &str) -> TaskId {
    s.tasks()
        .find(|t| t.task.title == title)
        .unwrap_or_else(|| panic!("no task {title}"))
        .task
        .id
}

const BRD: &str = "specs/brd.md";

fn with_sections() -> Scene {
    let mut s = scene();
    s.with_spec(
        BRD,
        "# BRD\n## Waitlist\nThe form.\n## Plant catalogue\nEvery plant.\n",
    );
    s
}

#[test]
fn a_new_projects_lead_can_form_a_team_and_delegate_its_first_task() {
    let mut s = scene();
    let lead = s.f.lead;
    s.state = ProjectState::fold(&s.f.log[..2]).unwrap();
    assert!(s.state.project().unwrap().code_dir.is_some());
    assert_eq!(s.state.tasks().count(), 0);
    s.state = s.folds(
        lead,
        &ToolCall::FormTeam {
            team_leads: vec![TeamLeadSpec {
                role: "Engineering".into(),
                charter: "Build the project.".into(),
                effort: EffortRange::FULL,
                budget: Money::from_dollars(1),
            }],
        },
    );
    let team_lead = s.state.children(lead)[0];
    s.with_spec(BRD, "# Project\n## Launch\nShip it.");
    s.state = s.folds(lead, &raise("Launch", None, &["specs/brd.md#launch"]));
    let epic = opened(&s.state, "Launch");
    s.state = s.folds(lead, &ToolCall::StartTask { task: epic });
    s.state = s.folds(lead, &delegate_under(team_lead, "Build it", Some(epic)));
    let task = s.state.task(opened(&s.state, "Build it")).unwrap();
    assert_eq!(task.state.assignment().unwrap().assignee, team_lead);
}

#[test]
fn a_request_becomes_an_epic_tied_to_a_spec_with_stories_under_it() {
    let mut s = with_sections();
    s.state = s.folds(
        s.f.lead,
        &raise(
            "The plant catalogue",
            None,
            &["specs/brd.md#plant-catalogue"],
        ),
    );
    let epic = opened(&s.state, "The plant catalogue");
    let rec = s.state.task(epic).unwrap();
    assert_eq!(rec.state, TaskState::Open, "planned until taken up");
    assert_eq!(
        rec.task.specs,
        [link("specs/brd.md#plant-catalogue")],
        "the link is stored as written"
    );

    s.state = s.folds(s.f.lead, &ToolCall::StartTask { task: epic });
    let a = s
        .state
        .task(epic)
        .unwrap()
        .state
        .assignment()
        .unwrap()
        .clone();
    assert_eq!((a.delegator, a.assignee), (Party::Builder, s.f.lead));

    let story = delegate_under(s.f.tech, "Browse plants", None);
    assert!(s.refused(s.f.lead, &story).contains("more than one task"));
    s.state = s.folds(
        s.f.lead,
        &delegate_under(s.f.tech, "Browse plants", Some(epic)),
    );
    s.state = s.folds(
        s.f.lead,
        &delegate_under(s.f.tech, "Plant pages", Some(epic)),
    );
    let stories: Vec<_> = s
        .state
        .subtasks(epic)
        .map(|t| t.task.title.clone())
        .collect();
    assert_eq!(stories, ["Browse plants", "Plant pages"]);
    let browse = opened(&s.state, "Browse plants");
    assert_eq!(s.state.level(epic), Some(Level::Epic));
    assert_eq!(s.state.level(browse), Some(Level::Story));
}

#[test]
fn a_task_that_names_no_spec_and_has_no_parent_is_refused() {
    let s = with_sections();
    let why = s.refused(s.f.lead, &raise("Dark mode", None, &[]));
    assert!(why.contains("spec files it is for"), "{why}");
    assert!(
        why.contains("`specs`") && why.contains("`path#anchor`") && why.contains("`parent`"),
        "{why}"
    );

    let why = s.refused(
        s.f.lead,
        &raise("Dark mode", None, &["specs/brd.md#themes"]),
    );
    assert!(
        why.contains("no heading `#themes`")
            && why.contains("`#plant-catalogue` (Plant catalogue)"),
        "the refusal lists the nearest headings there are: {why}"
    );
    let why = s.refused(
        s.f.lead,
        &raise("Dark mode", None, &["specs/prd.md#themes"]),
    );
    assert!(why.contains("there is no `specs/prd.md`"), "{why}");

    let why = s.refused(
        s.f.tech,
        &raise("Dark mode", None, &["specs/brd.md#waitlist"]),
    );
    assert!(
        why.contains("Only the project lead opens work at the top"),
        "{why}"
    );
    assert!(
        why.contains(&s.f.brief.to_string()),
        "and it names the epic its work is part of: {why}"
    );
}

#[test]
fn workers_cannot_raise_tasks_and_team_leads_raise_under_existing_work() {
    let s = scene();
    let step = raise("Write the handler", Some(s.f.api), &[]);
    let why = s.refused(s.f.backend, &step);
    assert!(
        why.contains("only managers") && why.contains("raise tasks"),
        "{why}"
    );
    assert!(why.contains("`update_task`"), "{why}");

    let worker_bug = raise("The nav overlaps the hero", Some(s.f.site), &[]);
    let why = s.refused(s.f.backend, &worker_bug);
    assert!(
        why.contains("only managers") && why.contains("raise tasks"),
        "{why}"
    );

    let team_lead_idea = raise("Add analytics", Some(s.f.brief), &[]);
    let after = s.folds(s.f.tech, &team_lead_idea);
    let raised = opened(&after, "Add analytics");
    assert_eq!(after.task(raised).unwrap().task.parent, Some(s.f.brief));
    let lead = after.agent(s.f.lead).unwrap();
    assert!(
        lead.items
            .values()
            .any(|i| *i == InboxItem::Raised { task: raised }),
        "Project lead holds the epic, so it hears of the task raised under it"
    );
    assert_eq!(after.comment_route(Target::Task(raised)), Some(s.f.lead));
}

#[test]
fn a_workers_step_under_a_task_below_its_own_work_is_refused() {
    let mut s = scene();
    s.state = s.folds(s.f.tech, &raise("Rate-limit the API", Some(s.f.api), &[]));
    let below = opened(&s.state, "Rate-limit the API");
    let why = s.refused(s.f.backend, &raise("Write the limiter", Some(below), &[]));
    assert!(why.contains("`update_task`"), "{why}");
}

#[test]
fn delegated_work_goes_under_the_delegators_own() {
    let s = scene();
    let worker = Delegatee::NewWorker {
        role: "Docs".into(),
        charter: "Docs.".into(),
        effort: None,
        manager: false,
        max_concurrency: None,
    };
    let call = |parent| ToolCall::Delegate {
        to: worker.clone(),
        task: Delegated::New {
            title: "Document the API".into(),
            ask: "Do it.".into(),
            attachments: vec![],
            parent,
            specs: vec![],
            codebases: vec![],
        },
        effort: Effort::Low,
        priority: Default::default(),
        models: vec![],
        size: None,
        fresh: false,
    };
    let why_worker = s.refused(s.f.backend, &call(None));
    assert!(why_worker.contains("only managers"), "{why_worker}");
    let why = s.refused(s.f.tech, &call(Some(s.f.prd)));
    assert!(why.contains("not part of a task you hold"), "{why}");
    let after = s.folds(s.f.tech, &call(None));
    let doc = opened(&after, "Document the API");
    assert_eq!(after.task(doc).unwrap().task.parent, Some(s.f.site));

    let after_raise = s.folds(
        s.f.tech,
        &raise("The nav overlaps the hero", Some(s.f.site), &[]),
    );
    let bug = opened(&after_raise, "The nav overlaps the hero");
    let mut s2 = scene();
    s2.state = after_raise;
    let give = |to| ToolCall::Delegate {
        to,
        task: Delegated::Raised(bug),
        effort: Effort::Low,
        priority: Default::default(),
        models: vec![],
        size: None,
        fresh: false,
    };
    let why = s2.refused(s2.f.product, &give(worker.clone()));
    assert!(why.contains("not part of a task you hold"), "{why}");
    s2.folds(s2.f.tech, &give(Delegatee::Child(s2.f.frontend)));
}

#[test]
fn the_lead_takes_up_work_at_the_top_or_under_finished_work_only() {
    let mut s = with_sections();
    s.state = s.folds(s.f.lead, &raise("Gift cards", Some(s.f.brief), &[]));
    let gift = opened(&s.state, "Gift cards");
    let why = s.refused(s.f.lead, &ToolCall::StartTask { task: gift });
    assert!(why.contains("not finished"), "{why}");
    let why = s.refused(s.f.tech, &ToolCall::StartTask { task: gift });
    assert!(why.contains("only the project lead"), "{why}");
    s.state = s.folds(
        s.f.lead,
        &raise("Waitlist", None, &["specs/brd.md#waitlist"]),
    );
    let epic = opened(&s.state, "Waitlist");
    let to_lead = ToolCall::Delegate {
        to: Delegatee::Child(s.f.tech),
        task: Delegated::Raised(epic),
        effort: Effort::Low,
        priority: Default::default(),
        models: vec![],
        size: None,
        fresh: false,
    };
    assert!(s.refused(s.f.lead, &to_lead).contains("`start_task`"));
    s.folds(s.f.lead, &ToolCall::StartTask { task: epic });
}

#[test]
fn a_scheduled_delegation_goes_under_the_schedulers_task() {
    let s = scene();
    let worker_job = ToolCall::Schedule {
        when: Schedule::Once {
            at: s.clock.now() + Duration::from_secs(60),
        },
        does: JobRequest::Delegate {
            to: s.f.migrations,
            title: "Vacuum the table".into(),
            ask: "Nightly.".into(),
            effort: Effort::Low,
        },
    };
    assert!(
        s.refused(s.f.backend, &worker_job)
            .contains("only managers")
    );
    let manager_job = ToolCall::Schedule {
        when: Schedule::Once {
            at: s.clock.now() + Duration::from_secs(60),
        },
        does: JobRequest::Delegate {
            to: s.f.backend,
            title: "Vacuum the table".into(),
            ask: "Nightly.".into(),
            effort: Effort::Low,
        },
    };
    let after = s.folds(s.f.tech, &manager_job);
    let parent = after.jobs().find_map(|j| match &j.job.does {
        x100_core::job::ProjectJob::Delegate { parent, title, .. }
            if title == "Vacuum the table" =>
        {
            *parent
        }
        _ => None,
    });
    assert_eq!(parent, Some(s.f.site));
}

#[test]
fn tasks_at_any_level_link_to_several_spec_headings_and_can_update_links() {
    let mut s = scene();
    s.with_spec(
        "specs/brd.md",
        "# BRD\n## Goals\n### BRD-1: Fast local checkout\n### BRD-2: Offline cart\n",
    );
    s.with_spec(
        "specs/prd.md",
        "# PRD\n## Checkout\n### PRD-1: Single-step form\n## Cart\n### PRD-2: Local storage cart\n",
    );
    s.with_spec(
        "specs/add.md",
        "# ADD\n## Storage\n### ADD-1: IndexedDB cart store\n### ADD-2: Checkout API\n",
    );

    let epic_call = raise(
        "Checkout & cart",
        None,
        &[
            "specs/brd.md#brd-1",
            "specs/prd.md#prd-2-local-storage-cart",
        ],
    );
    s.state = s.folds(s.f.lead, &epic_call);
    let epic = opened(&s.state, "Checkout & cart");
    assert_eq!(
        s.state.task(epic).unwrap().task.specs,
        [
            link("specs/brd.md#brd-1"),
            link("specs/prd.md#prd-2-local-storage-cart")
        ],
        "each link is stored as written, by code or by the whole anchor"
    );

    let why = s.refused(s.f.lead, &raise("Bad link", None, &["specs/brd.md#brd-99"]));
    assert!(
        why.contains("`specs/brd.md#brd-99`") && why.contains("`#brd-1-fast-local-checkout`"),
        "a link to no heading is refused with the nearest ones: {why}"
    );

    s.state = s.folds(s.f.lead, &ToolCall::StartTask { task: epic });
    let story_call = ToolCall::Delegate {
        to: Delegatee::Child(s.f.tech),
        task: Delegated::New {
            title: "Build offline cart store".into(),
            ask: "Implement local cart persistence.".into(),
            attachments: vec![],
            parent: Some(epic),
            specs: vec![link("specs/prd.md#prd-2"), link("specs/add.md#add-1")],
            codebases: vec![],
        },
        effort: Effort::Medium,
        priority: Default::default(),
        models: vec![],
        size: None,
        fresh: false,
    };
    s.state = s.folds(s.f.lead, &story_call);
    let story = opened(&s.state, "Build offline cart store");
    assert_eq!(s.state.task(story).unwrap().task.specs.len(), 2);

    let relink = ToolCall::UpdateTask {
        task: story,
        progress: Some(Progress {
            note: "Now also covers checkout API".into(),
            done: Some(Percent::new(20).unwrap()),
        }),
        effort: None,
        specs: Some(vec![link("specs/add.md#add-1"), link("specs/add.md#add-2")]),
    };
    s.state = s.folds(s.f.tech, &relink);
    assert_eq!(
        s.state.task(story).unwrap().task.specs,
        [link("specs/add.md#add-1"), link("specs/add.md#add-2")]
    );

    let clear_epic = ToolCall::UpdateTask {
        task: epic,
        progress: Some(Progress {
            note: "Trying to clear links".into(),
            done: None,
        }),
        effort: None,
        specs: Some(vec![]),
    };
    let why = s.refused(s.f.lead, &clear_epic);
    assert!(why.contains("at least one spec heading"), "{why}");
}

#[test]
fn a_manager_relinks_a_task_it_handed_on_whole_and_the_holder_keeps_its_progress() {
    let mut s = scene();
    s.with_spec(
        "specs/arch.md",
        "# Architecture\n## ARCH-7: Event log\n## ARCH-8: Sandbox\n",
    );
    s.state = s.folds(
        s.f.lead,
        &ToolCall::Delegate {
            to: Delegatee::Child(s.f.tech),
            task: Delegated::New {
                title: "Hand me this".into(),
                ask: "Do it.".into(),
                attachments: vec![],
                parent: None,
                specs: vec![link("specs/arch.md#arch-7")],
                codebases: vec![],
            },
            effort: Effort::Medium,
            priority: Default::default(),
            models: vec![],
            size: None,
            fresh: false,
        },
    );
    let task = opened(&s.state, "Hand me this");
    s.state = s.folds(
        s.f.tech,
        &ToolCall::Delegate {
            to: Delegatee::Child(s.f.frontend),
            task: Delegated::Held(task),
            effort: Effort::Low,
            priority: Default::default(),
            models: vec![],
            size: None,
            fresh: false,
        },
    );
    let note = Progress {
        note: "Frontend's own note.".into(),
        done: Some(Percent::new(30).unwrap()),
    };
    s.state = s.folds(
        s.f.frontend,
        &ToolCall::UpdateTask {
            task,
            progress: Some(note),
            effort: None,
            specs: None,
        },
    );

    let relink = ToolCall::UpdateTask {
        task,
        progress: Some(Progress {
            note: "Tech's note, not recorded.".into(),
            done: None,
        }),
        effort: None,
        specs: Some(vec![link("specs/arch.md#arch-8")]),
    };
    s.state = s.folds(s.f.tech, &relink);
    let rec = s.state.task(task).unwrap();
    assert_eq!(rec.task.specs, [link("specs/arch.md#arch-8")]);
    assert_eq!(
        rec.progress.as_ref().map(|p| p.note.as_str()),
        Some("Frontend's own note."),
        "the holder's note stands"
    );

    let why = s.refused(s.f.backend, &relink);
    assert!(why.contains("not yours"), "{why}");
    let why = s.refused(s.f.product, &relink);
    assert!(
        why.contains("not yours") || why.contains("not in progress"),
        "{why}"
    );

    s.with_spec("specs/arch.md", "# Architecture\n## ARCH-7: Event log\n");
    let add = |links: Vec<x100_core::spec::SpecLink>| ToolCall::UpdateTask {
        task,
        progress: None,
        effort: None,
        specs: Some(links),
    };
    let kept = add(vec![
        link("specs/arch.md#arch-8"),
        link("specs/arch.md#arch-7"),
    ]);
    s.state = s.folds(s.f.tech, &kept);
    assert_eq!(
        s.state.task(task).unwrap().task.specs,
        [link("specs/arch.md#arch-8"), link("specs/arch.md#arch-7")],
        "a link main lost since is kept when another is added"
    );
    let why = s.refused(
        s.f.tech,
        &add(vec![
            link("specs/arch.md#arch-8"),
            link("specs/arch.md#arch-9"),
        ]),
    );
    assert!(
        why.contains("#arch-9"),
        "a new link is still checked: {why}"
    );
}

#[test]
fn evidence_comments_share_the_task_thread_and_a_standalone_file_takes_none() {
    use x100_core::evidence::Evidence;
    use x100_core::file::{ContentHash, FileRef};
    use x100_core::id::FileId;
    use x100_core::party::Actor;

    let mut s = scene();
    let ev_file = FileId::from_u128(999);
    let seq = s.state.seq().unwrap().0 + 1;
    s.state
        .apply(&Envelope {
            seq: Seq(seq),
            at: s.clock.now(),
            by: Actor::Agent(s.f.frontend),
            event: x100_core::event::ProjectEvent::FileAdded(FileRef {
                id: ev_file,
                name: "landing.gif".into(),
                media_type: "image/gif".into(),
                size: 12,
                hash: ContentHash("sha256:ev".into()),
                added_by: Party::Agent(s.f.frontend),
                attached_to: None,
                evidence: Some(Evidence {
                    task: s.f.landing,
                    of: "index.html".into(),
                    steps: vec![],
                }),
            }),
        })
        .unwrap();
    let (_, _, ev_events) = crate::comments::post(
        &s.state,
        &s.clock,
        Party::Builder,
        Target::File(ev_file),
        "Button spacing looks tight.",
        None,
        None,
        &[],
        &[],
    )
    .expect("evidence comment redirects to task thread");
    assert!(ev_events.iter().any(|(_, e)| matches!(
        e,
        x100_core::event::ProjectEvent::Commented(c) if c.on == Target::Task(s.f.landing)
    )));

    let file_err = crate::comments::post(
        &s.state,
        &s.clock,
        Party::Builder,
        Target::File(s.f.sketch),
        "Standalone file comment",
        None,
        None,
        &[],
        &[],
    )
    .unwrap_err();
    assert!(file_err.contains("only allowed on tasks"), "{file_err}");
}

#[test]
fn task_comments_alert_assignee_supervisor_and_mentions_bidirectionally() {
    let s = scene();
    let (id, _, events) = crate::comments::post(
        &s.state,
        &s.clock,
        Party::Agent(s.f.backend),
        Target::Task(s.f.api),
        "Need @Frontend to check the response schema before I report.",
        None,
        None,
        &[],
        &[],
    )
    .expect("comment succeeds");
    let alerted: Vec<_> = events
        .iter()
        .filter_map(|(_, e)| match e {
            x100_core::event::ProjectEvent::Agent {
                agent,
                event:
                    x100_core::agent::AgentEvent::Delivered {
                        what: InboxItem::Comment { comment, .. },
                        ..
                    },
            } if *comment == id => Some(*agent),
            _ => None,
        })
        .collect();
    assert!(
        !alerted.contains(&s.f.tech),
        "the reviewer is not woken by rework comments: {alerted:?}"
    );
    assert!(
        alerted.contains(&s.f.frontend),
        "mention alerted: {alerted:?}"
    );
    assert!(
        !alerted.contains(&s.f.backend),
        "author not alerted: {alerted:?}"
    );
}

#[test]
fn review_discard_closes_task_without_merge_and_update_project_settings_is_tier1() {
    let mut s = scene();
    s.state = s.folds(
        s.f.backend,
        &ToolCall::Report {
            task: s.f.api,
            outcome: x100_core::tool::AgentOutcome::Completed,
            summary: "Strategy A result: 120ms".into(),
            no_evidence: None,
            evidence: vec![],
            coverage: Vec::new(),
        },
    );
    let discard_call = ToolCall::Review {
        task: s.f.api,
        verdict: x100_core::task::Verdict::Discard {
            reason: "Strategy B was faster (80ms).".into(),
        },
    };
    let plan = s.call(s.f.tech, &discard_call).expect("discard allowed");
    assert!(plan.merge.is_none(), "discard must not trigger a merge");
    let after = s.folds(s.f.tech, &discard_call);
    let rec = after.task(s.f.api).unwrap();
    assert!(matches!(
        rec.state,
        x100_core::task::TaskState::Cancelled(Some(_), Some(_))
    ));
    assert_eq!(
        rec.discarded.as_deref(),
        Some("Strategy B was faster (80ms).")
    );

    let update = ToolCall::UpdateProjectSettings {
        name: Some("Fernleaf v2".into()),
        intent: None,
        preview: Some("http://127.0.0.1:4173".into()),
        remote_repo: None,
    };
    assert!(s.refused(s.f.backend, &update).contains("only managers"));
    let updated = s.folds(s.f.tech, &update);
    assert_eq!(updated.project().unwrap().name(), "Fernleaf v2");
    assert_eq!(
        updated.project().unwrap().preview.as_deref(),
        Some("http://127.0.0.1:4173")
    );
}

#[test]
fn a_team_lead_hands_a_task_it_holds_with_nothing_under_it_to_its_own_worker() {
    let mut s = scene();
    let polish = Delegated::New {
        title: "Polish the footer".into(),
        ask: "Do it.".into(),
        attachments: vec![],
        parent: Some(s.f.brief),
        specs: vec![],
        codebases: vec![],
    };
    let to_tech = ToolCall::Delegate {
        to: Delegatee::Child(s.f.tech),
        task: polish,
        effort: Effort::Medium,
        priority: Default::default(),
        models: vec![],
        size: None,
        fresh: false,
    };
    s.state = s.folds(s.f.lead, &to_tech);
    let footer = opened(&s.state, "Polish the footer");
    let hand = |task, to| ToolCall::Delegate {
        to: Delegatee::Child(to),
        task: Delegated::Held(task),
        effort: Effort::Low,
        priority: Default::default(),
        models: vec![],
        size: None,
        fresh: false,
    };

    let why = s.refused(s.f.tech, &hand(s.f.site, s.f.frontend));
    assert!(why.contains("has tasks under it"), "{why}");
    let why = s.refused(s.f.lead, &hand(s.f.brief, s.f.tech));
    assert!(why.contains("has tasks under it"), "{why}");
    let why = s.refused(s.f.tech, &hand(s.f.api, s.f.frontend));
    assert!(why.contains("not yours"), "{why}");
    for other in [s.f.research, s.f.product] {
        let why = s.refused(s.f.tech, &hand(footer, other));
        assert!(why.contains("not one of your workers"), "{why}");
    }

    s.state = s.settles(s.f.tech, &hand(footer, s.f.frontend));
    let handed = s.state.task(footer).unwrap();
    assert_eq!(
        handed.task.parent,
        Some(s.f.brief),
        "no task opened under it"
    );
    assert!(handed.children.is_empty());
    let TaskState::Pending(a) = &handed.state else {
        panic!("Pending for Frontend: {:?}", handed.state);
    };
    assert_eq!(
        (a.delegator, a.assignee),
        (Party::Agent(s.f.tech), s.f.frontend)
    );
    let from = a
        .handed_from
        .as_deref()
        .expect("it keeps the project lead's assignment");
    assert_eq!(
        (from.delegator, from.assignee),
        (Party::Agent(s.f.lead), s.f.tech)
    );
    let open = |s: &ProjectState, agent| s.agent(agent).unwrap().open_tasks.contains(&footer);
    assert!(open(&s.state, s.f.frontend) && !open(&s.state, s.f.tech));
    assert!(
        s.state
            .agent(s.f.frontend)
            .unwrap()
            .items
            .values()
            .any(|i| *i == InboxItem::Task { task: footer }),
        "the worker is given the task"
    );

    let report = ToolCall::Report {
        task: footer,
        outcome: AgentOutcome::Completed,
        summary: "Footer polished.".into(),
        no_evidence: None,
        evidence: vec![],
        coverage: Vec::new(),
    };
    s.state = s.folds(s.f.frontend, &report);
    let accept = ToolCall::Review {
        task: footer,
        verdict: Verdict::Accept,
    };
    let why = s.refused(s.f.lead, &accept);
    assert!(why.contains("you did not delegate"), "{why}");
    let merge = s.call(s.f.tech, &accept).unwrap().merge.expect("a merge");
    assert_eq!(
        (merge.from, merge.builders),
        (s.f.frontend, false),
        "the worker's own branch lands on main"
    );

    let mut promoting = s.state.clone();
    let seq = promoting.seq().unwrap().0 + 1;
    promoting
        .apply(&Envelope {
            seq: Seq(seq),
            at: s.clock.now(),
            by: x100_core::party::Actor::Agent(s.f.tech),
            event: x100_core::event::ProjectEvent::Task {
                task: footer,
                event: x100_core::task::TaskEvent::Reviewed(Verdict::Accept),
            },
        })
        .expect("the accept folds");
    let landed = crate::tools::merged(
        &promoting,
        &s.clock,
        &merge,
        x100_core::id::ActionId::from_u128(0xa1),
        Ok(x100_core::git::CommitId("0".repeat(40))),
    );
    assert!(
        !landed.iter().any(|(_, e)| matches!(
            e,
            x100_core::event::ProjectEvent::Agent {
                event: x100_core::agent::AgentEvent::Delivered { .. },
                ..
            }
        )),
        "{landed:?}"
    );
    s.state = s.folds(s.f.tech, &accept);
    let done = s.state.task(footer).unwrap();
    assert!(
        matches!(&done.state, TaskState::Done(a, _) if a.assignee == s.f.frontend),
        "{:?}",
        done.state
    );
    assert!(!open(&s.state, s.f.tech) && !open(&s.state, s.f.frontend));
    assert!(
        !s.state
            .agent(s.f.lead)
            .unwrap()
            .items
            .values()
            .any(|i| *i == InboxItem::Report { task: footer })
    );
}

#[test]
fn discarding_planned_work_requires_a_manager_with_the_branch() {
    let mut s = with_sections();
    let project_lead = s.f.lead;
    s.state = s.folds(
        project_lead,
        &raise("Outside Tech", None, &["specs/brd.md#waitlist"]),
    );
    let outside = opened(&s.state, "Outside Tech");
    let discard = |task, reason: &str| ToolCall::CancelTask {
        task,
        reason: reason.to_owned(),
    };
    assert!(
        s.refused(s.f.backend, &discard(outside, "Obsolete"))
            .contains("only managers")
    );
    assert!(
        s.refused(s.f.tech, &discard(outside, "Obsolete"))
            .contains("outside your branches")
    );
    assert!(
        s.refused(project_lead, &discard(outside, "  "))
            .contains("say why")
    );
    assert!(
        s.refused(project_lead, &discard(s.f.site, "Obsolete"))
            .contains("cancel it first")
    );

    s.state = s.folds(s.f.tech, &raise("Tech's suggestion", Some(s.f.site), &[]));
    let inside = opened(&s.state, "Tech's suggestion");
    s.state = s.folds(s.f.tech, &discard(inside, "  Superseded  "));
    let rec = s.state.task(inside).unwrap();
    assert_eq!(rec.state, TaskState::Cancelled(None, None));
    assert_eq!(rec.discarded.as_deref(), Some("Superseded"));
    assert!(
        s.refused(project_lead, &discard(inside, "Again"))
            .contains("Cancelled")
    );
    assert!(
        s.refused(project_lead, &raise("Invisible work", Some(inside), &[]))
            .contains("cancelled")
    );
}

#[test]
fn a_planned_parent_cancelled_takes_its_pending_children_and_wakes_nobody() {
    let mut s = with_sections();
    let project_lead = s.f.lead;
    s.state = s.folds(s.f.tech, &raise("Planned branch", Some(s.f.site), &[]));
    let parent = opened(&s.state, "Planned branch");
    s.state = s.folds(
        s.f.tech,
        &delegate_under(s.f.backend, "Live child", Some(parent)),
    );
    let child = opened(&s.state, "Live child");
    assert!(matches!(
        s.state.task(child).unwrap().state,
        TaskState::Pending(_)
    ));
    let plan = s
        .call(
            project_lead,
            &ToolCall::CancelTask {
                task: parent,
                reason: "Superseded".into(),
            },
        )
        .expect("cancelled");
    let cancelled: Vec<_> = plan
        .events
        .iter()
        .filter_map(|(_, e)| match e {
            x100_core::event::ProjectEvent::Task {
                task,
                event: TaskEvent::Cancelled { .. },
            } => Some(*task),
            _ => None,
        })
        .collect();
    assert_eq!(cancelled, [parent, child]);
    assert!(
        !plan.events.iter().any(|(_, e)| matches!(
            e,
            x100_core::event::ProjectEvent::Agent {
                event: x100_core::agent::AgentEvent::Delivered { .. },
                ..
            }
        )),
        "nobody had started either"
    );
}

#[test]
fn only_the_builder_can_cancel_or_size_a_persons_task_including_under_a_parent() {
    use x100_core::builder_edit::{IssueFields, PersonAssignment};
    use x100_core::event::ProjectEvent;
    use x100_core::party::Actor;
    let mut s = with_sections();
    let project_lead = s.f.lead;
    s.state = s.folds(
        project_lead,
        &raise("Parent", None, &["specs/brd.md#waitlist"]),
    );
    let parent = opened(&s.state, "Parent");
    s.state = s.folds(project_lead, &raise("Person's work", Some(parent), &[]));
    let task = opened(&s.state, "Person's work");
    let mut state = s.state.clone();
    let mut seq = state.seq().unwrap().0;
    s.append(
        &mut state,
        &mut seq,
        vec![(
            Actor::Builder,
            ProjectEvent::BuilderTaskEdited {
                task,
                request_id: None,
                fields: IssueFields {
                    assignee: Some(PersonAssignment::Builder),
                    ..Default::default()
                },
            },
        )],
        false,
    );
    s.state = state;
    for id in [parent, task] {
        assert!(
            s.refused(
                project_lead,
                &ToolCall::CancelTask {
                    task: id,
                    reason: "Closed".into()
                }
            )
            .contains("assigned to the builder")
        );
    }
    let size = x100_core::size::Size::new(3).unwrap();
    assert!(
        s.refused(
            project_lead,
            &ToolCall::SetTaskSize {
                task,
                size,
                why: "Estimated".into()
            }
        )
        .contains("assigned to the builder")
    );
    for event in [
        TaskEvent::Cancelled {
            reason: "Closed".into(),
        },
        TaskEvent::SizeSet {
            size,
            why: "Estimated".into(),
        },
    ] {
        let e = Envelope {
            seq: Seq(seq + 1),
            at: s.clock.now(),
            by: Actor::Agent(project_lead),
            event: ProjectEvent::Task { task, event },
        };
        assert!(s.state.clone().apply(&e).is_err());
    }
    let events =
        crate::tools::curate::cancel_events(&s.state, &s.clock, Actor::Builder, parent, "Closed")
            .unwrap();
    let mut state = s.state.clone();
    s.append(&mut state, &mut seq, events, false);
    assert!(state.task(task).unwrap().state.is_finished());
}

#[test]
fn reopening_cancelled_agent_work_drops_the_old_assignment_and_slot() {
    use x100_core::builder_edit::{IssueFields, PersonAssignment};
    use x100_core::event::ProjectEvent;
    use x100_core::party::Actor;
    let s = with_sections();
    let mut state = s.folds(
        s.f.tech,
        &delegate_under(s.f.backend, "Queued work", Some(s.f.site)),
    );
    let task = opened(&state, "Queued work");
    let mut seq = state.seq().unwrap().0;
    let assign = ProjectEvent::BuilderTaskEdited {
        task,
        request_id: None,
        fields: IssueFields {
            assignee: Some(PersonAssignment::Builder),
            ..Default::default()
        },
    };
    assert!(
        state
            .clone()
            .apply(&Envelope {
                seq: Seq(seq + 1),
                at: s.clock.now(),
                by: Actor::Builder,
                event: assign.clone()
            })
            .is_err()
    );
    let events =
        crate::tools::curate::cancel_events(&state, &s.clock, Actor::Builder, task, "Closing")
            .unwrap();
    s.append(&mut state, &mut seq, events, false);
    s.append(
        &mut state,
        &mut seq,
        vec![
            (Actor::Builder, assign),
            (
                Actor::Builder,
                ProjectEvent::Task {
                    task,
                    event: TaskEvent::BuilderReopened,
                },
            ),
        ],
        false,
    );
    let r = state.task(task).unwrap();
    assert!(matches!(r.state, TaskState::Open));
    assert!(r.assigned_to_builder && r.scheduled.is_none());
}
