//! The roadmap both interfaces draw, from a log with a task in every status: what shows, what is
//! folded away and how much, a collapsed branch with what waits under it, and a task's thread in
//! the order it happened.

use std::collections::BTreeSet;

use x100_client::roadmap::{Folding, Roadmap, Row, Status, Thread, What, Who};
use x100_client::task_view::{self, Column, Field, Value};
use x100_client::timeline::{self, Lane, Timeline};
use x100_core::action::AskMeAbout;
use x100_core::agent::AgentEvent;
use x100_core::agent::{Agent, Position};
use x100_core::appearance::Appearance;
use x100_core::capacity::Priority;
use x100_core::comment::{Comment, Target};
use x100_core::control::{Stop, StopTarget};
use x100_core::driver::{Driver, DriverEvent, Failure, Purpose, StartReason, View};
use x100_core::effort::{Effort, EffortRange};
use x100_core::event::{Envelope, ProjectEvent, Seq};
use x100_core::evidence::{Evidence, Shown};
use x100_core::file::{ContentHash, FileRef};
use x100_core::fold::ProjectState;
use x100_core::git::CommitId;
use x100_core::id::{AgentId, CommentId, FileId, TaskId};
use x100_core::id::{DriverId, InboxItemId};
use x100_core::inbox::InboxItem;
use x100_core::money::{Money, Percent};
use x100_core::party::{Actor, Party};
use x100_core::project::Settings;
use x100_core::spec::{SpecKind, SpecPart};
use x100_core::task::{
    Assignment, Opening, Outcome, Phase, Report, ReviewState, Task, TaskEvent, TaskFailure,
    TaskState, Verdict,
};
use x100_core::task_history::TaskTimes;
use x100_core::task_search::TaskStatus;
use x100_core::task_search::{self, TaskFilter};
use x100_core::testing::{MACHINE, opus};
use x100_core::time::Timestamp;

const CHIEF: AgentId = AgentId::from_u128(1);
const TECH: AgentId = AgentId::from_u128(2);
const UI: AgentId = AgentId::from_u128(3);

/// Opened in this order. The first epic is finished whole; the second is in progress with a story
/// in each status under it; the third is planned.
const SHIPPED: TaskId = TaskId::from_u128(10);
const SHIPPED_STORY: TaskId = TaskId::from_u128(11);
const SHIPPED_STEP: TaskId = TaskId::from_u128(12);
const SITE: TaskId = TaskId::from_u128(20);
const FAILING: TaskId = TaskId::from_u128(21);
const FORM: TaskId = TaskId::from_u128(22);
const GAVE_UP: TaskId = TaskId::from_u128(23);
const HALTED: TaskId = TaskId::from_u128(24);
const HALTED_STEP: TaskId = TaskId::from_u128(25);
const MERGING: TaskId = TaskId::from_u128(26);
const FOLLOW_UP: TaskId = TaskId::from_u128(27);
const LATER: TaskId = TaskId::from_u128(30);
const RECORDING: FileId = FileId::from_u128(40);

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
                UI,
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
        self.state.apply(&envelope).expect("the event folds");
    }

    fn open(&mut self, id: TaskId, title: &str, parent: Option<TaskId>, to: Option<AgentId>) {
        let delegator = match parent.and_then(|p| self.state.task(p)?.state.assignment().cloned()) {
            Some(a) => Party::Agent(a.assignee),
            None => Party::Builder,
        };
        self.push(ProjectEvent::TaskOpened {
            task: Task {
                id,
                title: title.into(),
                ask: format!("{title}, please."),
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
            opening: match to {
                Some(assignee) => Opening::Delegated(Assignment {
                    delegator,
                    assignee,
                    effort: Effort::Medium,
                    models: vec![],
                    parent_tier: None,
                    handed_from: None,
                    fresh: false,
                }),
                None => Opening::Raised,
            },
        });
        // An agent's assignee starts what it is given; the builder's work starts at once.
        if to.is_some() && delegator != Party::Builder {
            self.task(id, TaskEvent::Started);
        }
    }

    fn task(&mut self, task: TaskId, event: TaskEvent) {
        self.push(ProjectEvent::Task { task, event });
    }

    fn report(&mut self, task: TaskId, outcome: Outcome) {
        self.task(
            task,
            TaskEvent::Reported(Report {
                outcome,
                summary: format!("{task} reported."),
                shown: Shown::Nothing,
                change: None,
                coverage: Vec::new(),
            }),
        );
    }

    fn accept(&mut self, task: TaskId) {
        self.task(task, TaskEvent::Reviewed(Verdict::Accept));
    }

    fn merge(&mut self, task: TaskId) {
        self.task(
            task,
            TaskEvent::Merged {
                commit: CommitId("c".into()),
            },
        );
    }

    fn finish(&mut self, task: TaskId) {
        self.report(task, Outcome::Completed);
        self.accept(task);
        self.merge(task);
    }

    /// The task reaches `agent`'s inbox, which sets it Working.
    fn deliver(&mut self, agent: AgentId, task: TaskId) -> InboxItemId {
        let item = InboxItemId::from_u128(1_000 + u128::from(self.seq));
        self.push(ProjectEvent::Agent {
            agent,
            event: AgentEvent::Delivered {
                item,
                what: InboxItem::Task { task },
            },
        });
        item
    }

    /// A driver of `agent` starts for `task`, as a lead's or a worker's always does.
    fn start_driver(&mut self, agent: AgentId, task: Option<TaskId>) -> DriverId {
        let id = DriverId::from_u128(2_000 + u128::from(self.seq));
        let on = opus();
        self.push(ProjectEvent::DriverStarted(Driver {
            id,
            agent,
            harness: on.harness,
            model: on.model,
            effort: Effort::Medium,
            machine: MACHINE,
            purpose: Purpose::Work,
            view: View::Headless,
            why: StartReason::Wake,
            chosen: Default::default(),
            task,
        }));
        id
    }

    fn driver(&mut self, driver: DriverId, event: DriverEvent) {
        self.push(ProjectEvent::Driver { driver, event });
    }

    /// `agent` starts a turn on `task`: the task reaches it, and a driver started for the task is
    /// given it.
    fn turn_on(&mut self, agent: AgentId, task: TaskId) -> DriverId {
        let item = self.deliver(agent, task);
        let driver = self.start_driver(agent, Some(task));
        self.driver(driver, DriverEvent::TurnStarted { given: vec![item] });
        driver
    }

    fn comment(&mut self, id: u128, on: Target, by: Party, reply: Option<u128>, body: &str) {
        self.push(ProjectEvent::Commented(Comment {
            id: CommentId::from_u128(id),
            on,
            by,
            body: body.into(),
            in_reply_to: reply.map(CommentId::from_u128),
            at: None,
            mentions: vec![],
            evidence: vec![],
            stop: false,
        }));
    }
}

