//! The search over tasks that `search_tasks` and the builder's MCP `tasks` share: every filter on
//! its own and combined, the limit and the total, the roadmap numbers in opening order (which a
//! filter never renumbers), discarded history, and the two ways to name a task.

use std::collections::BTreeSet;

use x100_core::action::AskMeAbout;
use x100_core::agent::{Agent, Position};
use x100_core::appearance::Appearance;
use x100_core::capacity::Priority;
use x100_core::comment::{Comment, Target};
use x100_core::effort::{Effort, EffortRange};
use x100_core::event::{Envelope, ProjectEvent, Seq};
use x100_core::fold::{Corrupt, ProjectState};
use x100_core::id::{AgentId, CommentId, TaskId};
use x100_core::money::{Money, Percent};
use x100_core::party::{Actor, Party};
use x100_core::project::Settings;
use x100_core::size::Size;
use x100_core::spec::{SpecKind, SpecPart};
use x100_core::task::{Assignment, Level, Opening, Task, TaskEvent};
use x100_core::task_search::{self, TaskFilter, TaskStatus};
use x100_core::time::Timestamp;

const CHIEF: AgentId = AgentId::from_u128(1);
const TECH: AgentId = AgentId::from_u128(2);
const WORKER: AgentId = AgentId::from_u128(3);

const EPIC: TaskId = TaskId::from_u128(10);
const FORM: TaskId = TaskId::from_u128(11);
const CHECK: TaskId = TaskId::from_u128(12);
const IDEA: TaskId = TaskId::from_u128(13);
const DROPPED: TaskId = TaskId::from_u128(14);

struct Log {
    state: ProjectState,
    seq: u64,
}

impl Log {
    /// A project with a chief, a Tech lead and a worker named by its role, `UI`, under Tech.
    fn new() -> Log {
        let mut log = Log {
            state: ProjectState::default(),
            seq: 0,
        };
        log.push(ProjectEvent::Created {
            name: "Fernleaf".into(),
            ceo: CHIEF,
            charter: "Run it.".into(),
            effort: EffortRange::FULL,
            settings: Settings {
                ask_me_about: AskMeAbout::MediumAndUp,
                budget: Money::from_micros(10_000_000),
                lab_share: Percent::new(10).unwrap(),
                review: Default::default(),
                sandbox: Default::default(),
                trial_before_commit: false,
                remote_repo: false,
                after_merge: None,
                allowed: BTreeSet::new(),
                reflection: Default::default(),
            },
        });
        for (id, role, position) in [
            (
                TECH,
                "Tech",
                Position::Lead {
                    effort: EffortRange::FULL,
                    budget: Money::from_micros(1_000_000),
                },
            ),
            (
                WORKER,
                "UI",
                Position::Worker {
                    parent: TECH,
                    effort: None,
                    manager: false,
                    budget: None,
                },
            ),
        ] {
            log.push(ProjectEvent::AgentAdded(Agent {
                id,
                role: role.into(),
                charter: "Work.".into(),
                position,
                appearance: Appearance::default(),
                max_concurrency: 1,
            }));
        }
        log
    }

    fn push(&mut self, event: ProjectEvent) {
        self.seq += 1;
        let envelope = Envelope {
            seq: Seq(self.seq),
            at: Timestamp::from_millis(1_000 * self.seq),
            by: Actor::Daemon,
            event,
        };
        let folded: Result<_, Corrupt> = self.state.apply(&envelope).map(drop).map_err(|e| e.cause);
        folded.expect("the event folds");
    }

    fn open(
        &mut self,
        id: TaskId,
        title: &str,
        ask: &str,
        parent: Option<TaskId>,
        opening: Opening,
    ) {
        self.push(ProjectEvent::TaskOpened {
            task: Task {
                id,
                title: title.into(),
                ask: ask.into(),
                part: None,
                raised_by: Party::Agent(CHIEF),
                attachments: vec![],
                parent,
                serves: parent.is_none().then(|| SpecPart {
                    spec: SpecKind::Brd,
                    section: Some("Waitlist".into()),
                    item: None,
                }),
                also_serves: vec![],
                spec_ids: vec![],
                codebases: vec![],
            },
            opening,
        });
    }

