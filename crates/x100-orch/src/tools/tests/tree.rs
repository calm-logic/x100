//! The tree's rules as the tools keep them: work at the top names a part of a spec, delegated
//! work goes under the delegator's own, a worker's steps are not tasks, and the chief takes up the
//! builder's work itself.

use x100_core::comment::Target;
use x100_core::inbox::InboxItem;
use x100_core::party::Party;
use x100_core::spec::{SpecKind, SpecPart, SpecStatus};
use x100_core::task::{Level, TaskState};

use super::*;

fn raise(title: &str, parent: Option<TaskId>, serves: Option<SpecPart>) -> ToolCall {
    ToolCall::RaiseTask {
        title: title.into(),
        ask: "Do it.".into(),
        part: None,
        attachments: vec![],
        parent,
        serves,
    }
}

fn brd(section: Option<&str>) -> Option<SpecPart> {
    Some(SpecPart {
        spec: SpecKind::Brd,
        section: section.map(Into::into),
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
        },
        effort: Effort::Low,
        priority: Default::default(),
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
fn a_request_becomes_an_epic_tied_to_a_spec_with_stories_under_it() {
    let mut s = with_sections();
    s.state = s.folds(
        s.f.ceo,
        &raise("The plant catalogue", None, brd(Some("plant  CATALOGUE"))),
    );
    let epic = opened(&s.state, "The plant catalogue");
    let rec = s.state.task(epic).unwrap();
    assert_eq!(rec.state, TaskState::NewIdea, "planned until taken up");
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
    assert!(why.contains("names the part of a spec it serves"), "{why}");
    assert!(
        why.contains("`serves`") && why.contains("`parent`"),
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
        why.contains("Only the chief opens work at the top"),
        "{why}"
    );
    assert!(
        why.contains(&s.f.brief.to_string()),
        "and it names the epic its work is part of: {why}"
    );

    let builder = crate::tree::raised(&s.state, Party::Builder, None, None);
    assert!(
        builder.is_err(),
        "the builder's request is held to the same rule"
    );
}

#[test]
fn a_workers_steps_are_progress_and_a_bug_it_finds_reaches_who_hands_it_out() {
    let s = scene();
    let step = raise("Write the handler", Some(s.f.api), None);
    let why = s.refused(s.f.backend, &step);
    assert!(why.contains("`update_task`"), "{why}");

    let bug = raise("The nav overlaps the hero", Some(s.f.site), None);
    let after = s.folds(s.f.backend, &bug);
    let raised = opened(&after, "The nav overlaps the hero");
    assert_eq!(after.task(raised).unwrap().task.parent, Some(s.f.site));
    let tech = after.agent(s.f.tech).unwrap();
    assert!(
        tech.items
            .values()
            .any(|i| *i == InboxItem::Raised { task: raised }),
        "Tech holds the story, so it hands the bug out"
    );
    assert_eq!(after.comment_route(Target::Task(raised)), Some(s.f.tech));
}

/// The whole branch under a worker's task is its own work: a task someone else put there is no
/// place for the worker's steps either.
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
    };
    let call = |parent| ToolCall::Delegate {
        to: worker.clone(),
        task: Delegated::New {
            title: "Document the API".into(),
            ask: "Do it.".into(),
            attachments: vec![],
            parent,
        },
        effort: Effort::Low,
        priority: Default::default(),
    };
    let why = s.refused(s.f.backend, &call(Some(s.f.landing)));
    assert!(why.contains("not part of a task you hold"), "{why}");
    let after = s.folds(s.f.backend, &call(None));
    let doc = opened(&after, "Document the API");
    assert_eq!(after.task(doc).unwrap().task.parent, Some(s.f.api));

    // A raised task is handed out only by whoever holds the task above it.
    let after_raise = s.folds(
        s.f.backend,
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
    };
    let why = s2.refused(s2.f.backend, &give(worker.clone()));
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
    assert!(why.contains("only the chief"), "{why}");
    // A planned epic cannot be given to a lead whole: the chief takes it up first.
    s.state = s.folds(s.f.ceo, &raise("Waitlist", None, brd(Some("Waitlist"))));
    let epic = opened(&s.state, "Waitlist");
    let to_lead = ToolCall::Delegate {
        to: Delegatee::Child(s.f.tech),
        task: Delegated::Raised(epic),
        effort: Effort::Low,
        priority: Default::default(),
    };
    assert!(s.refused(s.f.ceo, &to_lead).contains("`start_task`"));
    s.folds(s.f.ceo, &ToolCall::StartTask { task: epic });
}

#[test]
fn a_scheduled_delegation_goes_under_the_schedulers_task() {
    let s = scene();
    let job = ToolCall::Schedule {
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
    let after = s.folds(s.f.backend, &job);
    let parent = after.jobs().find_map(|j| match &j.job.does {
        x100_core::job::ProjectJob::Delegate { parent, title, .. }
            if title == "Vacuum the table" =>
        {
            *parent
        }
        _ => None,
    });
    assert_eq!(parent, Some(s.f.api));
}