fn failed() -> Outcome {
    Outcome::Failed(TaskFailure::Assignee {
        reason: "No API.".into(),
    })
}

/// Every status: Open, In progress, Stopped, In review with a failed report, approved, Done,
/// Failed and accepted, and a finished story with a follow-up open under it.
fn every_status() -> Log {
    let mut log = Log::new();
    log.open(SHIPPED, "Shipped epic", None, Some(CHIEF));
    log.open(SHIPPED_STORY, "Shipped story", Some(SHIPPED), Some(TECH));
    log.open(SHIPPED_STEP, "Shipped step", Some(SHIPPED_STORY), Some(UI));
    for t in [SHIPPED_STEP, SHIPPED_STORY, SHIPPED] {
        log.finish(t);
    }

    log.open(SITE, "Site epic", None, Some(CHIEF));
    log.open(FAILING, "Failing story", Some(SITE), Some(TECH));
    log.report(FAILING, failed());
    log.open(FORM, "Form story", Some(SITE), Some(TECH));
    log.push(ProjectEvent::FileAdded(FileRef {
        id: RECORDING,
        name: "form.gif".into(),
        media_type: "image/gif".into(),
        size: 10,
        hash: ContentHash("sha256:form".into()),
        added_by: Party::Agent(TECH),
        attached_to: None,
        evidence: Some(Evidence {
            task: FORM,
            of: "index.html".into(),
            steps: vec![],
        }),
    }));
    log.finish(FORM);
    log.comment(
        1,
        Target::Task(FORM),
        Party::Builder,
        None,
        "Ask for the email only.",
    );
    log.comment(
        2,
        Target::Task(FORM),
        Party::Agent(TECH),
        Some(1),
        "Raised as a follow-up.",
    );
    log.comment(3, Target::File(RECORDING), Party::Builder, None, "Nice.");
    log.open(GAVE_UP, "Abandoned story", Some(SITE), Some(TECH));
    log.report(GAVE_UP, failed());
    log.accept(GAVE_UP);
    log.merge(GAVE_UP);
    log.open(HALTED, "Halted story", Some(SITE), Some(TECH));
    log.open(HALTED_STEP, "Halted step", Some(HALTED), Some(UI));
    log.push(ProjectEvent::Stopped(Stop {
        target: StopTarget::Task(HALTED),
        agents: vec![TECH, UI],
        tasks: vec![HALTED, HALTED_STEP],
    }));
    log.open(MERGING, "Merging story", Some(SITE), Some(TECH));
    log.report(MERGING, Outcome::Completed);
    log.accept(MERGING);
    log.open(FOLLOW_UP, "Email only", Some(FORM), None);

    log.open(LATER, "Later epic", None, None);
    // The chief is in a turn on the site epic, on a driver started for no task, which acts for the
    // task it took up last.
    let item = log.deliver(CHIEF, SITE);
    let chief = log.start_driver(CHIEF, None);
    log.driver(chief, DriverEvent::TurnStarted { given: vec![item] });
    log
}

fn titles(rows: &[Row]) -> Vec<(usize, &str, Status)> {
    rows.iter()
        .map(|r| (r.depth, r.title.as_str(), r.status))
        .collect()
}

fn row(map: &Roadmap, id: TaskId) -> &Row {
    map.rows
        .iter()
        .find(|r| r.id == id)
        .unwrap_or_else(|| panic!("no row for {id} in {:#?}", titles(&map.rows)))
}

#[test]
fn the_roadmap_opens_on_work_in_progress_and_planned_with_finished_work_folded_away() {
    let log = every_status();
    let map = Roadmap::read(&log.state, &Folding::default());
    assert_eq!(
        titles(&map.rows),
        [
            (0, "Site epic", Status::InProgress),
            (
                1,
                "Failing story",
                Status::InReview {
                    review: ReviewState::Requested,
                    failed: true
                }
            ),
            (1, "Form story", Status::Done),
            (2, "Email only", Status::Open),
            (1, "Halted story", Status::Stopped),
            (2, "Halted step", Status::Stopped),
            (
                1,
                "Merging story",
                Status::InReview {
                    review: ReviewState::Approved,
                    failed: false
                }
            ),
            (0, "Later epic", Status::Open),
        ],
        "a finished story with a follow-up open under it stays in sight with it"
    );
    assert_eq!(
        (map.finished, map.finished_words().as_deref()),
        (4, Some("4 finished, folded away")),
        "the shipped epic, its story and step, and the abandoned story"
    );
    let site = row(&map, SITE);
    assert_eq!(site.branch, Phase::Active);
    assert_eq!(
        site.below.map(|b| b.words()),
        Some("1 of 7 done, 1 failed \u{b7} 1 recording".to_owned())
    );
    assert_eq!(row(&map, LATER).branch, Phase::Planned);
    assert_eq!(row(&map, FORM).branch, Phase::Planned);
}