    fn task(&mut self, task: TaskId, event: TaskEvent) {
        self.push(ProjectEvent::Task { task, event });
    }

    fn comment(&mut self, on: TaskId, body: &str) {
        self.push(ProjectEvent::Commented(Comment {
            id: CommentId::from_u128(900 + self.seq as u128),
            on: Target::Task(on),
            by: Party::Agent(TECH),
            body: body.into(),
            in_reply_to: None,
            at: None,
            mentions: vec![],
            evidence: vec![],
            stop: false,
        }));
    }
}

/// Six tasks, in this opening order: the epic (T-001), a planned form (T-002), a check delegated
/// to the worker (T-003), a planned idea (T-004), a planned task that was discarded (T-005).
fn sample() -> Log {
    let mut log = Log::new();
    log.open(
        EPIC,
        "Waitlist epic",
        "Build the waitlist.",
        None,
        Opening::Raised,
    );
    log.open(
        FORM,
        "Email form",
        "Collect emails on the page.",
        Some(EPIC),
        Opening::Raised,
    );
    log.open(
        CHECK,
        "Validate addresses",
        "Reject bad addresses.",
        Some(EPIC),
        Opening::Delegated(Assignment {
            delegator: Party::Agent(TECH),
            assignee: WORKER,
            effort: Effort::Medium,
            models: vec![],
            parent_tier: None,
            handed_from: None,
            fresh: false,
        }),
    );
    log.open(
        IDEA,
        "Dark mode",
        "Offer a dark theme.",
        None,
        Opening::Raised,
    );
    log.open(
        DROPPED,
        "Pop-up banner",
        "Show a banner.",
        None,
        Opening::Raised,
    );
    log.task(
        DROPPED,
        TaskEvent::Cancelled {
            reason: "Not wanted.".into(),
        },
    );
    log.task(CHECK, TaskEvent::PrioritySet(Priority::Urgent));
    log.comment(FORM, "Ask legal about the consent wording.");
    log
}

fn numbers(found: &task_search::Search<'_>) -> Vec<usize> {
    found.matches.iter().map(|m| m.number).collect()
}

fn search(state: &ProjectState, filter: TaskFilter) -> task_search::Search<'_> {
    task_search::search(state, &filter).expect("the search runs")
}

#[test]
fn an_empty_filter_lists_every_task_in_opening_order_discarded_included() {
    let log = sample();
    let found = search(&log.state, TaskFilter::default());
    assert_eq!(numbers(&found), vec![1, 2, 3, 4, 5]);
    assert_eq!(found.total, 5);
}

#[test]
fn numbers_are_the_roadmap_s_whatever_the_filter() {
    let log = sample();
    let found = search(
        &log.state,
        TaskFilter {
            status: vec![TaskStatus::Open],
            ..Default::default()
        },
    );
    assert_eq!(
        numbers(&found),
        vec![1, 2, 4],
        "the planned tasks keep their numbers"
    );
    assert_eq!(found.matches[1].code(), "T-002");
    assert_eq!(found.matches[2].code(), "T-004");
}

#[test]
fn status_takes_any_of_the_listed_states() {
    let log = sample();
    let found = search(
        &log.state,
        TaskFilter {
            status: vec![TaskStatus::Cancelled, TaskStatus::Pending],
            ..Default::default()
        },
    );
    assert_eq!(numbers(&found), vec![3, 5]);
    // The delegated task was never started by its worker: it is Pending, not In progress.
    let on = search(
        &log.state,
        TaskFilter {
            status: vec![TaskStatus::InProgress],
            ..Default::default()
        },
    );
    assert_eq!(numbers(&on), Vec::<usize>::new());
    assert_eq!(
        TaskStatus::of(&log.state, log.state.task(DROPPED).unwrap()),
        TaskStatus::Cancelled
    );
}

