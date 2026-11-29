//! The tree of work and its threads, as the fold keeps them: where each task sits, how a branch
//! stands, who owns what, and what a thread holds.

use std::collections::BTreeSet;

use x100_core::action::AskMeAbout;
use x100_core::agent::{Agent, AgentEvent, Position};
use x100_core::appearance::Appearance;
use x100_core::comment::{Comment, Said, Target, answered};
use x100_core::effort::{Effort, EffortRange};
use x100_core::event::{Envelope, ProjectEvent, Seq};
use x100_core::evidence::{Evidence, Shown};
use x100_core::file::{ContentHash, FileRef};
use x100_core::fold::{Corrupt, ProjectState};
use x100_core::git::CommitId;
use x100_core::id::{AgentId, CommentId, FileId, TaskId};
use x100_core::money::{Money, Percent};
use x100_core::party::{Actor, Party};
use x100_core::project::Settings;
use x100_core::signal::SignalKind;
use x100_core::spec::{SpecKind, SpecPart};
use x100_core::task::{
    Assignment, Level, Opening, Outcome, Output, Phase, Report, Task, TaskEvent, TaskFailure,
    TaskState, Verdict,
};
use x100_core::testing::fernleaf;
use x100_core::time::Timestamp;

const CHIEF: AgentId = AgentId::from_u128(1);
const TECH: AgentId = AgentId::from_u128(2);
const WORKER: AgentId = AgentId::from_u128(3);
const EPIC: TaskId = TaskId::from_u128(10);
const STORY: TaskId = TaskId::from_u128(11);
const STEP: TaskId = TaskId::from_u128(12);
const IDEA: TaskId = TaskId::from_u128(13);

struct Log {
    state: ProjectState,
    seq: u64,
}