#[test]
fn opening_the_finished_work_shows_it_in_place_in_the_tree() {
    let log = every_status();
    let map = Roadmap::read(&log.state, &Folding::everything());
    assert_eq!(
        titles(&map.rows),
        [
            (0, "Shipped epic", Status::Done),
            (1, "Shipped story", Status::Done),
            (2, "Shipped step", Status::Done),
            (0, "Site epic", Status::InProgress),
            (
                1,
                "Failing story",
                Status::InReview {
                    review: ReviewState::Requested,
                    failed: true
                }
            ),
            (1, "Form story", Status::Done),
            (2, "Email only", Status::Open),
            (1, "Abandoned story", Status::Failed),
            (1, "Halted story", Status::Stopped),
            (2, "Halted step", Status::Stopped),
            (
                1,
                "Merging story",
                Status::InReview {
                    review: ReviewState::Approved,
                    failed: false
                }
            ),
            (0, "Later epic", Status::Open),
        ]
    );
    assert_eq!(
        map.finished_words().as_deref(),
        Some("4 finished, shown in place")
    );
    assert_eq!(row(&map, SHIPPED).branch, Phase::Done);
}

#[test]
fn a_collapsed_branch_keeps_its_roll_up_and_says_what_under_it_needs_the_builder() {
    let log = every_status();
    let mut folding = Folding::default();
    let open = Roadmap::read(&log.state, &folding);
    assert_eq!(
        row(&open, HALTED).needs_you,
        1,
        "the builder's own stop waits on the halted story"
    );
    assert_eq!(
        row(&open, FAILING).needs_you,
        1,
        "its failed report waits for its delegator's review"
    );
    assert_eq!(row(&open, SITE).needs_words(), None);

    folding.toggle(SITE);
    let closed = Roadmap::read(&log.state, &folding);
    assert_eq!(
        titles(&closed.rows),
        [
            (0, "Site epic", Status::InProgress),
            (0, "Later epic", Status::Open),
        ]
    );
    let site = row(&closed, SITE);
    assert!(site.collapsed);
    assert_eq!(site.below, row(&open, SITE).below, "the roll-up is kept");
    assert_eq!(
        site.needs_words().as_deref(),
        Some("2 below need you"),
        "the halted story, and the failing story's report its delegator has not reviewed"
    );

    folding.toggle(SITE);
    assert_eq!(
        Roadmap::read(&log.state, &folding),
        open,
        "and opened again"
    );

    let mut leaf = Folding::default();
    leaf.toggle(FOLLOW_UP);
    assert!(
        !row(&Roadmap::read(&log.state, &leaf), FOLLOW_UP).collapsed,
        "a task with nothing under it has nothing to collapse"
    );
}

#[test]
fn a_finished_branch_folds_once_everything_under_it_is_done_and_comes_back_with_a_follow_up() {
    let mut log = every_status();
    let shown = |log: &Log| {
        Roadmap::read(&log.state, &Folding::default())
            .rows
            .iter()
            .any(|r| r.id == FORM)
    };
    assert!(shown(&log), "the follow-up is open");
    log.task(
        FOLLOW_UP,
        TaskEvent::Delegated(Assignment {
            delegator: Party::Builder,
            assignee: CHIEF,
            effort: Effort::Medium,
            models: vec![],
            parent_tier: None,
            handed_from: None,
            fresh: false,
        }),
    );
    log.finish(FOLLOW_UP);
    assert!(!shown(&log), "the story folds with its follow-up");
    log.open(TaskId::from_u128(28), "Another change", Some(FORM), None);
    assert!(shown(&log), "a new follow-up brings it back into sight");
}

#[test]
fn a_tasks_thread_is_its_ask_then_its_evidence_reports_and_comments_in_order() {
    let log = every_status();
    let thread = Thread::read(&log.state, Target::Task(FORM)).expect("the task");
    let said: Vec<(&str, String)> = thread
        .entries
        .iter()
        .map(|e| {
            let what = match &e.what {
                What::Asked { body, .. } => format!("asked {body}"),
                What::Comment { body, answers, .. } => format!("said {body} {answers:?}"),
                What::Recording { name, comments, .. } => format!("recorded {name} {comments}"),
                What::Report {
                    failed, summary, ..
                } => format!("reported {summary} {failed}"),
                What::Check { words, .. } => format!("checked {words}"),
                What::Remade { words } => format!("remade {words}"),
                What::Size { words } => format!("size {words}"),
            };
            (e.who.name(), what)
        })
        .collect();
    assert_eq!(
        said,
        [
            ("Chief", "asked Form story, please.".to_owned()),
            ("Tech", "recorded form.gif 1".to_owned()),
            ("Tech", format!("reported {FORM} reported. false")),
            ("You", "said Ask for the email only. None".to_owned()),
            (
                "Tech",
                "said Raised as a follow-up. Some(\"Ask for the email only.\")".to_owned()
            ),
        ]
    );
    assert!(matches!(thread.entries[4].who, Who::Agent { id: TECH, .. }));
    assert_eq!(thread.about, "Story \u{b7} T-006 \u{b7} Done");
    assert!(thread.finished);
    assert_eq!(
        thread.reaches_words(),
        "This work is finished. A comment reaches Tech, which answers here; a change it asks \
         for is raised as new work under it."
    );

    let file = Thread::read(&log.state, Target::File(RECORDING)).expect("the file");
    assert_eq!(file.title, "form.gif");
    assert_eq!(
        file.reaches_words(),
        "A comment reaches Tech, which answers here."
    );
    assert_eq!(file.entries.len(), 1);
}