#[test]
fn assignee_takes_an_agent_id_or_a_role_and_refuses_one_that_names_no_agent() {
    let log = sample();
    let by_id = search(
        &log.state,
        TaskFilter {
            assignee: vec![WORKER.to_string()],
            ..Default::default()
        },
    );
    assert_eq!(numbers(&by_id), vec![3]);
    let by_role = search(
        &log.state,
        TaskFilter {
            assignee: vec!["ui".into()],
            ..Default::default()
        },
    );
    assert_eq!(numbers(&by_role), vec![3], "a role matches ignoring case");
    let nobody = search(
        &log.state,
        TaskFilter {
            assignee: vec!["Tech".into()],
            ..Default::default()
        },
    );
    assert!(nobody.matches.is_empty(), "the lead holds no task itself");
    let err = task_search::search(
        &log.state,
        &TaskFilter {
            assignee: vec!["Nobody".into()],
            ..Default::default()
        },
    );
    assert!(
        err.is_err(),
        "a name no agent has is refused, not an empty list"
    );
}

#[test]
fn parent_takes_a_task_id_or_a_number_and_lists_its_subtasks() {
    let log = sample();
    for reference in [EPIC.to_string(), "T-001".into(), "t-1".into(), "1".into()] {
        let found = search(
            &log.state,
            TaskFilter {
                parent: Some(reference.clone()),
                ..Default::default()
            },
        );
        assert_eq!(numbers(&found), vec![2, 3], "parent {reference}");
    }
    let missing = task_search::search(
        &log.state,
        &TaskFilter {
            parent: Some("T-099".into()),
            ..Default::default()
        },
    );
    assert!(missing.is_err());
}

#[test]
fn priority_narrows_to_the_tasks_marked_so() {
    let log = sample();
    let found = search(
        &log.state,
        TaskFilter {
            priority: vec![Priority::Urgent],
            ..Default::default()
        },
    );
    assert_eq!(numbers(&found), vec![3]);
}

#[test]
fn spec_takes_a_legacy_heading_as_a_task_links_it() {
    let log = sample();
    let found = search(
        &log.state,
        TaskFilter {
            spec: Some("waitlist".into()),
            ..Default::default()
        },
    );
    assert_eq!(
        numbers(&found),
        vec![1, 4, 5],
        "every task at the top serves the heading"
    );
    let child = search(
        &log.state,
        TaskFilter {
            spec: Some("waitlist".into()),
            parent: Some("T-001".into()),
            ..Default::default()
        },
    );
    assert!(
        child.matches.is_empty(),
        "the subtasks link to no heading of their own"
    );
}

#[test]
fn query_matches_words_ignoring_case_across_title_ask_comments_and_number_all_required() {
    let log = sample();
    let title = search(
        &log.state,
        TaskFilter {
            query: Some("EMAIL form".into()),
            ..Default::default()
        },
    );
    assert_eq!(
        numbers(&title),
        vec![2],
        "every word must appear, here in the title"
    );
    let ask = search(
        &log.state,
        TaskFilter {
            query: Some("bad addresses".into()),
            ..Default::default()
        },
    );
    assert_eq!(numbers(&ask), vec![3]);
    let comment = search(
        &log.state,
        TaskFilter {
            query: Some("legal consent".into()),
            ..Default::default()
        },
    );
    assert_eq!(
        numbers(&comment),
        vec![2],
        "a comment on the task is searched"
    );
    let number = search(
        &log.state,
        TaskFilter {
            query: Some("t-004".into()),
            ..Default::default()
        },
    );
    assert_eq!(numbers(&number), vec![4]);
    let none = search(
        &log.state,
        TaskFilter {
            query: Some("email dark".into()),
            ..Default::default()
        },
    );
    assert!(none.matches.is_empty(), "no task has both words");
}

#[test]
fn filters_combine_and_a_task_must_pass_them_all() {
    let log = sample();
    let found = search(
        &log.state,
        TaskFilter {
            parent: Some("T-001".into()),
            status: vec![TaskStatus::Open],
            query: Some("form".into()),
            ..Default::default()
        },
    );
    assert_eq!(numbers(&found), vec![2]);
    let none = search(
        &log.state,
        TaskFilter {
            parent: Some("T-001".into()),
            status: vec![TaskStatus::Done],
            ..Default::default()
        },
    );
    assert!(none.matches.is_empty());
}

