use x100_core::comment::Target;
use x100_core::inbox::InboxItem;
use x100_core::party::Party;
use x100_core::task::{Level, TaskEvent, TaskState};

use super::*;

fn raise(title: &str, parent: Option<TaskId>, specs: &[&str]) -> ToolCall {
    ToolCall::Task(TaskOp::Raise {
        title: title.into(),
        ask: "Do it.".into(),
        part: None,
        attachments: vec![],
        parent,
        specs: specs.iter().map(|l| link(l)).collect(),
        codebases: vec![],
        size: None,
    })
}

fn delegate_under(title: &str, parent: Option<TaskId>) -> ToolCall {
    ToolCall::Delegate {
        reuse: None,
        name: None,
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
        image_generation: false,
        models: vec![],
        size: None,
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
fn a_new_projects_lead_can_delegate_its_first_task_to_a_fresh_agent() {
    let mut s = scene();
    let lead = s.f.lead;
    s.state = ProjectState::fold(&s.f.log[..2]).unwrap();
    assert!(s.state.project().unwrap().code_dir.is_some());
    assert_eq!(s.state.tasks().count(), 0);
    s.with_spec(BRD, "# Project\n## Launch\nShip it.");
    s.state = s.folds(lead, &raise("Launch", None, &["specs/brd.md#launch"]));
    let epic = opened(&s.state, "Launch");
    s.state = s.folds(lead, &delegate_under("Build it", Some(epic)));
    let task = s.state.task(opened(&s.state, "Build it")).unwrap();
    let assignee = task.state.assignment().unwrap().assignee;
    assert_eq!(s.state.agent(assignee).unwrap().name, "Build it");
    assert_eq!(s.state.children(lead), [assignee]);
}

#[test]
fn a_request_becomes_an_epic_tied_to_a_spec_with_stories_under_it() {
    let mut s = with_sections();
    s.state = s.settles(
        s.f.lead,
        &raise(
            "The plant catalogue",
            None,
            &["specs/brd.md#plant-catalogue"],
        ),
    );
    let epic = opened(&s.state, "The plant catalogue");
    let rec = s.state.task(epic).unwrap();
    assert!(
        matches!(rec.state, TaskState::Pending(_)),
        "the lead's at once"
    );
    assert_eq!(
        rec.task.specs,
        [link("specs/brd.md#plant-catalogue")],
        "the link is stored as written"
    );

    let a = s
        .state
        .task(epic)
        .unwrap()
        .state
        .assignment()
        .unwrap()
        .clone();
    assert_eq!((a.delegator, a.assignee), (Party::Builder, s.f.lead));

    let story = delegate_under("Browse plants", None);
    assert!(s.refused(s.f.lead, &story).contains("more than one task"));
    s.state = s.folds(s.f.lead, &delegate_under("Browse plants", Some(epic)));
    s.state = s.folds(s.f.lead, &delegate_under("Plant pages", Some(epic)));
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
    assert!(
        why.contains("such as `specs/brd.md#brd`") && !why.contains("#signup"),
        "the example links the file's first heading: {why}"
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
fn any_agent_raises_under_existing_work_and_the_holder_hears_of_it() {
    let s = scene();
    let step = raise("Write the handler", Some(s.f.api), &[]);
    let after = s.folds(s.f.backend, &step);
    let raised = opened(&after, "Write the handler");
    assert_eq!(after.task(raised).unwrap().task.parent, Some(s.f.api));

    let bug = raise("The nav overlaps the hero", Some(s.f.site), &[]);
    let after = s.folds(s.f.backend, &bug);
    let raised = opened(&after, "The nav overlaps the hero");
    assert!(
        after
            .agent(s.f.tech)
            .unwrap()
            .items
            .values()
            .any(|i| *i == InboxItem::Raised { task: raised }),
        "Tech holds the site, so it hears of the task raised under it"
    );

    let idea = raise("Add analytics", Some(s.f.brief), &[]);
    let after = s.folds(s.f.tech, &idea);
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
fn a_step_under_a_cancelled_task_is_refused_and_under_open_work_is_raised() {
    let mut s = scene();
    s.state = s.folds(s.f.tech, &raise("Rate-limit the API", Some(s.f.api), &[]));
    let below = opened(&s.state, "Rate-limit the API");
    let after = s.folds(s.f.backend, &raise("Write the limiter", Some(below), &[]));
    let step = opened(&after, "Write the limiter");
    assert_eq!(after.task(step).unwrap().task.parent, Some(below));
    s.state = s.folds(
        s.f.tech,
        &ToolCall::Task(TaskOp::Cancel {
            task: below,
            reason: "Not needed.".into(),
        }),
    );
    let why = s.refused(s.f.backend, &raise("Write the limiter", Some(below), &[]));
    assert!(why.contains("is cancelled"), "{why}");
}

#[test]
fn delegated_work_goes_under_the_delegators_own() {
    let s = scene();
    let call = |parent| ToolCall::Delegate {
        reuse: None,
        name: None,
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
        image_generation: false,
        models: vec![],
        size: None,
    };
    let mine = s.folds(s.f.backend, &call(None));
    let doc = opened(&mine, "Document the API");
    assert_eq!(mine.task(doc).unwrap().task.parent, Some(s.f.api));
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
    let give = ToolCall::Delegate {
        reuse: None,
        name: None,
        task: Delegated::Raised(bug),
        effort: Effort::Low,
        priority: Default::default(),
        image_generation: false,
        models: vec![],
        size: None,
    };
    let why = s2.refused(s2.f.product, &give);
    assert!(why.contains("not part of a task you hold"), "{why}");
    s2.folds(s2.f.tech, &give);
}

#[test]
fn work_raised_at_the_top_or_under_finished_work_is_pending_with_the_lead_at_once() {
    let mut s = scene();
    let the_leads = |s: &Scene, task| match &s.state.task(task).unwrap().state {
        TaskState::Pending(a) => (a.delegator, a.assignee) == (Party::Builder, s.f.lead),
        _ => false,
    };
    s.state = s.folds(s.f.lead, &raise("Gift cards", Some(s.f.brief), &[]));
    let gift = opened(&s.state, "Gift cards");
    assert_eq!(
        s.state.task(gift).unwrap().state,
        TaskState::Open,
        "under live work it is planned, for whoever holds the work above to hand out"
    );
    s.state = s.folds(s.f.lead, &raise("Waitlist", None, &[]));
    let epic = opened(&s.state, "Waitlist");
    assert!(the_leads(&s, epic), "{:?}", s.state.task(epic));
    s.state = s.accepted(epic);
    s.state = s.folds(
        s.f.lead,
        &ToolCall::Report {
            post: None,
            task: epic,
            outcome: AgentOutcome::Completed,
            summary: "The waitlist is in.".into(),
            no_evidence: Some("Nothing to show.".into()),
            evidence: vec![],
            coverage: vec![],
        },
    );
    assert!(s.state.task(epic).unwrap().state.is_finished());
    s.state = s.folds(s.f.lead, &raise("Waitlist emails", Some(epic), &[]));
    let follow_up = opened(&s.state, "Waitlist emails");
    assert!(the_leads(&s, follow_up), "{:?}", s.state.task(follow_up));
    let raised_by_tech = s
        .call(s.f.tech, &raise("Waitlist export", Some(epic), &[]))
        .unwrap()
        .events;
    s.state = s.folds(s.f.tech, &raise("Waitlist export", Some(epic), &[]));
    let by_tech = opened(&s.state, "Waitlist export");
    assert!(
        the_leads(&s, by_tech),
        "work under finished work is the lead's whoever raises it: {:?}",
        s.state.task(by_tech)
    );
    assert!(
        raised_by_tech.iter().any(|(_, e)| matches!(e,
            x100_core::event::ProjectEvent::Agent { agent, event: x100_core::agent::AgentEvent::Delivered { what: InboxItem::Raised { .. }, .. } }
                if *agent == s.f.lead)),
        "the lead is told: {raised_by_tech:?}"
    );
    let to_a_fresh_agent = ToolCall::Delegate {
        reuse: None,
        name: None,
        task: Delegated::Raised(by_tech),
        effort: Effort::Low,
        priority: Default::default(),
        image_generation: false,
        models: vec![],
        size: None,
    };
    let why = s.refused(s.f.tech, &to_a_fresh_agent);
    assert!(
        why.contains("is Pending: only a raised task that nobody holds"),
        "{why}"
    );
    let after = s.folds(s.f.lead, &to_a_fresh_agent);
    assert!(
        matches!(&after.task(by_tech).unwrap().state, TaskState::Pending(a) if a.delegator == Party::Agent(s.f.lead)),
        "the lead hands its Pending work under finished work on whole"
    );
}

#[test]
fn a_scheduled_delegation_goes_under_the_schedulers_task_and_names_its_fresh_agent() {
    let s = scene();
    let job = |name: Option<&str>| ToolCall::Schedule {
        when: Schedule::Once {
            at: s.clock.now() + Duration::from_secs(60),
        },
        does: JobRequest::Delegate {
            reuse: None,
            name: name.map(str::to_owned),
            title: "Vacuum the table nightly".into(),
            ask: "Nightly.".into(),
            effort: Effort::Low,
        },
    };
    assert!(
        s.refused(s.f.tech, &job(Some(" lead ")))
            .contains("the project lead's name")
    );
    let after = s.folds(s.f.tech, &job(None));
    let scheduled = after.jobs().find_map(|j| match &j.job.does {
        x100_core::job::ProjectJob::Delegate {
            parent,
            title,
            name,
            ..
        } if title == "Vacuum the table nightly" => Some((*parent, name.clone())),
        _ => None,
    });
    assert_eq!(scheduled, Some((Some(s.f.site), "Vacuum the table".into())));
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

    let story_call = ToolCall::Delegate {
        reuse: None,
        name: None,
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
        image_generation: false,
        models: vec![],
        size: None,
    };
    s.state = s.folds(s.f.lead, &story_call);
    let story = opened(&s.state, "Build offline cart store");
    assert_eq!(s.state.task(story).unwrap().task.specs.len(), 2);

    let relink = ToolCall::Task(TaskOp::Update {
        task: story,
        progress: Some(Progress {
            note: "Now also covers checkout API".into(),
            done: Some(Percent::new(20).unwrap()),
        }),
        effort: None,
        specs: Some(vec![link("specs/add.md#add-1"), link("specs/add.md#add-2")]),
    });
    let builder = minted(&s.state, "Build offline cart");
    s.state = s.folds(builder, &relink);
    assert_eq!(
        s.state.task(story).unwrap().task.specs,
        [link("specs/add.md#add-1"), link("specs/add.md#add-2")]
    );

    let clear_epic = ToolCall::Task(TaskOp::Update {
        task: epic,
        progress: Some(Progress {
            note: "Trying to clear links".into(),
            done: None,
        }),
        effort: None,
        specs: Some(vec![]),
    });
    let why = s.refused(s.f.lead, &clear_epic);
    assert!(why.contains("at least one spec heading"), "{why}");
}

#[test]
fn a_delegator_relinks_a_task_it_handed_on_whole_and_the_holder_keeps_its_progress() {
    let mut s = scene();
    s.with_spec(
        "specs/arch.md",
        "# Architecture\n## ARCH-7: Event log\n## ARCH-8: Sandbox\n",
    );
    s.state = s.folds(
        s.f.lead,
        &ToolCall::Delegate {
            reuse: None,
            name: None,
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
            image_generation: false,
            models: vec![],
            size: None,
        },
    );
    let task = opened(&s.state, "Hand me this");
    let holder = minted(&s.state, "Hand me this");
    s.state = s.folds(
        holder,
        &ToolCall::Delegate {
            reuse: None,
            name: Some("Frontend hand".into()),
            task: Delegated::Held(task),
            effort: Effort::Low,
            priority: Default::default(),
            image_generation: false,
            models: vec![],
            size: None,
        },
    );
    let hand = minted(&s.state, "Frontend hand");
    let note = Progress {
        note: "Frontend's own note.".into(),
        done: Some(Percent::new(30).unwrap()),
    };
    s.state = s.folds(
        hand,
        &ToolCall::Task(TaskOp::Update {
            task,
            progress: Some(note),
            effort: None,
            specs: None,
        }),
    );

    let relink = ToolCall::Task(TaskOp::Update {
        task,
        progress: Some(Progress {
            note: "Tech's note, not recorded.".into(),
            done: None,
        }),
        effort: None,
        specs: Some(vec![link("specs/arch.md#arch-8")]),
    });
    s.state = s.folds(holder, &relink);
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
    let add = |links: Vec<x100_core::spec::SpecLink>| {
        ToolCall::Task(TaskOp::Update {
            task,
            progress: None,
            effort: None,
            specs: Some(links),
        })
    };
    let kept = add(vec![
        link("specs/arch.md#arch-8"),
        link("specs/arch.md#arch-7"),
    ]);
    s.state = s.folds(holder, &kept);
    assert_eq!(
        s.state.task(task).unwrap().task.specs,
        [link("specs/arch.md#arch-8"), link("specs/arch.md#arch-7")],
        "a link main lost since is kept when another is added"
    );
    let why = s.refused(
        holder,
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
    let (_, _, ev_events) = crate::comments::comment(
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

    let file_err = crate::comments::comment(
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

fn alerted_by(s: &Scene, body: &str) -> Vec<AgentId> {
    let (id, _, events) = crate::comments::comment(
        &s.state,
        &s.clock,
        Party::Agent(s.f.backend),
        Target::Task(s.f.api),
        body,
        None,
        None,
        &[],
        &[],
    )
    .expect("comment succeeds");
    events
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
        .collect()
}

#[test]
fn task_comments_alert_the_agent_mentioned_by_id_and_not_the_reviewer_or_author() {
    let s = scene();
    let alerted = alerted_by(
        &s,
        &format!(
            "Need @{} to check the response schema before I report.",
            s.f.frontend
        ),
    );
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
fn a_mention_by_name_alerts_no_one() {
    let s = scene();
    let named = s.state.agent(s.f.frontend).unwrap().name.clone();
    let by_name = alerted_by(&s, &format!("@{named} please check the schema."));
    let unmentioned = alerted_by(&s, &format!("{named} please check the schema."));
    assert!(!by_name.contains(&s.f.frontend), "{by_name:?}");
    assert_eq!(by_name, unmentioned, "the name adds no one");
}

#[test]
fn review_discard_closes_task_without_merge_and_update_project_settings_is_tier1() {
    let mut s = scene();
    s.state = s.folds(
        s.f.backend,
        &ToolCall::Report {
            post: None,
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
    let (r, reviewer) = s.as_reviewer(s.f.api);
    let plan = r.call(reviewer, &discard_call).expect("discard allowed");
    assert!(plan.merge.is_none(), "discard must not trigger a merge");
    let after = r.folds(reviewer, &discard_call);
    assert!(
        after
            .agent(s.f.tech)
            .unwrap()
            .items
            .values()
            .any(|i| matches!(
                i,
                x100_core::inbox::InboxItem::Reviewed { task, verdict: Verdict::Discard { .. }, .. }
                    if *task == s.f.api
            )),
        "the delegator hears the discard at once"
    );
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
    for agent in [s.f.backend, s.f.tech] {
        let why = s.refused(agent, &update);
        assert!(why.contains("only the project lead calls"), "{why}");
    }
    let updated = s.folds(s.f.lead, &update);
    assert_eq!(updated.project().unwrap().name(), "Fernleaf v2");
    assert_eq!(
        updated.project().unwrap().preview.as_deref(),
        Some("http://127.0.0.1:4173")
    );
}

#[test]
fn a_delegator_hands_a_task_it_holds_with_nothing_under_it_to_a_fresh_agent() {
    let mut s = scene();
    let polish = Delegated::New {
        title: "Polish the footer".into(),
        ask: "Do it.".into(),
        attachments: vec![],
        parent: Some(s.f.brief),
        specs: vec![],
        codebases: vec![],
    };
    let to_polisher = ToolCall::Delegate {
        reuse: None,
        name: Some("Polisher".into()),
        task: polish,
        effort: Effort::Medium,
        priority: Default::default(),
        image_generation: false,
        models: vec![],
        size: None,
    };
    s.state = s.folds(s.f.lead, &to_polisher);
    let footer = opened(&s.state, "Polish the footer");
    let polisher = minted(&s.state, "Polisher");
    let hand = |task| ToolCall::Delegate {
        reuse: None,
        name: Some("Footer hand".into()),
        task: Delegated::Held(task),
        effort: Effort::Low,
        priority: Default::default(),
        image_generation: false,
        models: vec![],
        size: None,
    };

    let why = s.refused(s.f.tech, &hand(s.f.site));
    assert!(why.contains("has tasks under it"), "{why}");
    let why = s.refused(s.f.lead, &hand(s.f.brief));
    assert!(why.contains("has tasks under it"), "{why}");
    let why = s.refused(s.f.tech, &hand(s.f.api));
    assert!(why.contains("not yours"), "{why}");
    let why = s.refused(s.f.tech, &hand(footer));
    assert!(why.contains("not yours"), "{why}");

    s.state = s.settles(polisher, &hand(footer));
    let hand_agent = minted(&s.state, "Footer hand");
    let handed = s.state.task(footer).unwrap();
    assert_eq!(
        handed.task.parent,
        Some(s.f.brief),
        "no task opened under it"
    );
    assert!(handed.children.is_empty());
    let TaskState::Pending(a) = &handed.state else {
        panic!("Pending for the fresh agent: {:?}", handed.state);
    };
    assert_eq!(
        (a.delegator, a.assignee),
        (Party::Agent(polisher), hand_agent)
    );
    let from = a
        .handed_from
        .as_deref()
        .expect("it keeps the project lead's assignment");
    assert_eq!(
        (from.delegator, from.assignee),
        (Party::Agent(s.f.lead), polisher)
    );
    let open = |s: &ProjectState, agent| s.agent(agent).unwrap().open_tasks.contains(&footer);
    assert!(open(&s.state, hand_agent) && !open(&s.state, polisher));
    assert!(
        s.state
            .agent(hand_agent)
            .unwrap()
            .items
            .values()
            .any(|i| *i == InboxItem::Task { task: footer }),
        "the fresh agent is given the task"
    );

    let report = ToolCall::Report {
        post: None,
        task: footer,
        outcome: AgentOutcome::Completed,
        summary: "Footer polished.".into(),
        no_evidence: None,
        evidence: vec![],
        coverage: Vec::new(),
    };
    s.state = s.folds(hand_agent, &report);
    let accept = ToolCall::Review {
        task: footer,
        verdict: Verdict::Accept,
    };
    for not_offered in [s.f.lead, polisher] {
        let why = s.refused(not_offered, &accept);
        assert!(why.contains("`review` is not offered to you"), "{why}");
    }
    let (r, reviewer) = s.as_reviewer(footer);
    let merge = r.call(reviewer, &accept).unwrap().merge.expect("a merge");
    assert_eq!(
        (merge.from, merge.builders),
        (hand_agent, false),
        "the worker's own branch lands on main"
    );

    let mut promoting = s.state.clone();
    let seq = promoting.seq().unwrap().0 + 1;
    promoting
        .apply(&Envelope {
            seq: Seq(seq),
            at: s.clock.now(),
            by: x100_core::party::Actor::Agent(polisher),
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
    let delivered: Vec<_> = landed
        .iter()
        .filter_map(|(_, e)| match e {
            x100_core::event::ProjectEvent::Agent {
                agent,
                event: x100_core::agent::AgentEvent::Delivered { what, .. },
            } => Some((*agent, what.clone())),
            _ => None,
        })
        .collect();
    assert!(
        matches!(
            &delivered[..],
            [(to, InboxItem::Reviewed { task, verdict: Verdict::Accept, .. })]
                if *to == polisher && *task == footer
        ),
        "only the delegator hears, and only the verdict after the merge: {delivered:?}"
    );
    s.state = r.folds(reviewer, &accept);
    let done = s.state.task(footer).unwrap();
    assert!(
        matches!(&done.state, TaskState::Done(a, _) if a.assignee == hand_agent),
        "{:?}",
        done.state
    );
    assert!(!open(&s.state, polisher) && !open(&s.state, hand_agent));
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
fn discarding_planned_work_requires_the_branch() {
    let mut s = with_sections();
    let project_lead = s.f.lead;
    s.state = s.folds(
        project_lead,
        &raise("Outside Tech", None, &["specs/brd.md#waitlist"]),
    );
    let outside = opened(&s.state, "Outside Tech");
    let discard = |task, reason: &str| {
        ToolCall::Task(TaskOp::Cancel {
            task,
            reason: reason.to_owned(),
        })
    };
    for agent in [s.f.backend, s.f.tech] {
        let why = s.refused(agent, &discard(outside, "Obsolete"));
        assert!(why.contains("outside your branches"), "{why}");
    }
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
    s.state = s.folds(s.f.tech, &delegate_under("Live child", Some(parent)));
    let child = opened(&s.state, "Live child");
    assert!(matches!(
        s.state.task(child).unwrap().state,
        TaskState::Pending(_)
    ));
    let plan = s
        .call(
            project_lead,
            &ToolCall::Task(TaskOp::Cancel {
                task: parent,
                reason: "Superseded".into(),
            }),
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
                &ToolCall::Task(TaskOp::Cancel {
                    task: id,
                    reason: "Closed".into()
                })
            )
            .contains("assigned to the builder")
        );
    }
    let size = x100_core::size::Size::new(3).unwrap();
    assert!(
        s.refused(
            project_lead,
            &ToolCall::Task(TaskOp::Size {
                task,
                size,
                why: "Estimated".into()
            })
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
    let mut state = s.folds(s.f.tech, &delegate_under("Queued work", Some(s.f.site)));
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
    assert!(r.assigned_to_builder);
    assert!(!state.agents().any(|a| a.open_tasks.contains(&task)));
}

#[test]
fn a_scheduled_delegation_whose_scheduler_has_no_open_run_goes_under_the_project_leads_run() {
    let s = scene();
    let lead = s.f.lead;
    let by = s
        .state
        .agents()
        .filter(|a| a.id != lead && a.state != x100_core::agent::AgentState::Retired)
        .find(|a| s.state.latest_run(a.id).is_some_and(|r| !r.is_open()))
        .expect("an agent whose run has closed")
        .id;
    let job = x100_core::job::Job {
        id: x100_core::id::JobId::from_u128(77),
        when: x100_core::job::Schedule::Once { at: s.clock.now() },
        does: x100_core::job::ProjectJob::Delegate {
            conversation: None,
            reuse: None,
            scheduled_by: by,
            name: "Later".into(),
            title: "Later work".into(),
            ask: "Do it.".into(),
            effort: Effort::Low,
            parent: None,
            parent_tier: None,
        },
    };
    let daemon = x100_core::fold::DaemonState::default();
    let events = crate::jobs::fired(&s.state, &daemon, &s.clock, &job, s.clock.now());
    let run = events
        .iter()
        .find_map(|(_, e)| match e {
            x100_core::event::ProjectEvent::RunOpened(r) => Some(r.clone()),
            _ => None,
        })
        .expect("the delegation opens a run");
    let lead_run = s.state.latest_run(lead).map(|r| r.run.id);
    assert!(lead_run.is_some());
    assert_eq!(run.parent, lead_run, "under the project lead's run");
}

#[test]
fn a_top_level_raise_needs_a_spec_link_only_with_specs_on_and_a_spec_file_on_record() {
    use x100_core::project::SettingChange;
    let pending_with_the_lead = |s: &Scene, state: &ProjectState| {
        matches!(&state.task(opened(state, "Dark mode")).unwrap().state,
            TaskState::Pending(a) if a.assignee == s.f.lead)
    };
    let mut s = with_sections();
    let why = s.refused(s.f.lead, &raise("Dark mode", None, &[]));
    assert!(
        why.starts_with("`task` `raise` refused: A task at the top of the tree links"),
        "{why}"
    );

    let none = scene();
    let after = none.folds(none.f.lead, &raise("Dark mode", None, &[]));
    assert!(
        pending_with_the_lead(&none, &after),
        "with no spec file on record it is admitted"
    );

    let mut seq = s.state.seq().unwrap().0;
    let mut state = s.state.clone();
    s.append(
        &mut state,
        &mut seq,
        vec![(
            x100_core::party::Actor::Builder,
            ProjectEvent::SettingChanged(SettingChange::Specs(false)),
        )],
        false,
    );
    s.state = state;
    let after = s.folds(s.f.lead, &raise("Dark mode", None, &[]));
    assert!(
        pending_with_the_lead(&s, &after),
        "with specs off it is admitted"
    );
}

#[test]
fn each_task_operation_names_itself_when_refused() {
    let s = scene();
    let missing = TaskId::from_u128(0xdead);
    let why = s.refused(
        s.f.lead,
        &ToolCall::Task(TaskOp::Read {
            task: missing.to_string(),
        }),
    );
    assert!(why.starts_with("`task` `read` refused: "), "{why}");
    let why = s.refused(
        s.f.lead,
        &ToolCall::Task(TaskOp::Cancel {
            task: s.f.api,
            reason: " ".into(),
        }),
    );
    assert!(why.starts_with("`task` `cancel` refused: "), "{why}");
}

#[test]
fn the_raiser_sizes_its_top_level_raise_while_it_waits_pending_with_the_lead() {
    let mut s = scene();
    s.state = s.folds(s.f.lead, &raise("Dark mode", None, &[]));
    let task = opened(&s.state, "Dark mode");
    assert!(matches!(&s.state.task(task).unwrap().state,
        TaskState::Pending(a) if a.assignee == s.f.lead));
    let size = |n| {
        ToolCall::Task(TaskOp::Size {
            task,
            size: x100_core::size::Size::new(n).unwrap(),
            why: "Bigger than it looked.".into(),
        })
    };
    let after = s.folds(s.f.lead, &size(3));
    assert_eq!(after.task(task).unwrap().size.map(|z| z.get()), Some(3));
    let why = s.refused(s.f.tech, &size(2));
    assert!(why.contains("you did not delegate task"), "{why}");
}

#[test]
fn delegating_after_approval_uses_the_proposal_conversation() {
    use x100_core::action::{ActionKind, ClassifiedBy, Request};
    use x100_core::message::ChatTarget;
    let s = scene();
    let mut b = x100_core::testing::LogBuilder::after(s.f.log.clone());
    let lead = s.f.lead;
    let lease = b
        .state()
        .live_leases()
        .find(|d| d.run.agent == lead)
        .unwrap()
        .lease;
    b.turn(lease, 1000, |_| {});
    let root = b.builder_starts_thread("Plan the event");
    let call = delegate_under("Book the venue", Some(s.f.site));
    let mut held = None;
    b.turn(lease, 1000, |b| {
        held = Some(b.held(
            lead,
            Request::Tool {
                lease,
                call: call.clone(),
            },
            ActionKind::Other,
            ClassifiedBy::Rules,
            "Review the delegation",
        ));
    });
    b.builder_says("Back to the website", None);
    b.turn(lease, 1000, |_| {});
    assert_eq!(b.state().agent_thread(lead), None);
    let mut ctx = s.ctx(lead);
    ctx.lease = Some(lease);
    ctx.action = held.unwrap();
    let result = plan(b.state(), &ctx, &call).unwrap();
    for (actor, event) in result.events {
        b.push(actor, event);
    }
    let id = opened(b.state(), "Book the venue");
    assert_eq!(b.state().task_target(id), ChatTarget::Thread(root));
}