/// A log an earlier build wrote holds its tasks flat, with no parent and no spec: each is at the
/// top of the roadmap, folded or shown by its own status.
#[test]
fn tasks_from_a_log_before_the_tree_sit_at_the_top() {
    let mut log = Log::new();
    for (id, title) in [(50, "Old done"), (51, "Old in progress")] {
        log.push(ProjectEvent::TaskOpened {
            task: Task {
                id: TaskId::from_u128(id),
                title: title.into(),
                ask: "Do it.".into(),
                part: None,
                raised_by: Party::Builder,
                attachments: vec![],
                parent: None,
                serves: None,
                also_serves: vec![],
                spec_ids: vec![],
                codebases: vec![],
            },
            opening: Opening::Delegated(Assignment {
                delegator: Party::Builder,
                assignee: CHIEF,
                effort: Effort::Medium,
                models: vec![],
                parent_tier: None,
                handed_from: None,
                fresh: false,
            }),
        });
    }
    log.finish(TaskId::from_u128(50));
    let map = Roadmap::read(&log.state, &Folding::default());
    assert_eq!(
        titles(&map.rows),
        [(0, "Old in progress", Status::InProgress)],
        "it stays In progress"
    );
    assert!(
        !map.rows[0].live,
        "nothing reached the chief, so nobody is on it"
    );
    assert_eq!(map.finished, 1);
}

const LOSING: TaskId = TaskId::from_u128(60);

/// A report its delegator discards at review ends the task Discarded, not Done: its row says so,
/// it folds away with finished work, and the roll-up above it does not count it as done.
#[test]
fn a_report_discarded_at_review_shows_discarded_and_is_not_counted_done() {
    let mut log = every_status();
    log.open(LOSING, "Losing strategy", Some(SITE), Some(TECH));
    log.report(LOSING, Outcome::Completed);
    log.task(
        LOSING,
        TaskEvent::Reviewed(Verdict::Discard {
            reason: "The other strategy was faster.".into(),
        }),
    );
    let rec = log.state.task(LOSING).unwrap();
    assert!(
        matches!(&rec.state, TaskState::Cancelled(Some(a), Some(_)) if a.assignee == TECH),
        "it keeps its assignment and report: {:?}",
        rec.state
    );
    assert_eq!(
        TaskStatus::of(&log.state, rec).name(),
        "cancelled",
        "the status agents and the MCP read"
    );

    let folded = Roadmap::read(&log.state, &Folding::default());
    assert!(
        folded.rows.iter().all(|r| r.id != LOSING),
        "it is finished, so it folds away: {:#?}",
        titles(&folded.rows)
    );
    assert_eq!(folded.finished, 5, "it counts as finished work to fold");
    assert_eq!(
        row(&folded, SITE).below.map(|b| b.words()),
        Some("1 of 7 done, 1 failed \u{b7} 1 recording".to_owned()),
        "a discarded task is not done, and not counted among the tasks to do"
    );

    let shown = Roadmap::read(&log.state, &Folding::everything());
    let losing = row(&shown, LOSING);
    assert_eq!(losing.status, Status::Cancelled);
    assert_eq!(losing.status.label(), "Cancelled");
    let thread = Thread::read(&log.state, Target::Task(LOSING)).expect("the task");
    assert_eq!(
        thread.about,
        "Story \u{b7} T-013 \u{b7} Cancelled \u{b7} The other strategy was faster."
    );
    assert!(thread.finished);
}

const STEP: TaskId = TaskId::from_u128(70);

/// A worker with a task and no turn on it is not on it: the task stays In progress and shows waiting. While its turn on it
/// runs, and between turns while its driver lives, it is In progress, and so is the task above it.
/// Once that driver fails and nothing replaces it, nobody is on it again, and once the worker goes
/// idle with the task still open, nobody is either.
#[test]
fn a_task_shows_in_progress_only_while_its_assignee_is_on_it() {
    let mut log = Log::new();
    log.open(SITE, "Site epic", None, Some(CHIEF));
    log.open(FORM, "Form story", Some(SITE), Some(TECH));
    log.open(STEP, "Form step", Some(FORM), Some(UI));
    let status = |log: &Log, task| {
        let rec = log.state.task(task).unwrap();
        (
            Status::of(&log.state, rec),
            TaskStatus::of(&log.state, rec).name(),
        )
    };
    // In progress stays In progress: whether anyone is on it is its liveness, shown apart.
    let waiting = (Status::InProgress, "in_progress", false);
    let on_it = (Status::InProgress, "in_progress", true);
    let status = |log: &Log, task| {
        let (s, name) = status(log, task);
        (s, name, log.state.task_on(task))
    };
    for t in [SITE, FORM, STEP] {
        assert_eq!(status(&log, t), waiting, "nothing reached anyone yet");
    }
    let rec = log.state.task(STEP).unwrap();
    assert_eq!(
        x100_core::task_search::status_words(&log.state, rec),
        "In progress \u{b7} waiting"
    );

    let driver = log.turn_on(UI, STEP);
    for t in [SITE, FORM, STEP] {
        assert_eq!(
            status(&log, t),
            on_it,
            "the worker's turn runs, so it and the work above it are live"
        );
    }
    assert!(log.state.task_is_live(STEP));

    log.driver(driver, DriverEvent::TurnEnded);
    assert_eq!(
        status(&log, STEP),
        on_it,
        "between turns its driver still acts for the task"
    );

    log.driver(driver, DriverEvent::Failed(Failure::StreamBroke));
    for t in [SITE, FORM, STEP] {
        assert_eq!(
            status(&log, t),
            waiting,
            "its driver failed and none replaced it"
        );
    }
    assert!(!log.state.task_is_live(STEP));

    let again = log.start_driver(UI, Some(STEP));
    log.driver(again, DriverEvent::TurnStarted { given: vec![] });
    assert_eq!(status(&log, STEP), on_it, "a new driver took it over");
    log.driver(again, DriverEvent::TurnEnded);
    log.driver(
        again,
        DriverEvent::Retired(x100_core::driver::RetireReason::WarmTooLong),
    );
    log.push(ProjectEvent::Agent {
        agent: UI,
        event: AgentEvent::WentIdle,
    });
    assert_eq!(
        status(&log, STEP),
        waiting,
        "the worker went idle without reporting, so nobody is on it"
    );
}

