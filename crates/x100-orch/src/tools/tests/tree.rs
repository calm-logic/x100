//! The tree's rules as the tools keep them: work at the top names a part of a spec, delegated
//! work goes under the delegator's own, a worker's steps are not tasks, and the chief takes up the
//! builder's work itself.

use x100_core::comment::Target;
use x100_core::inbox::InboxItem;
use x100_core::party::Party;
use x100_core::spec::{SpecKind, SpecPart, SpecStatus};
use x100_core::task::{Level, TaskEvent, TaskState};

use super::*;

fn raise(title: &str, parent: Option<TaskId>, serves: Option<SpecPart>) -> ToolCall {
    ToolCall::RaiseTask {
        title: title.into(),
        ask: "Do it.".into(),
        part: None,
        attachments: vec![],
        parent,
        serves,
        spec_links: vec![],
        spec_ids: vec![],
        codebases: vec![],
        size: None,
    }
}

fn brd(section: Option<&str>) -> Option<SpecPart> {
    Some(SpecPart {
        spec: SpecKind::Brd,
        section: section.map(Into::into),
        item: None,
    })
}

fn delegate_under(to: AgentId, title: &str, parent: Option<TaskId>) -> ToolCall {
    ToolCall::Delegate {
        to: Delegatee::Child(to),
        task: Delegated::New {
            title: title.into(),
            ask: "Do it.".into(),
            attachments: vec![],
            parent,
            spec_links: vec![],
            spec_ids: vec![],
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

/// The scene with a BRD that has sections.
fn with_sections() -> Scene {
    let mut s = scene();
    let brd = ToolCall::WriteSpec {
        spec: SpecKind::Brd,
        status: SpecStatus::Draft,
        body: "# BRD\n## Waitlist\nThe form.\n## Plant catalogue\nEvery plant.\n".into(),
    };
    s.state = s.folds(s.f.ceo, &brd);
    s
}

#[test]
fn a_new_projects_chief_can_form_a_team_and_delegate_its_first_task() {
    let mut s = scene();
    let ceo = s.f.ceo;
    s.state = ProjectState::fold(&s.f.log[..2]).unwrap();
    assert!(s.state.project().unwrap().code_dir.is_some());
    assert_eq!(s.state.tasks().count(), 0);
    s.state = s.folds(
        ceo,
        &ToolCall::FormTeam {
            leads: vec![LeadSpec {
                role: "Engineering".into(),
                charter: "Build the project.".into(),
                effort: EffortRange::FULL,
                budget: Money::from_dollars(1),
            }],
        },
    );
    let lead = s.state.children(ceo)[0];
    s.state = s.folds(
        ceo,
        &ToolCall::WriteSpec {
            spec: SpecKind::Brd,
            status: SpecStatus::Draft,
            body: "# Project\n## Launch\nShip it.".into(),
        },
    );
    s.state = s.folds(ceo, &raise("Launch", None, brd(Some("Launch"))));
    let epic = opened(&s.state, "Launch");
    s.state = s.folds(ceo, &ToolCall::StartTask { task: epic });
    s.state = s.folds(ceo, &delegate_under(lead, "Build it", Some(epic)));
    let task = s.state.task(opened(&s.state, "Build it")).unwrap();
    assert_eq!(task.state.assignment().unwrap().assignee, lead);
}

#[test]
fn a_request_becomes_an_epic_tied_to_a_spec_with_stories_under_it() {
    let mut s = with_sections();
    s.state = s.folds(
        s.f.ceo,
        &raise("The plant catalogue", None, brd(Some("plant  CATALOGUE"))),
    );
    let epic = opened(&s.state, "The plant catalogue");
    let rec = s.state.task(epic).unwrap();
    assert_eq!(rec.state, TaskState::Open, "planned until taken up");
    assert_eq!(
        rec.task.serves,
        brd(Some("Plant catalogue")),
        "the link keeps the heading as the spec writes it"
    );

    s.state = s.folds(s.f.ceo, &ToolCall::StartTask { task: epic });
    let a = s
        .state
        .task(epic)
        .unwrap()
        .state
        .assignment()
        .unwrap()
        .clone();
    assert_eq!((a.delegator, a.assignee), (Party::Builder, s.f.ceo));

    // The chief now holds two of the builder's tasks, so it names the one a story is part of.
    let story = delegate_under(s.f.tech, "Browse plants", None);
    assert!(s.refused(s.f.ceo, &story).contains("more than one task"));
    s.state = s.folds(
        s.f.ceo,
        &delegate_under(s.f.tech, "Browse plants", Some(epic)),
    );
    s.state = s.folds(
        s.f.ceo,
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
    let why = s.refused(s.f.ceo, &raise("Dark mode", None, None));
    assert!(why.contains("specs it serves"), "{why}");
    assert!(
        why.contains("`spec_links`") && why.contains("`serves`") && why.contains("`parent`"),
        "{why}"
    );

    let why = s.refused(s.f.ceo, &raise("Dark mode", None, brd(Some("Themes"))));
    assert!(
        why.contains("no section \"Themes\"") && why.contains("\"Plant catalogue\""),
        "the refusal lists the headings there are: {why}"
    );
    let why = s.refused(s.f.ceo, &raise("Dark mode", None, brd(None)));
    assert!(why.contains("Name the section"), "{why}");

    let why = s.refused(s.f.tech, &raise("Dark mode", None, brd(Some("Waitlist"))));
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
fn workers_cannot_raise_tasks_and_leads_raise_under_existing_work() {
    let s = scene();
    let step = raise("Write the handler", Some(s.f.api), None);
    let why = s.refused(s.f.backend, &step);
    assert!(
        why.contains("only managers") && why.contains("raise tasks"),
        "{why}"
    );
    assert!(why.contains("`update_task`"), "{why}");

    let worker_bug = raise("The nav overlaps the hero", Some(s.f.site), None);
    let why = s.refused(s.f.backend, &worker_bug);
    assert!(
        why.contains("only managers") && why.contains("raise tasks"),
        "{why}"
    );

    // A lead raises a task under an epic held by the chief: the chief gets InboxItem::Raised.
    let lead_idea = raise("Add analytics", Some(s.f.brief), None);
    let after = s.folds(s.f.tech, &lead_idea);
    let raised = opened(&after, "Add analytics");
    assert_eq!(after.task(raised).unwrap().task.parent, Some(s.f.brief));
    let ceo = after.agent(s.f.ceo).unwrap();
    assert!(
        ceo.items
            .values()
            .any(|i| *i == InboxItem::Raised { task: raised }),
        "Chief holds the epic, so it hears of the task raised under it"
    );
    assert_eq!(after.comment_route(Target::Task(raised)), Some(s.f.ceo));
}

/// Workers cannot raise tasks even under a task below their own work.
#[test]
fn a_workers_step_under_a_task_below_its_own_work_is_refused() {
    let mut s = scene();
    s.state = s.folds(s.f.tech, &raise("Rate-limit the API", Some(s.f.api), None));
    let below = opened(&s.state, "Rate-limit the API");
    let why = s.refused(s.f.backend, &raise("Write the limiter", Some(below), None));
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
            spec_links: vec![],
            spec_ids: vec![],
            codebases: vec![],
        },
        effort: Effort::Low,
        priority: Default::default(),
        models: vec![],
        size: None,
        fresh: false,
    };
    // Non-manager workers cannot delegate (Rule 7).
    let why_worker = s.refused(s.f.backend, &call(None));
    assert!(why_worker.contains("only managers"), "{why_worker}");
    // Tech holds `site` (and its branch), not Product's `prd` task.
    let why = s.refused(s.f.tech, &call(Some(s.f.prd)));
    assert!(why.contains("not part of a task you hold"), "{why}");
    let after = s.folds(s.f.tech, &call(None));
    let doc = opened(&after, "Document the API");
    assert_eq!(after.task(doc).unwrap().task.parent, Some(s.f.site));

    // A raised task is handed out only by whoever holds the task above it.
    let after_raise = s.folds(
        s.f.tech,
        &raise("The nav overlaps the hero", Some(s.f.site), None),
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
fn the_chief_takes_up_work_at_the_top_or_under_finished_work_only() {
    let mut s = with_sections();
    // Under the epic in progress, a planned task is the chief's to delegate, not to take up.
    s.state = s.folds(s.f.ceo, &raise("Gift cards", Some(s.f.brief), None));
    let gift = opened(&s.state, "Gift cards");
    let why = s.refused(s.f.ceo, &ToolCall::StartTask { task: gift });
    assert!(why.contains("not finished"), "{why}");
    // A lead cannot take up the builder's work at all.
    let why = s.refused(s.f.tech, &ToolCall::StartTask { task: gift });
    assert!(why.contains("only the project lead"), "{why}");
    // A planned epic cannot be given to a lead whole: the chief takes it up first.
    s.state = s.folds(s.f.ceo, &raise("Waitlist", None, brd(Some("Waitlist"))));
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
    assert!(s.refused(s.f.ceo, &to_lead).contains("`start_task`"));
    s.folds(s.f.ceo, &ToolCall::StartTask { task: epic });
}

#[test]
fn a_scheduled_delegation_goes_under_the_schedulers_task() {
    let s = scene();
    // Non-manager workers cannot schedule delegated tasks (Rule 7).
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
fn read_spec_returns_headings_items_and_body_or_unwritten() {
    let mut s = scene();
    let empty = ProjectState::fold(&s.f.log[..1]).unwrap();
    let mut fresh = scene();
    fresh.state = empty;
    let unwritten = fresh
        .call(
            fresh.f.ceo,
            &ToolCall::ReadSpec {
                spec: SpecKind::Prd,
            },
        )
        .unwrap();
    let v: serde_json::Value = serde_json::from_str(unwritten.reply.as_deref().unwrap()).unwrap();
    assert_eq!(v["written"], false);

    s.state = s.folds(
        s.f.ceo,
        &ToolCall::WriteSpec {
            spec: SpecKind::Prd,
            status: SpecStatus::Draft,
            body: "# Product spec\n## Checkout\n- PRD-1: One-page checkout\n- PRD-2: Saved cards\n"
                .into(),
        },
    );
    let read = s
        .call(
            s.f.tech,
            &ToolCall::ReadSpec {
                spec: SpecKind::Prd,
            },
        )
        .unwrap();
    let v: serde_json::Value = serde_json::from_str(read.reply.as_deref().unwrap()).unwrap();
    assert_eq!(v["written"], true);
    assert_eq!(v["headings"][1], "Checkout");
    assert_eq!(v["items"][0]["code"], "PRD-1");
    assert_eq!(v["items"][0]["section"], "Checkout");
    assert_eq!(v["items"][1]["code"], "PRD-2");
    assert!(v["body"].as_str().unwrap().contains("One-page checkout"));
}

#[test]
fn tasks_at_any_level_link_to_multiple_spec_line_items_and_can_update_links() {
    let mut s = scene();
    s.state = s.folds(
        s.f.ceo,
        &ToolCall::WriteSpec {
            spec: SpecKind::Brd,
            status: SpecStatus::Approved,
            body: "# BRD\n## Goals\n- BRD-1: Fast local checkout\n- BRD-2: Offline cart\n".into(),
        },
    );
    s.state = s.folds(
        s.f.ceo,
        &ToolCall::WriteSpec {
            spec: SpecKind::Prd,
            status: SpecStatus::Draft,
            body: "# PRD\n## Checkout\n- PRD-1: Single-step form\n## Cart\n- PRD-2: Local storage cart\n"
                .into(),
        },
    );
    s.state = s.folds(
        s.f.ceo,
        &ToolCall::WriteSpec {
            spec: SpecKind::Add,
            status: SpecStatus::Draft,
            body: "# ADD\n## Storage\n- ADD-1: IndexedDB cart store\n- ADD-2: Checkout API\n"
                .into(),
        },
    );

    // Raise an epic linking to two items across BRD and PRD by code alone (section auto-filled).
    let epic_call = ToolCall::RaiseTask {
        title: "Checkout & cart".into(),
        ask: "Deliver fast checkout and offline cart.".into(),
        part: None,
        attachments: vec![],
        parent: None,
        serves: None,
        spec_links: vec![
            SpecPart {
                spec: SpecKind::Brd,
                section: None,
                item: Some("BRD-1".into()),
            },
            SpecPart {
                spec: SpecKind::Prd,
                section: None,
                item: Some("PRD-2".into()),
            },
        ],
        spec_ids: vec![],
        codebases: vec![],
        size: None,
    };
    s.state = s.folds(s.f.ceo, &epic_call);
    let epic = opened(&s.state, "Checkout & cart");
    let rec = s.state.task(epic).unwrap();
    assert_eq!(
        rec.spec_links(),
        vec![
            SpecPart {
                spec: SpecKind::Brd,
                section: Some("Goals".into()),
                item: Some("BRD-1: Fast local checkout".into()),
            },
            SpecPart {
                spec: SpecKind::Prd,
                section: Some("Cart".into()),
                item: Some("PRD-2: Local storage cart".into()),
            },
        ]
    );

    // An unknown line item does not refuse the task: it is raised with the reference kept for
    // correction, and a top-level task cannot be taken up until it is linked.
    let bad = ToolCall::RaiseTask {
        title: "Bad link".into(),
        ask: "Do it.".into(),
        part: None,
        attachments: vec![],
        parent: None,
        serves: None,
        spec_links: vec![SpecPart {
            spec: SpecKind::Brd,
            section: None,
            item: Some("BRD-99".into()),
        }],
        spec_ids: vec![],
        codebases: vec![],
        size: None,
    };
    let plan = s
        .call(s.f.ceo, &bad)
        .expect("raised with the link left open");
    let reply: serde_json::Value = serde_json::from_str(plan.reply.as_deref().unwrap()).unwrap();
    assert_eq!(reply["unresolved"][0], "BRD-99", "{reply}");
    let kept = plan
        .events
        .iter()
        .find_map(|(_, e)| match e {
            x100_core::event::ProjectEvent::TaskOpened { task, .. } => Some(task.clone()),
            _ => None,
        })
        .expect("a task is opened");
    assert!(kept.ask.contains("\"BRD-99\""), "{}", kept.ask);
    assert!(kept.serves.is_none() && kept.spec_ids.is_empty());

    // Take up the epic and delegate a story linked to PRD and ADD items.
    s.state = s.folds(s.f.ceo, &ToolCall::StartTask { task: epic });
    let story_call = ToolCall::Delegate {
        to: Delegatee::Child(s.f.tech),
        task: Delegated::New {
            title: "Build offline cart store".into(),
            ask: "Implement local cart persistence.".into(),
            attachments: vec![],
            parent: Some(epic),
            spec_links: vec![
                SpecPart {
                    spec: SpecKind::Prd,
                    section: None,
                    item: Some("PRD-2".into()),
                },
                SpecPart {
                    spec: SpecKind::Add,
                    section: Some("Storage".into()),
                    item: Some("ADD-1".into()),
                },
            ],
            spec_ids: vec![],
            codebases: vec![],
        },
        effort: Effort::Medium,
        priority: Default::default(),
        models: vec![],
        size: None,
        fresh: false,
    };
    s.state = s.folds(s.f.ceo, &story_call);
    let story = opened(&s.state, "Build offline cart store");
    assert_eq!(s.state.task(story).unwrap().spec_links().len(), 2);

    // Update spec_links on the story via update_task.
    let relink = ToolCall::UpdateTask {
        task: story,
        progress: Progress {
            note: "Now also covers checkout API".into(),
            done: Some(Percent::new(20).unwrap()),
        },
        effort: None,
        spec_links: Some(vec![
            SpecPart {
                spec: SpecKind::Add,
                section: None,
                item: Some("ADD-1".into()),
            },
            SpecPart {
                spec: SpecKind::Add,
                section: None,
                item: Some("ADD-2".into()),
            },
        ]),
        spec_ids: None,
    };
    s.state = s.folds(s.f.tech, &relink);
    assert_eq!(
        s.state.task(story).unwrap().spec_links(),
        vec![
            SpecPart {
                spec: SpecKind::Add,
                section: Some("Storage".into()),
                item: Some("ADD-1: IndexedDB cart store".into()),
            },
            SpecPart {
                spec: SpecKind::Add,
                section: Some("Storage".into()),
                item: Some("ADD-2: Checkout API".into()),
            },
        ]
    );

    // Clearing all spec links on a top-level epic is refused.
    let clear_epic = ToolCall::UpdateTask {
        task: epic,
        progress: Progress {
            note: "Trying to clear links".into(),
            done: None,
        },
        effort: None,
        spec_links: Some(vec![]),
        spec_ids: None,
    };
    let why = s.refused(s.f.ceo, &clear_epic);
    assert!(
        why.contains("at least one spec section or line item"),
        "{why}"
    );
}

#[test]
fn spec_item_comments_route_to_chief_and_evidence_shares_task_thread() {
    use x100_core::evidence::Evidence;
    use x100_core::file::{ContentHash, FileRef};
    use x100_core::id::FileId;
    use x100_core::party::Actor;

    let mut s = scene();
    s.state = s.folds(
        s.f.ceo,
        &ToolCall::WriteSpec {
            spec: SpecKind::Prd,
            status: SpecStatus::Draft,
            body:
                "# PRD\n## Onboarding\n1. PRD-1: Magic link login\na) Invite teammates by email\n"
                    .into(),
        },
    );

    // Commenting on a numbered/coded item routes to Chief and canonicalizes to its key.
    let target = Target::SpecItem {
        spec: SpecKind::Prd,
        item: "PRD-1".into(),
    };
    let (id, _, events) = crate::comments::post(
        &s.state,
        &s.clock,
        Party::Builder,
        target.clone(),
        "Support passkeys too.",
        None,
        None,
        &[],
        &[],
    )
    .expect("spec item comment succeeds");
    assert_eq!(s.state.comment_route(target.clone()), Some(s.f.ceo));
    assert!(events.iter().any(|(_, e)| matches!(
        e,
        x100_core::event::ProjectEvent::Agent {
            agent,
            event: x100_core::agent::AgentEvent::Delivered {
                what: InboxItem::Comment { on, comment },
                ..
            }
        } if *agent == s.f.ceo && *on == target && *comment == id
    )));

    // Lettered item is also commentable, while unknown items are refused.
    let lettered = s
        .state
        .spec(SpecKind::Prd)
        .unwrap()
        .spec
        .items()
        .into_iter()
        .find(|i| i.marker == Some("a)"))
        .expect("lettered item parsed");
    let lettered_target = Target::SpecItem {
        spec: SpecKind::Prd,
        item: lettered.key(),
    };
    assert!(
        crate::comments::post(
            &s.state,
            &s.clock,
            Party::Builder,
            lettered_target,
            "Limit invites to 5.",
            None,
            None,
            &[],
            &[],
        )
        .is_ok()
    );
    assert!(
        crate::comments::post(
            &s.state,
            &s.clock,
            Party::Builder,
            Target::SpecItem {
                spec: SpecKind::Prd,
                item: "PRD-999".into(),
            },
            "Missing item",
            None,
            None,
            &[],
            &[],
        )
        .is_err()
    );

    // Fold the spec comment, revise the spec, and verify the thread survives the revision.
    let mut seq = s.state.seq().unwrap().0;
    for (by, event) in events {
        seq += 1;
        s.state
            .apply(&Envelope {
                seq: Seq(seq),
                at: s.clock.now(),
                by,
                event,
            })
            .unwrap();
    }
    s.state = s.folds(
        s.f.ceo,
        &ToolCall::WriteSpec {
            spec: SpecKind::Prd,
            status: SpecStatus::Approved,
            body: "# PRD\n## Onboarding\n1. PRD-1: Magic link and passkey login\n".into(),
        },
    );
    assert_eq!(s.state.thread(target).unwrap().len(), 1);

    // Commenting on an evidence file redirects into its task's shared thread.
    let ev_file = FileId::from_u128(999);
    seq = s.state.seq().unwrap().0 + 1;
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

    // Standalone non-evidence file comments are refused (Rule 1).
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
    assert!(file_err.contains("tasks and specifications"), "{file_err}");
}

#[test]
fn task_comments_alert_assignee_supervisor_and_mentions_bidirectionally() {
    let s = scene();
    // Assignee (backend) comments on its own task (`api`, delegated by `tech`) and @mentions `Frontend`.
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
    // The API is In review with changes requested, Backend's turn: its comment reaches Tech, its
    // reviewer, with its next report, not now. The @mentioned (frontend) is alerted; the author
    // (backend) is not.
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
    // Report `api` so `tech` can review it with `Verdict::Discard`.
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

    // Non-manager cannot call `update_project_settings`; manager can update Tier 1 fields.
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

/// A lead that holds a task with nothing under it hands the task itself to one of its workers,
/// rather than opening a single task under it. The worker reports to the lead, and once the lead
/// accepts, the task is back with the lead to report to the chief. A task with parts, a task the
/// lead does not hold, and an agent that is not the lead's own are refused.
#[test]
fn a_lead_hands_a_task_it_holds_with_nothing_under_it_to_its_own_worker() {
    let mut s = scene();
    let polish = Delegated::New {
        title: "Polish the footer".into(),
        ask: "Do it.".into(),
        attachments: vec![],
        parent: Some(s.f.brief),
        spec_links: vec![],
        spec_ids: vec![],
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
    s.state = s.folds(s.f.ceo, &to_tech);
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

    // Tech's story has tasks under it, so it goes out part by part.
    let why = s.refused(s.f.tech, &hand(s.f.site, s.f.frontend));
    assert!(why.contains("has tasks under it"), "{why}");
    // So does the chief's epic.
    let why = s.refused(s.f.ceo, &hand(s.f.brief, s.f.tech));
    assert!(why.contains("has tasks under it"), "{why}");
    // Backend holds the API task, so Tech does not hand it on.
    let why = s.refused(s.f.tech, &hand(s.f.api, s.f.frontend));
    assert!(why.contains("not yours"), "{why}");
    // Research is Product's worker, and Product is a peer, not Tech's.
    for other in [s.f.research, s.f.product] {
        let why = s.refused(s.f.tech, &hand(footer, other));
        assert!(why.contains("not one of your workers"), "{why}");
    }

    // Settled, as the desk does it: x100 starts Frontend on the Pending task.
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
        .expect("it keeps the chief's assignment");
    assert_eq!(
        (from.delegator, from.assignee),
        (Party::Agent(s.f.ceo), s.f.tech)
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

    // The worker's report is the lead's to review, not the chief's.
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
    let why = s.refused(s.f.ceo, &accept);
    assert!(why.contains("you did not delegate"), "{why}");
    let merge = s.call(s.f.tech, &accept).unwrap().merge.expect("a merge");
    assert_eq!(
        (merge.from, merge.builders),
        (s.f.frontend, false),
        "the worker's own branch lands on main"
    );

    // The merge landing tells the lead the task is back with it.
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
    // Its landing wakes nobody: Tech, which handed it on, reviewed it, and it is Done.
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
    // The chief, above Tech, is asked to review nothing.
    assert!(
        !s.state
            .agent(s.f.ceo)
            .unwrap()
            .items
            .values()
            .any(|i| *i == InboxItem::Report { task: footer })
    );
}

#[test]
fn discarding_planned_work_requires_a_manager_with_the_branch() {
    let mut s = with_sections();
    let chief = s.f.ceo;
    s.state = s.folds(chief, &raise("Outside Tech", None, brd(Some("Waitlist"))));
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
        s.refused(chief, &discard(outside, "  "))
            .contains("say why")
    );
    assert!(
        s.refused(chief, &discard(s.f.site, "Obsolete"))
            .contains("cancel it first")
    );

    s.state = s.folds(s.f.tech, &raise("Tech's suggestion", Some(s.f.site), None));
    let inside = opened(&s.state, "Tech's suggestion");
    s.state = s.folds(s.f.tech, &discard(inside, "  Superseded  "));
    let rec = s.state.task(inside).unwrap();
    assert_eq!(rec.state, TaskState::Cancelled(None, None));
    assert_eq!(rec.discarded.as_deref(), Some("Superseded"));
    assert!(
        s.refused(chief, &discard(inside, "Again"))
            .contains("Cancelled")
    );
    assert!(
        s.refused(chief, &raise("Invisible work", Some(inside), None))
            .contains("cancelled")
    );
}

#[test]
fn a_planned_parent_cancelled_takes_its_pending_children_and_wakes_nobody() {
    let mut s = with_sections();
    let chief = s.f.ceo;
    s.state = s.folds(s.f.tech, &raise("Planned branch", Some(s.f.site), None));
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
            chief,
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
    let chief = s.f.ceo;
    s.state = s.folds(chief, &raise("Parent", None, brd(Some("Waitlist"))));
    let parent = opened(&s.state, "Parent");
    s.state = s.folds(chief, &raise("Person's work", Some(parent), None));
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
                chief,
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
            chief,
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
            by: Actor::Agent(chief),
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
