use std::collections::BTreeSet;

use x100_core::action::AskMeAbout;
use x100_core::agent::{Agent, AgentEvent};
use x100_core::comment::{Comment, Said, Target, answered};
use x100_core::effort::Effort;
use x100_core::event::{Envelope, ProjectEvent, Seq};
use x100_core::evidence::{Evidence, Shown};
use x100_core::file::{ContentHash, FileRef};
use x100_core::fold::{Corrupt, ProjectState};
use x100_core::git::CommitId;
use x100_core::id::{AgentId, CommentId, FileId, RunId, TaskId};
use x100_core::money::Money;
use x100_core::party::{Actor, Party};
use x100_core::project::Settings;
use x100_core::run::{Run, RunPurpose};
use x100_core::signal::SignalKind;
use x100_core::spec::SpecLink;
use x100_core::task::{
    Assignment, Level, Opening, Outcome, Phase, Report, Task, TaskEvent, TaskFailure, Verdict,
};
use x100_core::testing::fernleaf;
use x100_core::time::Timestamp;

const LEAD: AgentId = AgentId::from_u128(1);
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
    fn new() -> Log {
        let mut log = Log {
            state: ProjectState::default(),
            seq: 0,
        };
        log.push(ProjectEvent::Created {
            name: "Fernleaf".into(),
            lead: LEAD,
            settings: Settings {
                ask_me_about: AskMeAbout::MediumAndUp,
                budget: Money::from_micros(10_000_000),

                review: Default::default(),
                sandbox: Default::default(),

                remote_repo: false,
                specs: true,
                spec_dir: "specs".into(),
                max_delegation_depth: x100_core::project::MAX_DELEGATION_DEPTH,
                max_open_children: x100_core::project::MAX_OPEN_CHILDREN,
                after_merge: None,
                allowed: BTreeSet::new(),
                reflection: Default::default(),
                effort: x100_core::effort::EffortRange::FULL,
            },
        });
        for (id, role) in [(TECH, "Tech"), (WORKER, "UI")] {
            log.push(ProjectEvent::AgentAdded(Agent {
                id,
                name: role.into(),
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
            *e.cause
        })
    }

    fn push(&mut self, event: ProjectEvent) {
        self.try_push(event).expect("the event folds");
    }

    fn open(&mut self, id: TaskId, parent: Option<TaskId>, opening: Opening) {
        let serves = parent
            .is_none()
            .then(|| SpecLink::parse("specs/brief.md#waitlist").unwrap());
        let started = matches!(&opening, Opening::Delegated(_));
        self.push(ProjectEvent::TaskOpened {
            task: task(id, parent, serves),
            opening,
        });
        if started {
            self.task(id, TaskEvent::Started);
        }
    }

    fn task(&mut self, task: TaskId, event: TaskEvent) {
        self.push(ProjectEvent::Task { task, event });
    }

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

fn task(id: TaskId, parent: Option<TaskId>, spec: Option<SpecLink>) -> Task {
    Task {
        id,
        title: format!("Task {id}"),
        ask: "Do it.".into(),
        part: None,
        raised_by: Party::Agent(LEAD),
        attachments: vec![],
        parent,
        specs: spec.into_iter().collect(),
        codebases: vec![],
    }
}

fn given(delegator: Party, assignee: AgentId) -> Opening {
    Opening::Delegated(Assignment {
        reuse: None,
        delegator,
        parent_run: None,
        assignee,
        effort: Effort::Medium,
        models: vec![],
        parent_tier: None,
        handed_from: None,
    })
}

fn report(summary: &str) -> Report {
    Report {
        outcome: Outcome::Completed,
        summary: summary.into(),
        shown: Shown::Nothing,
        change: None,
        coverage: Vec::new(),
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
        attachments: vec![],
    })
}

fn branch() -> Log {
    let mut log = Log::new();
    log.open(EPIC, None, given(Party::Builder, LEAD));
    log.open(STORY, Some(EPIC), given(Party::Agent(LEAD), TECH));
    log.open(STEP, Some(STORY), given(Party::Agent(TECH), WORKER));
    let runs = [
        (LEAD, None, None),
        (TECH, Some(STORY), Some(1)),
        (WORKER, Some(STEP), Some(2)),
    ];
    for (n, (agent, task, parent)) in (1u128..).zip(runs) {
        log.push(ProjectEvent::RunOpened(Run {
            continues: None,
            id: RunId::from_u128(n),
            agent,
            purpose: RunPurpose::Work,
            task,
            parent: parent.map(RunId::from_u128),
        }));
    }
    log
}

#[test]
fn tasks_form_a_tree_named_by_depth() {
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

#[test]
fn the_fernleaf_scenario_folds_into_one_epic_for_the_brief() {
    let f = fernleaf();
    let s = ProjectState::fold(&f.log).unwrap();
    let roots = s.roots();
    assert_eq!(roots.len(), 1, "one epic, the builder's");
    let epic = roots[0];
    assert_eq!(epic.task.title, "Launch Fernleaf");
    assert_eq!(
        epic.task.specs,
        [SpecLink::parse("specs/brief.md#launch").unwrap()]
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

    log.task(EPIC, TaskEvent::Delegated(assignment(Party::Builder, LEAD)));
    log.task(EPIC, TaskEvent::Started);
    log.task(
        STORY,
        TaskEvent::Delegated(assignment(Party::Agent(LEAD), TECH)),
    );
    assert_eq!(
        log.phase(STORY),
        Phase::Planned,
        "Pending until Tech starts it"
    );
    log.task(STORY, TaskEvent::Started);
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
    log.task(IDEA, TaskEvent::Delegated(assignment(Party::Builder, LEAD)));
    log.task(IDEA, TaskEvent::Started);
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
        change: None,
        coverage: Vec::new(),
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
            change: None,
            coverage: Vec::new(),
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

#[test]
fn a_failed_report_sent_back_is_one_thread_entry_and_its_signals_stay_on_its_task() {
    let mut log = branch();
    let failed = Report {
        outcome: Outcome::Failed(TaskFailure::Assignee {
            reason: "No API yet.".into(),
        }),
        summary: "Blocked.".into(),
        shown: Shown::Nothing,
        change: None,
        coverage: Vec::new(),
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
        reuse: None,
        delegator,
        parent_run: None,
        assignee,
        effort: Effort::Medium,
        models: vec![],
        parent_tier: None,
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
            Said::Size(c) => format!("size {}", c.words()),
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
    assert_eq!(log.state.comment_route(Target::Task(EPIC)), Some(LEAD));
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
        Some(LEAD),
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
fn a_builders_message_is_handled_by_work_the_lead_opens_not_by_a_task_opened_for_it() {
    use x100_core::fold::Answer;
    use x100_core::harness::ModelName;
    use x100_core::id::{HarnessId, InboxItemId, MachineId, MessageId};
    use x100_core::inbox::InboxItem;
    use x100_core::message::{Message, Route};
    use x100_core::run::{Lease, LeaseEvent, LeaseStart, RunPurpose, View};

    let mut log = Log::new();
    let message = MessageId::from_u128(60);
    let item = InboxItemId::from_u128(61);
    let lease = Lease::first(RunId::from_u128(62));
    log.push(ProjectEvent::MessageSent(Message {
        id: message,
        route: Route::BuilderToLead,
        body: "Add a chart.".into(),
        attachments: vec![],
        in_reply_to: None,
        question: None,
        written: None,
    }));
    log.push(ProjectEvent::Agent {
        agent: LEAD,
        event: AgentEvent::Delivered {
            item,
            what: InboxItem::Message { message },
        },
    });
    let answer = |log: &Log| log.state.message(message).unwrap().answer;
    assert_eq!(answer(&log), Answer::Unread);
    log.push(ProjectEvent::RunOpened(x100_core::run::Run {
        continues: None,
        id: lease.run,
        agent: LEAD,
        purpose: RunPurpose::Lead,
        task: None,
        parent: None,
    }));
    log.push(ProjectEvent::Run {
        run: lease.run,
        event: x100_core::run::RunEvent::LeaseGranted {
            generation: lease.generation,
            grant: x100_core::run::LeaseGrant {
                harness: HarnessId::from_u128(63),
                model: ModelName("m".into()),
                effort: Effort::High,
                machine: MachineId::from_u128(64),
                view: View::Headless,
                why: LeaseStart::Wake,
                chosen: Default::default(),
            },
        },
    });
    log.push(ProjectEvent::Lease {
        lease,
        event: LeaseEvent::TurnStarted { given: vec![item] },
    });
    assert_eq!(answer(&log), Answer::Read);

    let mut round = task(EPIC, None, None);
    round.raised_by = Party::Builder;
    log.push(ProjectEvent::TaskOpened {
        task: round,
        opening: given(Party::Builder, LEAD),
    });
    assert_eq!(answer(&log), Answer::Read);

    log.open(STORY, Some(EPIC), given(Party::Agent(LEAD), TECH));
    assert_eq!(
        answer(&log),
        Answer::Handled,
        "the project lead opened work"
    );
}

#[test]
fn a_reflections_report_is_no_answer_to_the_builder() {
    use x100_core::fold::Answer;
    use x100_core::harness::ModelName;
    use x100_core::id::{HarnessId, InboxItemId, MachineId, MessageId};
    use x100_core::inbox::InboxItem;
    use x100_core::message::{Message, Route};
    use x100_core::run::{Lease, LeaseEvent, LeaseStart, RunPurpose, View};
    use x100_core::signal::{Reflection, Trigger};

    let mut log = Log::new();
    let message = MessageId::from_u128(60);
    let item = InboxItemId::from_u128(61);
    let lease = Lease::first(RunId::from_u128(62));
    log.push(ProjectEvent::MessageSent(Message {
        id: message,
        route: Route::BuilderToLead,
        body: "Add a chart.".into(),
        attachments: vec![],
        in_reply_to: None,
        question: None,
        written: None,
    }));
    log.push(ProjectEvent::Agent {
        agent: LEAD,
        event: AgentEvent::Delivered {
            item,
            what: InboxItem::Message { message },
        },
    });
    log.push(ProjectEvent::RunOpened(x100_core::run::Run {
        continues: None,
        id: lease.run,
        agent: LEAD,
        purpose: RunPurpose::Lead,
        task: None,
        parent: None,
    }));
    log.push(ProjectEvent::Run {
        run: lease.run,
        event: x100_core::run::RunEvent::LeaseGranted {
            generation: lease.generation,
            grant: x100_core::run::LeaseGrant {
                harness: HarnessId::from_u128(63),
                model: ModelName("m".into()),
                effort: Effort::High,
                machine: MachineId::from_u128(64),
                view: View::Headless,
                why: LeaseStart::Wake,
                chosen: Default::default(),
            },
        },
    });
    log.push(ProjectEvent::Lease {
        lease,
        event: LeaseEvent::TurnStarted { given: vec![item] },
    });
    let answer = |log: &Log| log.state.message(message).unwrap().answer;
    assert_eq!(answer(&log), Answer::Read);

    let mut reflection = task(EPIC, None, None);
    reflection.raised_by = Party::Builder;
    log.push(ProjectEvent::TaskOpened {
        task: reflection,
        opening: given(Party::Builder, LEAD),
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
        opening: given(Party::Builder, LEAD),
    });
    log.task(STORY, TaskEvent::Reported(report("The chart is in.")));
    assert_eq!(
        answer(&log),
        Answer::Handled,
        "a report on the builder's work"
    );
}