/// A lead given several tasks works one at a time: the one its turn runs on shows In progress and
/// the others waiting, though all are In progress.
#[test]
fn a_lead_holding_several_tasks_is_on_only_the_one_it_works() {
    let mut log = Log::new();
    log.open(SITE, "Site epic", None, Some(CHIEF));
    let stories = [FORM, MERGING, HALTED];
    for (t, title) in stories.into_iter().zip(["Form", "Merging", "Halted"]) {
        log.open(t, title, Some(SITE), Some(TECH));
        log.deliver(TECH, t);
    }
    log.turn_on(TECH, MERGING);
    let shown: Vec<_> = stories
        .iter()
        .map(|t| {
            let rec = log.state.task(*t).unwrap();
            assert!(matches!(rec.state, TaskState::InProgress(_)));
            Status::of(&log.state, rec)
        })
        .collect();
    assert_eq!(shown, [Status::InProgress; 3]);
    let live: Vec<bool> = stories.iter().map(|t| log.state.task_on(*t)).collect();
    assert_eq!(live, [false, true, false]);
    let map = Roadmap::read(&log.state, &Folding::default());
    assert_eq!(row(&map, MERGING).status.label(), "In progress");
    assert!(row(&map, MERGING).live && !row(&map, FORM).live);
    assert_eq!(
        row(&map, SITE).status,
        Status::InProgress,
        "the epic's work is in progress below it"
    );
}

#[test]
fn tasks_expose_multi_spec_line_item_links_and_specs_list_linked_tasks() {
    use x100_client::roadmap::{SpecLink, tasks_for_spec};
    use x100_core::spec::{SpecRevision, SpecStatus};

    let mut log = Log::new();
    log.push(ProjectEvent::SpecWritten(SpecRevision {
        kind: SpecKind::Brd,
        author: CHIEF,
        revision: 1,
        status: SpecStatus::Approved,
        body: "# BRD\n## Goals\n- BRD-1: Local-first\n".into(),
    }));
    log.push(ProjectEvent::SpecWritten(SpecRevision {
        kind: SpecKind::Add,
        author: TECH,
        revision: 1,
        status: SpecStatus::Draft,
        body: "# ADD\n## Storage\n- ADD-1: Append-only log\n".into(),
    }));
    let epic = TaskId::from_u128(70);
    log.push(ProjectEvent::TaskOpened {
        task: Task {
            id: epic,
            title: "Local storage".into(),
            ask: "Implement it.".into(),
            part: None,
            raised_by: Party::Agent(CHIEF),
            attachments: vec![],
            parent: None,
            serves: Some(SpecPart {
                spec: SpecKind::Brd,
                section: Some("Goals".into()),
                item: Some("BRD-1: Local-first".into()),
            }),
            also_serves: vec![SpecPart {
                spec: SpecKind::Add,
                section: Some("Storage".into()),
                item: Some("ADD-1: Append-only log".into()),
            }],
            spec_ids: vec![],
            codebases: vec![],
        },
        opening: Opening::Delegated(Assignment {
            delegator: Party::Builder,
            assignee: CHIEF,
            effort: Effort::High,
            models: vec![],
            parent_tier: None,
            handed_from: None,
            fresh: false,
        }),
    });

    let map = Roadmap::read(&log.state, &Folding::default());
    assert_eq!(row(&map, epic).serves, vec!["BRD-1", "ADD-1"]);
    let thread = Thread::read(&log.state, Target::Task(epic)).unwrap();
    assert_eq!(
        thread.spec_links,
        vec![
            SpecLink {
                spec: SpecKind::Brd,
                section: Some("Goals".into()),
                item: Some("BRD-1: Local-first".into()),
                label: "BRD: Goals > BRD-1: Local-first".into(),
                missing: false,
            },
            SpecLink {
                spec: SpecKind::Add,
                section: Some("Storage".into()),
                item: Some("ADD-1: Append-only log".into()),
                label: "ADD: Storage > ADD-1: Append-only log".into(),
                missing: false,
            },
        ]
    );
    let brd_tasks = tasks_for_spec(&log.state, SpecKind::Brd);
    assert_eq!(brd_tasks.len(), 1);
    assert_eq!(brd_tasks[0].code, "T-001");
    assert_eq!(brd_tasks[0].targets, vec!["Goals > BRD-1: Local-first"]);

    let add_tasks = tasks_for_spec(&log.state, SpecKind::Add);
    assert_eq!(add_tasks.len(), 1);
    assert_eq!(
        add_tasks[0].targets,
        vec!["Storage > ADD-1: Append-only log"]
    );
    assert!(tasks_for_spec(&log.state, SpecKind::Prd).is_empty());

    // Dropping the item from BRD marks that link as missing.
    log.push(ProjectEvent::SpecWritten(SpecRevision {
        kind: SpecKind::Brd,
        author: CHIEF,
        revision: 2,
        status: SpecStatus::Approved,
        body: "# BRD\n## Goals\n- BRD-2: Something else\n".into(),
    }));
    let thread = Thread::read(&log.state, Target::Task(epic)).unwrap();
    assert!(thread.spec_links[0].missing);
    assert!(!thread.spec_links[1].missing);
}