impl Log {
    /// A project with a chief, a Tech lead and a worker under it.
    fn new() -> Log {
        let mut log = Log {
            state: ProjectState::default(),
            seq: 0,
        };
        log.push(ProjectEvent::Created {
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

    fn try_push(&mut self, event: ProjectEvent) -> Result<(), Corrupt> {
        self.seq += 1;
        let envelope = Envelope {
            seq: Seq(self.seq),
            at: Timestamp::from_millis(1_000 * self.seq),
            by: Actor::Daemon,
            event,
        };
        self.state.apply(&envelope).map(drop).map_err(|e| {
            self.seq -= 1;
            e.cause
        })
    }

    fn push(&mut self, event: ProjectEvent) {
        self.try_push(event).expect("the event folds");
    }

    fn open(&mut self, id: TaskId, parent: Option<TaskId>, opening: Opening) {
        // The level these tests' tasks usually have; `open_as` says another.
        let level = match id {
            EPIC => Level::Epic,
            STORY => Level::Story,
            _ => Level::Task,
        };
        self.open_as(id, parent, level, opening);
    }

    fn open_as(&mut self, id: TaskId, parent: Option<TaskId>, level: Level, opening: Opening) {
        let serves = parent.is_none().then(|| SpecPart {
            spec: SpecKind::Brd,
            section: Some("Waitlist".into()),
            item: None,
        });
        let mut task = task(id, parent, serves);
        task.level = level;
        self.push(ProjectEvent::TaskOpened { task, opening });
    }

    fn task(&mut self, task: TaskId, event: TaskEvent) {
        self.push(ProjectEvent::Task { task, event });
    }

    /// Reported, accepted and merged.
    fn finish(&mut self, task: TaskId) {
        self.task(task, TaskEvent::Reported(report("Done.")));
        self.task(task, TaskEvent::Reviewed(Verdict::Accept));
        self.task(
            task,
            TaskEvent::Merged {
                commit: CommitId("c".into()),
            },
        );
    }

    fn phase(&self, task: TaskId) -> Phase {
        self.state.rollup(task).unwrap().phase
    }
}

fn task(id: TaskId, parent: Option<TaskId>, serves: Option<SpecPart>) -> Task {
    Task {
        id,
        title: format!("Task {id}"),
        ask: "Do it.".into(),
        part: None,
        raised_by: Party::Agent(CHIEF),
        attachments: vec![],
        parent,
        serves,
        also_serves: vec![],
        spec_ids: vec![],
        codebases: vec![],
        level: Level::Task,
        produces: vec![Output::Code],
    }
}

fn given(delegator: Party, assignee: AgentId) -> Opening {
    Opening::Delegated(Assignment {
        delegator,
        assignee,
        effort: Effort::Medium,
        models: vec![],
        handed_from: None,
    })
}

fn report(summary: &str) -> Report {
    Report {
        outcome: Outcome::Completed,
        summary: summary.into(),
        shown: Shown::Nothing,
    }
}

fn comment(id: u128, on: Target, by: Party, reply: Option<u128>) -> ProjectEvent {
    ProjectEvent::Commented(Comment {
        id: CommentId::from_u128(id),
        on,
        by,
        body: format!("Comment {id}"),
        in_reply_to: reply.map(CommentId::from_u128),
        at: None,
        mentions: vec![],
        evidence: vec![],
        stop: false,
    })
}

/// The chief's epic for the builder, Tech's story under it, and a worker's task under that.
fn branch() -> Log {
    let mut log = Log::new();
    log.open(EPIC, None, given(Party::Builder, CHIEF));
    log.open(STORY, Some(EPIC), given(Party::Agent(CHIEF), TECH));
    log.open(STEP, Some(STORY), given(Party::Agent(TECH), WORKER));
    log
}

#[test]
fn tasks_form_a_tree_and_keep_the_levels_they_were_raised_at() {
    let log = branch();
    let s = &log.state;
    assert_eq!(
        s.roots().iter().map(|t| t.task.id).collect::<Vec<_>>(),
        [EPIC]
    );
    assert_eq!(
        s.subtasks(EPIC).map(|t| t.task.id).collect::<Vec<_>>(),
        [STORY]
    );
    assert_eq!(s.ancestry(STEP), [STEP, STORY, EPIC]);
    assert_eq!(
        [EPIC, STORY, STEP].map(|t| s.level(t)),
        [Some(Level::Epic), Some(Level::Story), Some(Level::Task)]
    );
    assert!(s.holds_branch(TECH, STEP) && s.holds_branch(TECH, STORY));
    assert!(!s.holds_branch(TECH, EPIC) && !s.holds_branch(WORKER, STORY));
}

/// The four shapes a tree may take (PRD-90): Epic > Story > Task > Task, a story at the top over
/// tasks, tasks under a task, and a lone task. Each task keeps the level it was raised at, which
/// is never read from its depth.
#[test]
fn each_shape_keeps_its_own_levels_whatever_the_depth() {
    let id = TaskId::from_u128;
    let shapes: [&[(u128, Option<u128>, Level)]; 4] = [
        &[
            (100, None, Level::Epic),
            (101, Some(100), Level::Story),
            (102, Some(101), Level::Task),
            (103, Some(102), Level::Task),
        ],
        &[(200, None, Level::Story), (201, Some(200), Level::Task)],
        &[(300, None, Level::Task), (301, Some(300), Level::Task)],
        &[(400, None, Level::Task)],
    ];
    let mut log = Log::new();
    for shape in shapes {
        for &(t, parent, level) in shape {
            log.open_as(id(t), parent.map(id), level, Opening::Raised);
        }
    }
    for shape in shapes {
        for &(t, _, level) in shape {
            assert_eq!(log.state.level(id(t)), Some(level), "task {t}");
        }
        // Each shape is a tree of its own at the top.
        assert!(
            log.state
                .task(id(shape[0].0))
                .unwrap()
                .task
                .parent
                .is_none()
        );
    }
    // A story at the top and a task at the top are not epics.
    assert_eq!(log.state.level(id(200)), Some(Level::Story));
    assert_eq!(log.state.level(id(300)), Some(Level::Task));
    assert_eq!(log.state.level(id(400)), Some(Level::Task));
}

/// Subtasks go to any depth: a task five deep is still a task, and so is every one above it up to
/// the story.
#[test]
fn a_task_under_a_task_goes_on_at_depth_four_and_more() {
    let id = TaskId::from_u128;
    let mut log = Log::new();
    log.open_as(id(1), None, Level::Epic, Opening::Raised);
    log.open_as(id(2), Some(id(1)), Level::Story, Opening::Raised);
    for depth in 2..=6u128 {
        log.open_as(id(depth + 1), Some(id(depth)), Level::Task, Opening::Raised);
    }
    let deepest = id(7);
    assert_eq!(
        log.state.ancestry(deepest).len() - 1,
        6,
        "six below the top"
    );
    for t in 3..=7 {
        assert_eq!(log.state.level(id(t)), Some(Level::Task), "task {t}");
    }
    assert_eq!(log.state.rollup(id(1)).unwrap().below, 6);
}

#[test]
fn a_level_set_changes_what_a_task_is_and_nothing_else() {
    let mut log = branch();
    let before = log.state.task(STEP).unwrap().state.clone();
    log.task(STEP, TaskEvent::LevelSet(Level::Story));
    let after = log.state.task(STEP).unwrap();
    assert_eq!(after.level, Level::Story);
    assert_eq!(after.task.level, Level::Task, "the task as opened is kept");
    assert_eq!(after.state, before);
    // A finished task may be re-levelled too, so today's tasks can be put right.
    log.finish(STEP);
    log.task(STEP, TaskEvent::LevelSet(Level::Task));
    assert_eq!(log.state.level(STEP), Some(Level::Task));
}

#[test]
fn a_discarded_task_is_finished_with_its_reason_and_leaves_its_branch() {
    let mut log = branch();
    log.open(IDEA, Some(STORY), Opening::Raised);
    assert_eq!(log.state.rollup(STORY).unwrap().below, 2);
    log.task(
        IDEA,
        TaskEvent::Discarded {
            reason: "A question for the builder, asked in chat.".into(),
        },
    );
    let idea = log.state.task(IDEA).unwrap();
    assert_eq!(idea.state, TaskState::Discarded);
    assert!(idea.state.is_finished());
    assert_eq!(
        idea.discarded.as_deref(),
        Some("A question for the builder, asked in chat.")
    );
    let story = log.state.rollup(STORY).unwrap();
    assert_eq!(
        (story.below, story.finished_below),
        (1, 0),
        "counted nowhere"
    );
    // Nothing more happens to it.
    let again = log.try_push(ProjectEvent::Task {
        task: IDEA,
        event: TaskEvent::LevelSet(Level::Story),
    });
    assert!(again.is_err());
}

#[test]
fn a_task_held_for_the_builder_is_discarded_and_leaves_its_holders_hands() {
    let mut log = Log::new();
    log.open(IDEA, None, given(Party::Builder, CHIEF));
    assert!(log.state.current_task(CHIEF).is_some());
    log.task(
        IDEA,
        TaskEvent::Discarded {
            reason: "Not wanted.".into(),
        },
    );
    assert_eq!(log.state.task(IDEA).unwrap().state, TaskState::Discarded);
    assert!(log.state.current_task(CHIEF).is_none());
}

#[test]
fn the_fernleaf_scenario_folds_into_one_epic_for_the_brd() {
    let f = fernleaf();
    let s = ProjectState::fold(&f.log).unwrap();
    let roots = s.roots();
    assert_eq!(roots.len(), 1, "one epic, the builder's");
    let epic = roots[0];
    assert_eq!(epic.task.title, "Launch Fernleaf");
    assert_eq!(
        epic.task.serves.as_ref().map(|p| p.spec),
        Some(SpecKind::Brd)
    );
    let stories: Vec<_> = s
        .subtasks(epic.task.id)
        .map(|t| t.task.title.as_str())
        .collect();
    assert!(stories.contains(&"Build the site"), "{stories:?}");
    let site = s
        .subtasks(epic.task.id)
        .find(|t| t.task.title == "Build the site");
    let under_site: Vec<_> = s
        .subtasks(site.unwrap().task.id)
        .map(|t| t.task.title.as_str())
        .collect();
    assert!(
        under_site.contains(&"Hero image overlaps the nav on mobile"),
        "a bug sits under the story it belongs to: {under_site:?}"
    );
    assert!(
        s.tasks()
            .all(|t| s.ancestry(t.task.id).last() == Some(&epic.task.id))
    );
}

#[test]
fn status_rolls_up_from_the_most_live_task_in_a_branch() {
    let mut log = Log::new();
    log.open(EPIC, None, Opening::Raised);
    log.open(STORY, Some(EPIC), Opening::Raised);
    assert_eq!(log.phase(EPIC), Phase::Planned, "all of it is planned");

    log.task(
        EPIC,
        TaskEvent::Delegated(assignment(Party::Builder, CHIEF)),
    );
    log.task(
        STORY,
        TaskEvent::Delegated(assignment(Party::Agent(CHIEF), TECH)),
    );
    log.open(IDEA, Some(EPIC), Opening::Raised);
    assert_eq!(log.phase(STORY), Phase::Active);
    assert_eq!(log.phase(IDEA), Phase::Planned);

    log.finish(STORY);
    let epic = log.state.rollup(EPIC).unwrap();
    assert_eq!(
        (epic.phase, epic.below, epic.finished_below),
        (Phase::Active, 2, 1),
        "the epic is in progress itself"
    );

    log.finish(EPIC);
    assert_eq!(
        log.phase(EPIC),
        Phase::Planned,
        "a planned idea under finished work keeps its branch out of done"
    );
    log.task(
        IDEA,
        TaskEvent::Delegated(assignment(Party::Builder, CHIEF)),
    );
    assert_eq!(
        log.phase(EPIC),
        Phase::Active,
        "a follow-up under it is live"
    );
    log.finish(IDEA);
    let epic = log.state.rollup(EPIC).unwrap();
    assert_eq!((epic.phase, epic.finished_below), (Phase::Done, 2));
}

#[test]
fn a_failed_report_sent_back_stays_in_the_thread_and_the_branch_counts_the_task_as_it_stands() {
    let mut log = branch();
    let failed = Report {
        outcome: Outcome::Failed(TaskFailure::Assignee {
            reason: "No API yet.".into(),
        }),
        summary: "Blocked.".into(),
        shown: Shown::Nothing,
    };
    log.task(STEP, TaskEvent::Reported(failed));
    log.task(
        STEP,
        TaskEvent::Reviewed(Verdict::SendBack {
            note: "The API is in now.".into(),
            effort: None,
        }),
    );
    let story = log.state.rollup(STORY).unwrap();
    assert_eq!((story.phase, story.finished_below), (Phase::Active, 0));
    log.finish(STEP);
    let reports: Vec<_> = log
        .state
        .thread(Target::Task(STEP))
        .unwrap()
        .iter()
        .filter_map(|e| match &e.said {
            Said::Report { report, .. } => Some(report.summary.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(
        reports,
        ["Blocked.", "Done."],
        "a report sent back stays said"
    );
    let story = log.state.rollup(STORY).unwrap();
    assert_eq!((story.phase, story.finished_below), (Phase::Active, 1));
}

/// A failed report its delegator accepts closes the task: its branch can finish, and the roll-up
/// counts it as failed, not as work done.
#[test]
fn a_failed_report_accepted_finishes_the_task_and_the_branch_counts_it_as_failed() {
    let mut log = branch();
    log.task(
        STEP,
        TaskEvent::Reported(Report {
            outcome: Outcome::Failed(TaskFailure::Assignee {
                reason: "The provider dropped the API.".into(),
            }),
            summary: "Cannot be done.".into(),
            shown: Shown::Nothing,
        }),
    );
    let story = log.state.rollup(STORY).unwrap();
    assert_eq!(
        (story.phase, story.finished_below, story.failed_below),
        (Phase::Active, 0, 0),
        "a failed report waiting for review is not finished"
    );
    log.task(STEP, TaskEvent::Reviewed(Verdict::Accept));
    log.task(
        STEP,
        TaskEvent::Merged {
            commit: CommitId("c".into()),
        },
    );
    let story = log.state.rollup(STORY).unwrap();
    assert_eq!(
        (story.below, story.finished_below, story.failed_below),
        (1, 1, 1)
    );
    log.finish(STORY);
    let epic = log.state.rollup(EPIC).unwrap();
    assert_eq!(
        (
            epic.phase,
            epic.below,
            epic.finished_below,
            epic.failed_below
        ),
        (Phase::Active, 2, 2, 1),
        "the story is finished and done; the step under it failed"
    );
}

/// R2's signals meet the tree: a signal stays on the task that earned it and its assignee, never
/// its story or epic, and the failed report a send-back returns is the one report in the thread
/// that the failure's signal cites.
#[test]
fn a_failed_report_sent_back_is_one_thread_entry_and_its_signals_stay_on_its_task() {
    let mut log = branch();
    let failed = Report {
        outcome: Outcome::Failed(TaskFailure::Assignee {
            reason: "No API yet.".into(),
        }),
        summary: "Blocked.".into(),
        shown: Shown::Nothing,
    };
    log.task(STEP, TaskEvent::Reported(failed));
    let reported = Seq(log.seq);
    log.task(
        STEP,
        TaskEvent::Reviewed(Verdict::SendBack {
            note: "The API is in now.".into(),
            effort: None,
        }),
    );
    let sent_back = Seq(log.seq);
    let said: Vec<Seq> = log
        .state
        .thread(Target::Task(STEP))
        .unwrap()
        .iter()
        .filter(|e| matches!(e.said, Said::Report { .. }))
        .map(|e| e.seq)
        .collect();
    assert_eq!(said, [reported]);
    let signals: Vec<_> = log
        .state
        .signals()
        .iter()
        .map(|g| (g.kind, g.seq, g.task, g.agent))
        .collect();
    assert_eq!(
        signals,
        [
            (SignalKind::Failed, reported, Some(STEP), Some(WORKER)),
            (SignalKind::SentBack, sent_back, Some(STEP), Some(WORKER)),
        ]
    );
}

fn assignment(delegator: Party, assignee: AgentId) -> Assignment {
    Assignment {
        delegator,
        assignee,
        effort: Effort::Medium,
        models: vec![],
        handed_from: None,
    }
}

#[test]
fn a_thread_holds_comments_recordings_and_reports_in_order() {
    let mut log = branch();
    let gif = FileId::from_u128(50);
    log.push(ProjectEvent::FileAdded(FileRef {
        id: gif,
        name: "ui.gif".into(),
        media_type: "image/gif".into(),
        size: 10,
        hash: ContentHash("h".into()),
        added_by: Party::Agent(WORKER),
        attached_to: None,
        evidence: Some(Evidence {
            task: STEP,
            of: "index.html".into(),
            steps: vec![],
        }),
    }));
    log.push(comment(1, Target::Task(STEP), Party::Builder, None));
    log.push(comment(
        2,
        Target::Task(STEP),
        Party::Agent(WORKER),
        Some(1),
    ));
    log.task(STEP, TaskEvent::Reported(report("The UI is in.")));

    let thread = log.state.thread(Target::Task(STEP)).unwrap();
    let kinds: Vec<_> = thread
        .iter()
        .map(|e| match &e.said {
            Said::Evidence { file, .. } => format!("evidence {file}"),
            Said::EvidenceItem { evidence, .. } => format!("evidence_item {evidence}"),
            Said::Comment(c) => format!("comment {}", c.body),
            Said::Report { by, report } => format!("report by {by}: {}", report.summary),
            Said::Check(run) => format!("check {}", run.outcome.words()),
            Said::Remade(r) => format!("remade {}", r.commit.0),
        })
        .collect();
    assert_eq!(
        kinds,
        [
            format!("evidence {gif}"),
            "comment Comment 1".into(),
            "comment Comment 2".into(),
            format!("report by {WORKER}: The UI is in."),
        ]
    );
    assert!(answered(thread, CommentId::from_u128(1)));
    assert!(!answered(thread, CommentId::from_u128(2)));
    assert_eq!(
        log.state.rollup(EPIC).unwrap().evidence_below,
        1,
        "a recording below an epic counts on it"
    );
    assert!(
        log.state.thread(Target::Task(EPIC)).unwrap().is_empty(),
        "and lives in its own task's thread only"
    );

    log.push(comment(3, Target::File(gif), Party::Builder, None));
    assert_eq!(log.state.thread(Target::File(gif)).unwrap().len(), 1);
}

#[test]
fn a_removed_recording_leaves_its_tasks_thread_and_every_count_above_it() {
    let mut log = branch();
    let gif = FileId::from_u128(50);
    log.push(ProjectEvent::FileAdded(FileRef {
        id: gif,
        name: "ui.gif".into(),
        media_type: "image/gif".into(),
        size: 10,
        hash: ContentHash("h".into()),
        added_by: Party::Agent(WORKER),
        attached_to: None,
        evidence: Some(Evidence {
            task: STEP,
            of: "index.html".into(),
            steps: vec![],
        }),
    }));
    log.push(comment(1, Target::Task(STEP), Party::Builder, None));
    log.push(comment(2, Target::File(gif), Party::Builder, None));
    assert_eq!(log.state.rollup(STORY).unwrap().evidence_below, 1);

    log.push(ProjectEvent::FileRemoved { file: gif });
    let thread = log.state.thread(Target::Task(STEP)).unwrap();
    assert!(
        thread
            .iter()
            .all(|e| !matches!(e.said, Said::Evidence { .. })),
        "the recording is gone from its task's thread: {thread:?}"
    );
    assert_eq!(thread.len(), 1, "the comment on the task stays");
    for above in [EPIC, STORY] {
        assert_eq!(
            log.state.rollup(above).unwrap().evidence_below,
            0,
            "{above} counts no removed recording"
        );
    }
    assert_eq!(
        log.state.thread(Target::File(gif)),
        None,
        "the file's own thread goes with it"
    );
    assert_eq!(
        log.try_push(comment(3, Target::File(gif), Party::Builder, None)),
        Err(Corrupt::Unknown),
        "nothing is said on a file that is gone"
    );
}

#[test]
fn a_comment_goes_to_the_owner_of_what_it_is_on() {
    let mut log = branch();
    log.open(IDEA, Some(STORY), Opening::Raised);
    assert_eq!(log.state.comment_route(Target::Task(EPIC)), Some(CHIEF));
    assert_eq!(log.state.comment_route(Target::Task(STEP)), Some(WORKER));
    assert_eq!(
        log.state.comment_route(Target::Task(IDEA)),
        Some(TECH),
        "a new idea is its branch's holder's to hand out"
    );
    log.finish(STEP);
    assert_eq!(
        log.state.comment_route(Target::Task(STEP)),
        Some(WORKER),
        "finished work still has its owner"
    );
    log.finish(STORY);
    assert_eq!(
        log.state.task_owner(IDEA),
        Some(CHIEF),
        "an idea under finished work is for whoever holds live work above it"
    );
    log.push(ProjectEvent::Agent {
        agent: WORKER,
        event: AgentEvent::Retired,
    });
    assert_eq!(
        log.state.comment_route(Target::Task(STEP)),
        Some(TECH),
        "a retired owner's comments go up the team"
    );
    assert_eq!(
        log.state.comment_route(Target::Task(TaskId::from_u128(99))),
        None
    );
}

#[test]
fn a_task_under_a_task_not_in_the_log_and_a_reply_to_nothing_are_corrupt() {
    let mut log = branch();
    let orphan = ProjectEvent::TaskOpened {
        task: task(IDEA, Some(TaskId::from_u128(99)), None),
        opening: Opening::Raised,
    };
    assert_eq!(log.try_push(orphan), Err(Corrupt::Unknown));
    let reply = comment(1, Target::Task(STEP), Party::Builder, Some(7));
    assert_eq!(log.try_push(reply), Err(Corrupt::Unknown));
    log.push(comment(1, Target::Task(STEP), Party::Builder, None));
    let again = comment(1, Target::Task(STEP), Party::Builder, None);
    assert_eq!(log.try_push(again), Err(Corrupt::Duplicate));
}

#[test]
fn a_builders_message_is_handled_by_work_the_chief_opens_not_by_a_task_opened_for_it() {
    use x100_core::driver::{Driver, DriverEvent, Purpose, StartReason, View};
    use x100_core::fold::Answer;
    use x100_core::harness::ModelName;
    use x100_core::id::{DriverId, HarnessId, InboxItemId, MachineId, MessageId};
    use x100_core::inbox::InboxItem;
    use x100_core::message::{Message, Route};

    let mut log = Log::new();
    let message = MessageId::from_u128(60);
    let item = InboxItemId::from_u128(61);
    let driver = DriverId::from_u128(62);
    log.push(ProjectEvent::MessageSent(Message {
        id: message,
        route: Route::BuilderToCeo,
        body: "Add a chart.".into(),
        attachments: vec![],
        in_reply_to: None,
    }));
    log.push(ProjectEvent::Agent {
        agent: CHIEF,
        event: AgentEvent::Delivered {
            item,
            what: InboxItem::Message { message },
        },
    });
    let answer = |log: &Log| log.state.message(message).unwrap().answer;
    assert_eq!(answer(&log), Answer::Unread);
    log.push(ProjectEvent::DriverStarted(Driver {
        id: driver,
        agent: CHIEF,
        harness: HarnessId::from_u128(63),
        model: ModelName("m".into()),
        effort: Effort::High,
        machine: MachineId::from_u128(64),
        purpose: Purpose::Work,
        view: View::Headless,
        why: StartReason::Wake,
        chosen: Default::default(),
        task: None,
    }));
    log.push(ProjectEvent::Driver {
        driver,
        event: DriverEvent::TurnStarted { given: vec![item] },
    });
    assert_eq!(answer(&log), Answer::Read);

    // A round's task, opened for the builder by the daemon: not the chief's doing.
    let mut round = task(EPIC, None, None);
    round.raised_by = Party::Builder;
    log.push(ProjectEvent::TaskOpened {
        task: round,
        opening: given(Party::Builder, CHIEF),
    });
    assert_eq!(answer(&log), Answer::Read);

    log.open(STORY, Some(EPIC), given(Party::Agent(CHIEF), TECH));
    assert_eq!(answer(&log), Answer::Handled, "the chief opened work");
}

/// R2's reflection meets R6a's unanswered rule: a reflection is the chief's own work on the team,
/// so its report answers nothing the builder said, while a report on the builder's work does.
#[test]
fn a_reflections_report_is_no_answer_to_the_builder() {
    use x100_core::driver::{Driver, DriverEvent, Purpose, StartReason, View};
    use x100_core::fold::Answer;
    use x100_core::harness::ModelName;
    use x100_core::id::{DriverId, HarnessId, InboxItemId, MachineId, MessageId};
    use x100_core::inbox::InboxItem;
    use x100_core::message::{Message, Route};
    use x100_core::signal::{Reflection, Trigger};

    let mut log = Log::new();
    let message = MessageId::from_u128(60);
    let item = InboxItemId::from_u128(61);
    let driver = DriverId::from_u128(62);
    log.push(ProjectEvent::MessageSent(Message {
        id: message,
        route: Route::BuilderToCeo,
        body: "Add a chart.".into(),
        attachments: vec![],
        in_reply_to: None,
    }));
    log.push(ProjectEvent::Agent {
        agent: CHIEF,
        event: AgentEvent::Delivered {
            item,
            what: InboxItem::Message { message },
        },
    });
    log.push(ProjectEvent::DriverStarted(Driver {
        id: driver,
        agent: CHIEF,
        harness: HarnessId::from_u128(63),
        model: ModelName("m".into()),
        effort: Effort::High,
        machine: MachineId::from_u128(64),
        purpose: Purpose::Work,
        view: View::Headless,
        why: StartReason::Wake,
        chosen: Default::default(),
        task: None,
    }));
    log.push(ProjectEvent::Driver {
        driver,
        event: DriverEvent::TurnStarted { given: vec![item] },
    });
    let answer = |log: &Log| log.state.message(message).unwrap().answer;
    assert_eq!(answer(&log), Answer::Read);

    // A reflection the builder's settings started, at the top naming no spec, as the daemon
    // opens it.
    let mut reflection = task(EPIC, None, None);
    reflection.raised_by = Party::Builder;
    log.push(ProjectEvent::TaskOpened {
        task: reflection,
        opening: given(Party::Builder, CHIEF),
    });
    log.push(ProjectEvent::ReflectionStarted(Reflection {
        task: EPIC,
        trigger: Trigger::Schedule,
    }));
    log.task(EPIC, TaskEvent::Reported(report("Nothing to change.")));
    assert_eq!(answer(&log), Answer::Read, "a reflection's report");

    let mut work = task(STORY, None, None);
    work.raised_by = Party::Builder;
    log.push(ProjectEvent::TaskOpened {
        task: work,
        opening: given(Party::Builder, CHIEF),
    });
    log.task(STORY, TaskEvent::Reported(report("The chart is in.")));
    assert_eq!(
        answer(&log),
        Answer::Handled,
        "a report on the builder's work"
    );
}