#[test]
fn limit_bounds_the_matches_and_the_total_counts_them_all() {
    let log = sample();
    let found = search(
        &log.state,
        TaskFilter {
            limit: Some(2),
            ..Default::default()
        },
    );
    assert_eq!(numbers(&found), vec![1, 2]);
    assert_eq!(
        found.total, 5,
        "the total is every match, not the listed ones"
    );
    let zero = task_search::search(
        &log.state,
        &TaskFilter {
            limit: Some(0),
            ..Default::default()
        },
    );
    assert!(zero.is_err(), "a limit of nothing is refused");
    let huge = search(
        &log.state,
        TaskFilter {
            limit: Some(10_000),
            ..Default::default()
        },
    );
    assert_eq!(
        huge.matches.len(),
        5,
        "fewer tasks than the cap all come back"
    );
    assert_eq!(task_search::MAX_LIMIT, 100);
    assert_eq!(task_search::DEFAULT_LIMIT, 20);
}

#[test]
fn find_reads_a_task_by_its_id_or_its_number_and_refuses_the_rest() {
    let log = sample();
    assert_eq!(
        task_search::find(&log.state, &IDEA.to_string())
            .unwrap()
            .number,
        4
    );
    assert_eq!(
        task_search::find(&log.state, "T-003").unwrap().task.task.id,
        CHECK
    );
    assert_eq!(
        task_search::find(&log.state, "5").unwrap().task.task.id,
        DROPPED
    );
    assert!(task_search::find(&log.state, "T-006").is_err());
    assert!(task_search::find(&log.state, "soon").is_err());
    assert!(task_search::find(&log.state, "tsk_01M8MZZZZZZZZZZZZZZZZZZZZZ").is_err());
}

#[test]
fn a_task_found_by_id_or_by_number_is_the_same_task() {
    let log = sample();
    let by_id = task_search::find(&log.state, &EPIC.to_string()).unwrap();
    let by_number = task_search::find(&log.state, "T-001").unwrap();
    assert_eq!(by_id, by_number);
    assert_eq!(task_search::number_of(&log.state, DROPPED), Some(5));
}

fn sized(mut log: Log) -> Log {
    for (task, n) in [(FORM, 2), (CHECK, 4)] {
        log.task(
            task,
            TaskEvent::SizeSet {
                size: Size::new(n).unwrap(),
                why: "Estimated.".into(),
            },
        );
    }
    log
}

#[test]
fn under_takes_every_task_below_a_task_and_not_the_task_itself() {
    let log = sample();
    let found = search(
        &log.state,
        TaskFilter {
            under: Some("T-001".into()),
            ..Default::default()
        },
    );
    assert_eq!(numbers(&found), vec![2, 3]);
    let none = search(
        &log.state,
        TaskFilter {
            under: Some("T-002".into()),
            ..Default::default()
        },
    );
    assert_eq!(
        numbers(&none),
        Vec::<usize>::new(),
        "the form has nothing under it"
    );
}

#[test]
fn level_takes_any_of_the_listed_levels_of_the_tree() {
    let log = sample();
    let level = |level: Vec<Level>| {
        numbers(&search(
            &log.state,
            TaskFilter {
                level,
                ..Default::default()
            },
        ))
    };
    assert_eq!(level(vec![Level::Epic]), vec![1, 4, 5]);
    assert_eq!(level(vec![Level::Story]), vec![2, 3]);
    assert_eq!(level(vec![Level::Story, Level::Epic]), vec![1, 2, 3, 4, 5]);
    assert_eq!(level(vec![Level::Task]), Vec::<usize>::new());
}

#[test]
fn size_takes_any_of_the_listed_sizes_and_never_a_task_nobody_sized() {
    let log = sized(sample());
    let size = |size: Vec<u8>| {
        numbers(&search(
            &log.state,
            TaskFilter {
                size: size.into_iter().map(|n| Size::new(n).unwrap()).collect(),
                ..Default::default()
            },
        ))
    };
    assert_eq!(size(vec![2]), vec![2]);
    assert_eq!(size(vec![2, 4]), vec![2, 3]);
    assert_eq!(size(vec![1, 3, 5]), Vec::<usize>::new());
}