#[test]
fn spec_items_list_numbered_lettered_and_bulleted_points_with_threads() {
    use x100_client::roadmap::spec_items;
    use x100_core::spec::{SpecRevision, SpecStatus};

    let mut log = Log::new();
    log.push(ProjectEvent::SpecWritten(SpecRevision {
        kind: SpecKind::Prd,
        author: CHIEF,
        revision: 1,
        status: SpecStatus::Draft,
        body: "# PRD\n## Auth\n1. PRD-1: Passwordless login\na) Magic links expire in 15m\n- Audit login attempts\n"
            .into(),
    }));
    let prd1 = Target::SpecItem {
        spec: SpecKind::Prd,
        item: "PRD-1".into(),
    };
    assert_eq!(prd1.to_string(), "spec:prd:PRD-1");
    assert_eq!("spec:prd:PRD-1".parse::<Target>().unwrap(), prd1);

    log.comment(
        50,
        prd1.clone(),
        Party::Builder,
        None,
        "Add passkey support.",
    );
    log.comment(
        51,
        prd1.clone(),
        Party::Agent(CHIEF),
        Some(50),
        "Added passkeys to PRD-1.",
    );

    let items = spec_items(&log.state, SpecKind::Prd);
    assert_eq!(items.len(), 3);
    assert_eq!(items[0].marker.as_deref(), Some("1."));
    assert_eq!(items[0].code.as_deref(), Some("PRD-1"));
    assert_eq!(items[0].comments, 2);
    assert_eq!(items[1].marker.as_deref(), Some("a)"));
    assert_eq!(items[2].marker, None);

    let thread = Thread::read(&log.state, prd1.clone()).expect("spec item thread");
    assert_eq!(thread.title, "PRD-1: Passwordless login");
    assert_eq!(thread.about, "PRD \u{b7} Auth");
    assert_eq!(thread.reaches, "Chief");
    assert_eq!(thread.entries.len(), 2);

    // Revising the spec to drop PRD-1 keeps the thread visible as removed.
    log.push(ProjectEvent::SpecWritten(SpecRevision {
        kind: SpecKind::Prd,
        author: CHIEF,
        revision: 2,
        status: SpecStatus::Approved,
        body: "# PRD\n## Auth\n1. PRD-2: SSO only\n".into(),
    }));
    let after = spec_items(&log.state, SpecKind::Prd);
    assert!(
        after
            .iter()
            .any(|r| r.code.as_deref() == Some("PRD-2") && !r.removed)
    );
    assert!(
        after
            .iter()
            .any(|r| r.target == prd1 && r.removed && r.comments == 2)
    );
}

#[test]
fn a_task_linked_to_a_first_class_spec_by_id_shows_the_spec_in_its_row() {
    use x100_core::id::{SpecDocId, SpecId};
    use x100_core::spec::{SpecDocument, SpecStatus, Specification};
    let mut log = Log::new();
    let doc = SpecDocId::from_u128(4001);
    log.push(ProjectEvent::SpecDocumentWritten(SpecDocument {
        id: doc,
        title: "Architecture".into(),
        description: "Core architecture specs".into(),
        status: SpecStatus::Draft,
        author: CHIEF,
        revision: 1,
    }));
    let spec = SpecId::from_u128(4002);
    log.push(ProjectEvent::SpecificationWritten(Specification {
        id: spec,
        doc,
        code: Some("ARCH-7".into()),
        title: "Event log".into(),
        body: "All state derives from events.".into(),
        category: "Storage".into(),
        subcategory: None,
        order: 0,
        status: SpecStatus::Approved,
        author: CHIEF,
        revision: 1,
    }));
    let id = TaskId::from_u128(4003);
    log.push(ProjectEvent::TaskOpened {
        task: Task {
            id,
            title: "Log the events".into(),
            ask: "Keep the log.".into(),
            part: None,
            raised_by: Party::Agent(CHIEF),
            attachments: vec![],
            parent: None,
            serves: None,
            also_serves: vec![],
            spec_ids: vec![spec],
            codebases: vec![],
        },
        opening: Opening::Raised,
    });
    let map = Roadmap::read(&log.state, &Folding::default());
    assert!(
        row(&map, id).serves.iter().any(|s| s == "ARCH-7"),
        "the Tasks row names the spec it serves: {:?}",
        row(&map, id).serves
    );
}

/// A Specs row shows the first-class title: a generated item's own words, a curated one as it was
/// written, and a curated item the Markdown no longer says is still listed, by its title.
#[test]
fn spec_rows_show_first_class_titles_and_keep_curated_items_the_document_omits() {
    use x100_client::roadmap::spec_items;
    use x100_core::id::{SpecDocId, SpecId};
    use x100_core::spec::{SpecRevision, SpecStatus, Specification};

    let mut log = Log::new();
    log.push(ProjectEvent::SpecWritten(SpecRevision {
        kind: SpecKind::Brd,
        author: CHIEF,
        revision: 1,
        status: SpecStatus::Draft,
        body: "# BRD\n## Control\n- BRD-1: The builder controls the team.\n- BRD-2 The daemon owns state.\n- **BRD-4** Wrapped code, clean title.\n"
            .into(),
    }));
    let curated = SpecId::from_u128(9100);
    log.push(ProjectEvent::SpecificationWritten(Specification {
        id: curated,
        doc: SpecDocId::legacy(SpecKind::Brd),
        code: Some("BRD-9".into()),
        title: "Acceptance is a builder decision".into(),
        body: "Only the builder accepts work.".into(),
        category: "Control".into(),
        subcategory: None,
        order: 9,
        status: SpecStatus::Approved,
        author: CHIEF,
        revision: 1,
    }));
    // The curated item has a thread, so it is listed as the document does not say it.
    log.comment(
        60,
        Target::Spec(curated),
        Party::Builder,
        None,
        "Keep this one.",
    );

    let rows = spec_items(&log.state, SpecKind::Brd);
    let title = |code: &str| {
        rows.iter()
            .find(|r| r.code.as_deref() == Some(code))
            .map(|r| r.title.clone())
    };
    assert_eq!(
        title("BRD-1").as_deref(),
        Some("The builder controls the team.")
    );
    assert_eq!(title("BRD-2").as_deref(), Some("The daemon owns state."));
    assert_eq!(
        title("BRD-4").as_deref(),
        Some("Wrapped code, clean title."),
        "a formatted code is not part of the title"
    );
    assert_eq!(
        title("BRD-9").as_deref(),
        Some("Acceptance is a builder decision"),
        "listed although the document does not say it"
    );
    assert!(
        rows.iter().all(|r| r.title != "BRD-1"),
        "no row is titled by its code"
    );
}

/// Well after the log's last event, so the timeline's span dwarfs a planned task's slot.
fn later_now(log: &Log) -> Timestamp {
    Timestamp::from_millis(1_000 * (log.seq + 10_000))
}

fn lane<'a>(tl: &'a Timeline, name: &str) -> &'a Lane {
    tl.lanes
        .iter()
        .find(|l| l.name == name)
        .unwrap_or_else(|| panic!("no lane {name}"))
}

fn lines(lane: &Lane) -> Vec<(usize, TaskId, bool)> {
    lane.lines
        .iter()
        .map(|l| (l.depth, l.id, l.bar.is_some()))
        .collect()
}

/// One lane per worker, each task grouped under the tasks it is under, and the work not started
/// laid after now in the order it will run.
#[test]
fn the_timeline_has_a_lane_per_worker_grouped_by_the_tree() {
    let log = every_status();
    let now = later_now(&log);
    let tl = timeline::lay_out(&log.state, &TaskFilter::default(), &[], now, &[]);
    let chief = log.state.agent(CHIEF).unwrap().role.clone();
    let names: Vec<&str> = tl.lanes.iter().map(|l| l.name.as_str()).collect();
    let mut sorted = vec![chief.as_str(), "Tech", "UI"];
    sorted.sort();
    sorted.push("Not assigned");
    assert_eq!(names, sorted, "named lanes in order, the unassigned last");
    assert_eq!(
        lines(lane(&tl, "UI")),
        vec![
            (0, SHIPPED, false),
            (1, SHIPPED_STORY, false),
            (2, SHIPPED_STEP, true),
            (0, SITE, false),
            (1, HALTED, false),
            (2, HALTED_STEP, true),
        ],
        "the finished step first, each under its epic and story"
    );
    let unassigned = lane(&tl, "Not assigned");
    assert_eq!(
        lines(unassigned),
        vec![
            (0, SITE, false),
            (1, FORM, false),
            (2, FOLLOW_UP, true),
            (0, LATER, true),
        ],
        "planned work in the order it was opened"
    );
    let bar = |id: TaskId| {
        unassigned
            .lines
            .iter()
            .find(|l| l.id == id)
            .unwrap()
            .bar
            .unwrap()
    };
    assert!(bar(FOLLOW_UP).planned && bar(LATER).planned);
    assert_eq!(bar(FOLLOW_UP).from, now, "planned work starts after now");
    assert_eq!(
        bar(LATER).from,
        bar(FOLLOW_UP).to,
        "and runs one after another"
    );
    assert!(tl.until >= bar(LATER).to && tl.from <= now);
}

const QUEUED_FIRST: TaskId = TaskId::from_u128(50);
const QUEUED_NEXT: TaskId = TaskId::from_u128(51);

/// Two steps queued for UI under the site, the first queued first.
fn queued(log: &mut Log) {
    for (id, title) in [(QUEUED_FIRST, "Queued first"), (QUEUED_NEXT, "Queued next")] {
        log.push(ProjectEvent::TaskOpened {
            task: Task {
                id,
                title: title.into(),
                ask: format!("{title}, please."),
                part: None,
                raised_by: Party::Agent(CHIEF),
                attachments: vec![],
                parent: Some(SITE),
                serves: None,
                also_serves: vec![],
                spec_ids: vec![],
                codebases: vec![],
            },
            opening: Opening::Delegated(Assignment {
                delegator: Party::Agent(CHIEF),
                assignee: UI,
                effort: Effort::Medium,
                models: vec![],
                parent_tier: None,
                handed_from: None,
                fresh: false,
            }),
        });
    }
}