#[test]
fn opened_after_and_before_bound_when_a_task_was_opened() {
    let log = sample();
    // One event a second: the epic opened at 4 s, the form at 5 s, the check at 6 s, the idea at 7 s.
    let opened = |after: Option<u64>, before: Option<u64>| {
        numbers(&search(
            &log.state,
            TaskFilter {
                opened_after: after.map(Timestamp::from_millis),
                opened_before: before.map(Timestamp::from_millis),
                ..Default::default()
            },
        ))
    };
    assert_eq!(opened(Some(5_000), Some(7_000)), vec![2, 3]);
    assert_eq!(opened(Some(7_000), None), vec![4, 5]);
    assert_eq!(opened(None, Some(5_000)), vec![1]);
}

#[test]
fn a_list_of_assignees_or_priorities_takes_a_task_with_any_of_them() {
    let log = sample();
    let found = search(
        &log.state,
        TaskFilter {
            assignee: vec!["Tech".into(), "UI".into()],
            priority: vec![Priority::Later, Priority::Urgent],
            ..Default::default()
        },
    );
    assert_eq!(numbers(&found), vec![3]);
    let normal = search(
        &log.state,
        TaskFilter {
            priority: vec![Priority::Normal, Priority::Later],
            ..Default::default()
        },
    );
    assert_eq!(numbers(&normal), vec![1, 2, 4, 5]);
}

#[test]
fn free_text_hits_the_title_the_description_and_a_comment_and_combines_with_fields() {
    let log = sized(sample());
    let query = |q: &str, filter: TaskFilter| {
        numbers(&search(
            &log.state,
            TaskFilter {
                query: Some(q.into()),
                ..filter
            },
        ))
    };
    assert_eq!(query("EMAIL", TaskFilter::default()), vec![2], "the title");
    assert_eq!(
        query("bad addresses", TaskFilter::default()),
        vec![3],
        "the ask"
    );
    assert_eq!(query("legal", TaskFilter::default()), vec![2], "a comment");
    assert_eq!(
        query("legal form", TaskFilter::default()),
        vec![2],
        "a comment and the title"
    );
    assert_eq!(
        query("legal reject", TaskFilter::default()),
        Vec::<usize>::new()
    );
    let story = TaskFilter {
        level: vec![Level::Story],
        size: vec![Size::new(4).unwrap()],
        ..Default::default()
    };
    assert_eq!(query("addresses", story.clone()), vec![3]);
    assert_eq!(
        query("legal", story),
        Vec::<usize>::new(),
        "the commented form is S2"
    );
}

#[test]
fn a_field_that_takes_a_list_also_reads_one_value_alone() {
    let one: TaskFilter = serde_json::from_value(serde_json::json!({
        "assignee": "UI",
        "priority": "urgent",
        "size": 2,
        "level": "story",
        "under": "T-001",
    }))
    .unwrap();
    assert_eq!(one.assignee, vec!["UI".to_owned()]);
    assert_eq!(one.priority, vec![Priority::Urgent]);
    assert_eq!(one.size, vec![Size::new(2).unwrap()]);
    assert_eq!(one.level, vec![Level::Story]);
    let many: TaskFilter = serde_json::from_value(serde_json::json!({
        "assignee": ["UI", "Tech"],
        "size": [1, 5],
    }))
    .unwrap();
    assert_eq!(many.assignee.len(), 2);
    assert_eq!(many.size.len(), 2);
    assert!(serde_json::from_value::<TaskFilter>(serde_json::json!({ "size": 9 })).is_err());
}

#[test]
fn the_open_filter_passes_what_is_not_finished_and_an_empty_one_passes_all() {
    let log = sample();
    assert_eq!(
        numbers(&search(&log.state, TaskFilter::open())),
        vec![1, 2, 3, 4]
    );
    assert!(TaskFilter::default().is_empty());
    assert!(
        TaskFilter {
            limit: Some(3),
            ..Default::default()
        }
        .is_empty()
    );
    assert!(!TaskFilter::open().is_empty());
}