/// In a lane, what is done comes first, then what runs, then the queue: longest queued first,
/// unless one is urgent.
#[test]
fn a_lane_runs_in_queue_order_and_an_urgent_task_goes_first() {
    let mut log = every_status();
    queued(&mut log);
    let ui = |log: &Log| {
        let tl = timeline::lay_out(&log.state, &TaskFilter::default(), &[], later_now(log), &[]);
        lines(lane(&tl, "UI"))
    };
    let site_part = |first: TaskId, next: TaskId| {
        vec![
            (0, SHIPPED, false),
            (1, SHIPPED_STORY, false),
            (2, SHIPPED_STEP, true),
            (0, SITE, false),
            (1, HALTED, false),
            (2, HALTED_STEP, true),
            (1, first, true),
            (1, next, true),
        ]
    };
    assert_eq!(ui(&log), site_part(QUEUED_FIRST, QUEUED_NEXT));
    log.task(QUEUED_NEXT, TaskEvent::PrioritySet(Priority::Urgent));
    assert_eq!(ui(&log), site_part(QUEUED_NEXT, QUEUED_FIRST));
    let now = later_now(&log);
    let tl = timeline::lay_out(&log.state, &TaskFilter::default(), &[], now, &[]);
    let urgent = lane(&tl, "UI")
        .lines
        .iter()
        .find(|l| l.id == QUEUED_NEXT)
        .unwrap()
        .bar
        .unwrap();
    assert_eq!((urgent.from, urgent.planned), (now, true));
}

#[test]
fn the_timeline_takes_the_filter_the_log_s_times_and_folds_a_lane() {
    let log = every_status();
    let now = later_now(&log);
    let planned = TaskFilter {
        status: vec![TaskStatus::Open],
        ..TaskFilter::default()
    };
    let tl = timeline::lay_out(&log.state, &planned, &[], now, &[]);
    assert_eq!(
        tl.lanes.iter().map(|l| l.name.as_str()).collect::<Vec<_>>(),
        vec!["Not assigned"]
    );
    let opened = log.state.task(HALTED_STEP).unwrap().opened;
    let started = opened + std::time::Duration::from_secs(5);
    let times = [TaskTimes {
        task: HALTED_STEP,
        opened,
        started: Some(started),
        reported: None,
        finished: None,
    }];
    let tl = timeline::lay_out(
        &log.state,
        &TaskFilter::default(),
        &times,
        now,
        &[Some(TECH)],
    );
    let step = lane(&tl, "UI")
        .lines
        .iter()
        .find(|l| l.id == HALTED_STEP)
        .unwrap()
        .bar
        .unwrap();
    assert_eq!((step.from, step.to, step.planned), (started, now, false));
    let tech = lane(&tl, "Tech");
    assert!(tech.collapsed && tech.lines.is_empty() && tech.tasks > 0);
}

/// The status control offers the core's statuses in its order, a column says when one of its
/// fields is set, and clearing the column shows everything again.
#[test]
fn a_field_s_choices_toggle_the_shared_filter_and_its_column_clears_it() {
    let log = every_status();
    let now = later_now(&log);
    let mut filter = TaskFilter::default();
    let statuses = Field::Status.choices(&log.state, &filter, now);
    assert_eq!(
        statuses
            .iter()
            .map(|c| c.label.as_str())
            .collect::<Vec<_>>(),
        task_search::ALL
            .iter()
            .map(|s| s.label())
            .collect::<Vec<_>>()
    );
    assert!(statuses.iter().all(|c| !c.on));
    task_view::toggle(&mut filter, &Value::Status(TaskStatus::InReview), now);
    task_view::toggle(&mut filter, &Value::Status(TaskStatus::Open), now);
    assert_eq!(
        filter.status,
        vec![TaskStatus::Open, TaskStatus::InReview],
        "in the core's order"
    );
    assert!(Column::Status.is_set(&filter) && !Column::Task.is_set(&filter));
    assert_eq!(
        Field::Status.summary(&log.state, &filter, now),
        "Status: Open, In review"
    );
    let shown = Roadmap::read(
        &log.state,
        &Folding {
            filter: filter.clone(),
            ..Folding::default()
        },
    );
    assert!(
        shown
            .rows
            .iter()
            .filter(|r| !r.context)
            .all(|r| matches!(r.status, Status::Open | Status::InReview { .. })),
        "{:?}",
        titles(&shown.rows)
    );
    assert!(
        shown.rows.iter().any(|r| r.context),
        "the epics above them stay as context"
    );
    task_view::toggle(&mut filter, &Value::Status(TaskStatus::InReview), now);
    assert_eq!(
        filter.status,
        vec![TaskStatus::Open],
        "a second click turns it off"
    );

    let roles = Field::Assignee.choices(&log.state, &filter, now);
    assert!(roles.iter().any(|c| c.label == "UI"));
    task_view::toggle(&mut filter, &Value::Assignee("UI".into()), now);
    assert!(Column::Workers.is_set(&filter));
    Column::Status.clear(&mut filter);
    Column::Workers.clear(&mut filter);
    assert!(filter.is_empty());
}

#[test]
fn an_opened_choice_stays_chosen_as_time_passes_and_turns_off_again() {
    let log = every_status();
    // A clock of today's: a week back from it is long after the epoch.
    let now = Timestamp::from_millis(1_764_547_200_000);
    let week = task_view::OPENED[1].1;
    let mut filter = TaskFilter::default();
    task_view::toggle(&mut filter, &Value::Opened(week), now);
    assert!(Field::Opened.is_set(&filter));
    let later = now + std::time::Duration::from_secs(3600);
    let on: Vec<String> = Field::Opened
        .choices(&log.state, &filter, later)
        .into_iter()
        .filter(|c| c.on)
        .map(|c| c.label)
        .collect();
    assert_eq!(on, vec!["Last 7 days".to_owned()]);
    task_view::toggle(&mut filter, &Value::Opened(week), later);
    assert!(!Field::Opened.is_set(&filter));
}

#[test]
fn every_field_belongs_to_one_column() {
    for f in Field::EVERY {
        assert!(
            Column::EVERY
                .iter()
                .filter(|c| c.fields().contains(&f))
                .count()
                == 1
        );
        assert!(f.column().fields().contains(&f));
    }
}
