use std::collections::BTreeSet;
use std::time::Duration;

use x100_core::action::AskMeAbout;
use x100_core::agent::{Agent, Position};
use x100_core::appearance::Appearance;
use x100_core::comment::Said;
use x100_core::effort::{Effort, EffortRange};
use x100_core::event::{Envelope, ProjectEvent, Seq};
use x100_core::evidence::Shown;
use x100_core::fold::{Corrupt, ProjectState, TaskOutcome};
use x100_core::git::CommitId;
use x100_core::harness::ModelName;
use x100_core::id::{AgentId, HarnessId, MachineId, RunId, TaskId};
use x100_core::money::Money;
use x100_core::party::{Actor, Party};
use x100_core::project::Settings;
use x100_core::run::{Lease, LeaseEvent, LeaseGrant, LeaseStart, Run, RunEvent, RunPurpose, View};
use x100_core::size::{MEANINGS, Size, SizeChange};
use x100_core::spec::{SpecKind, SpecPart};
use x100_core::task::{Assignment, Opening, Outcome, Report, Task, TaskEvent, Verdict};
use x100_core::time::Timestamp;

const CHIEF: AgentId = AgentId::from_u128(1);
const TECH: AgentId = AgentId::from_u128(2);
const DESIGN: AgentId = AgentId::from_u128(3);
const WORKER: AgentId = AgentId::from_u128(4);

const EPIC: TaskId = TaskId::from_u128(10);
const STORY: TaskId = TaskId::from_u128(11);
const STEP: TaskId = TaskId::from_u128(12);
const IDEA: TaskId = TaskId::from_u128(13);
const LOOSE: TaskId = TaskId::from_u128(14);

fn size(n: u8) -> Size {
    Size::new(n).unwrap()
}

struct Log {
    state: ProjectState,
    seq: u64,
}

impl Log {
    fn push_by(&mut self, by: Actor, event: ProjectEvent) -> Seq {
        self.seq += 1;
        let envelope = Envelope {
            seq: Seq(self.seq),
            at: Timestamp::from_millis(1_000 * self.seq),
            by,
            event,
        };
        let folded: Result<_, Corrupt> =
            self.state.apply(&envelope).map(drop).map_err(|e| *e.cause);
        folded.expect("the event folds");
        Seq(self.seq)
    }

    fn task_by(&mut self, by: Actor, task: TaskId, event: TaskEvent) -> Seq {
        self.push_by(by, ProjectEvent::Task { task, event })
    }

    fn open(&mut self, id: TaskId, title: &str, raised_by: AgentId, parent: Option<TaskId>) {
        self.push_by(
            Actor::Agent(raised_by),
            ProjectEvent::TaskOpened {
                task: Task {
                    id,
                    title: title.into(),
                    ask: "Do it.".into(),
                    part: None,
                    raised_by: Party::Agent(raised_by),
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
                opening: Opening::Raised,
            },
        );
    }

    fn delegate(&mut self, task: TaskId, delegator: Party, assignee: AgentId) {
        let by = match delegator {
            Party::Builder => Actor::Builder,
            Party::Agent(a) => Actor::Agent(a),
        };
        self.task_by(
            by,
            task,
            TaskEvent::Delegated(Assignment::new(delegator, assignee, Effort::Medium)),
        );
        if delegator != Party::Builder {
            self.task_by(Actor::Agent(assignee), task, TaskEvent::Started);
        }
    }

    fn drive(&mut self, lease: Lease, agent: AgentId) {
        self.push_by(
            Actor::Daemon,
            ProjectEvent::RunOpened(Run {
                id: lease.run,
                agent,
                purpose: RunPurpose::Work,
                task: None,
                parent: None,
            }),
        );
        self.push_by(
            Actor::Daemon,
            ProjectEvent::Run {
                run: lease.run,
                event: RunEvent::LeaseGranted {
                    generation: lease.generation,
                    grant: LeaseGrant {
                        harness: HarnessId::from_u128(1),
                        model: ModelName("m".into()),
                        effort: Effort::Medium,
                        machine: MachineId::from_u128(1),
                        view: View::Headless,
                        why: LeaseStart::Wake,
                        chosen: Default::default(),
                    },
                },
            },
        );
    }

    fn turn(&mut self, lease: Lease) {
        for event in [
            LeaseEvent::TurnStarted { given: vec![] },
            LeaseEvent::TurnEnded,
        ] {
            self.push_by(Actor::Daemon, ProjectEvent::Lease { lease, event });
        }
    }
}

fn project() -> Log {
    let mut log = Log {
        state: ProjectState::default(),
        seq: 0,
    };
    log.push_by(
        Actor::Daemon,
        ProjectEvent::Created {
            name: "Fernleaf".into(),
            ceo: CHIEF,
            charter: "Run it.".into(),
            effort: EffortRange::FULL,
            settings: Settings {
                ask_me_about: AskMeAbout::MediumAndUp,
                budget: Money::from_micros(10_000_000),

                review: Default::default(),
                sandbox: Default::default(),

                remote_repo: false,
                after_merge: None,
                allowed: BTreeSet::new(),
                reflection: Default::default(),
            },
        },
    );
    for (id, role, position) in [
        (
            TECH,
            "Tech",
            Position::TeamLead {
                effort: EffortRange::FULL,
                budget: Money::from_micros(1_000_000),
            },
        ),
        (
            DESIGN,
            "Design",
            Position::TeamLead {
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
        log.push_by(
            Actor::Daemon,
            ProjectEvent::AgentAdded(Agent {
                id,
                role: role.into(),
                charter: "Work.".into(),
                position,
                appearance: Appearance::default(),
                max_concurrency: 1,
            }),
        );
    }
    log.open(EPIC, "Waitlist", CHIEF, None);
    log.delegate(EPIC, Party::Builder, CHIEF);
    log.open(STORY, "Waitlist form", CHIEF, Some(EPIC));
    log.delegate(STORY, Party::Agent(CHIEF), TECH);
    log.open(STEP, "Write the form", TECH, Some(STORY));
    log.delegate(STEP, Party::Agent(TECH), WORKER);
    log.open(IDEA, "Field list", TECH, Some(STORY));
    log.open(LOOSE, "Design the page", CHIEF, Some(EPIC));
    log
}

fn size_set(n: u8, why: &str) -> TaskEvent {
    TaskEvent::SizeSet {
        size: size(n),
        why: why.into(),
    }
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

#[test]
fn only_one_to_five_is_a_size_and_the_refusal_quotes_the_scale() {
    let scale = "1 Very simple: a contained change with one obvious way to do it.\n\
                 2 Simple: small and well understood, touching a few places, with little review.\n\
                 3 Medium: real work across a few areas, some design choices, a review round likely.\n\
                 4 Complex: large or uncertain, several areas or agents, rework or questions likely.\n\
                 5 Very complex: large, uncertain and dependent. Split it into stories before starting.";
    assert_eq!(x100_core::size::scale(), scale);
    for n in 1..=5u8 {
        let s = Size::new(n).unwrap();
        assert_eq!(s.get(), n);
        assert_eq!(serde_json::to_value(s).unwrap(), serde_json::json!(n));
        assert_eq!(
            serde_json::from_value::<Size>(serde_json::json!(n)).unwrap(),
            s
        );
        assert_eq!(s.badge(), format!("S{n}"));
        assert_eq!(
            s.words(),
            format!("{n} ({})", MEANINGS[usize::from(n) - 1].1)
        );
    }
    let refusal = |n: i64| {
        serde_json::from_value::<Size>(serde_json::json!(n))
            .unwrap_err()
            .to_string()
    };
    for n in [0, 6, 300, -1] {
        assert_eq!(
            refusal(n),
            format!("{n} is not a size: a size is a whole number from 1 to 5. The scale:\n{scale}"),
            "{n}"
        );
    }
    assert!(Size::new(0).is_err() && Size::new(6).is_err());
    assert!(serde_json::from_value::<Size>(serde_json::json!("3")).is_err());
    assert!(serde_json::from_value::<Size>(serde_json::json!(2.5)).is_err());
    assert!(
        x100_core::size::guidance().ends_with(&format!("The scale: {}", scale.replace('\n', " ")))
    );
}

#[test]
fn each_set_and_change_is_an_entry_in_the_timeline_naming_who_and_why() {
    let mut log = project();
    assert_eq!(log.state.task(STEP).unwrap().size, None);
    let first = log.task_by(Actor::Agent(TECH), STEP, size_set(3, "set when delegated"));
    let second = log.task_by(
        Actor::Agent(TECH),
        STEP,
        size_set(4, "The validation touches the API."),
    );
    let third = log.task_by(Actor::Builder, STEP, size_set(2, "It is only copy."));
    let rec = log.state.task(STEP).unwrap();
    assert_eq!(rec.size, Some(size(2)));
    let at = |seq: Seq| Timestamp::from_millis(1_000 * seq.0);
    let expected = vec![
        SizeChange {
            seq: first,
            at: at(first),
            by: Actor::Agent(TECH),
            from: None,
            to: size(3),
            why: "set when delegated".into(),
        },
        SizeChange {
            seq: second,
            at: at(second),
            by: Actor::Agent(TECH),
            from: Some(size(3)),
            to: size(4),
            why: "The validation touches the API.".into(),
        },
        SizeChange {
            seq: third,
            at: at(third),
            by: Actor::Builder,
            from: Some(size(4)),
            to: size(2),
            why: "It is only copy.".into(),
        },
    ];
    assert_eq!(rec.sizes, expected);
    let timeline: Vec<_> = rec
        .thread
        .iter()
        .map(|e| match &e.said {
            Said::Size(c) => (e.seq, c.by, c.words()),
            other => panic!("only sizes were said: {other:?}"),
        })
        .collect();
    assert_eq!(
        timeline,
        [
            (
                first,
                Actor::Agent(TECH),
                "set the size to 3 (Medium): set when delegated".to_owned()
            ),
            (
                second,
                Actor::Agent(TECH),
                "changed the size from 3 (Medium) to 4 (Complex): The validation touches the API."
                    .to_owned()
            ),
            (
                third,
                Actor::Builder,
                "changed the size from 4 (Complex) to 2 (Simple): It is only copy.".to_owned()
            ),
        ]
    );
}

#[test]
fn only_the_delegator_or_the_builder_may_change_a_size() {
    let log = project();
    let s = &log.state;
    let agent = |a| Actor::Agent(a);
    for task in [EPIC, STORY, STEP, IDEA, LOOSE] {
        assert_eq!(s.size_authority(task, Actor::Builder), Ok(()), "{task}");
    }
    assert_eq!(s.size_authority(STEP, agent(TECH)), Ok(()));
    assert_eq!(s.size_authority(STORY, agent(CHIEF)), Ok(()));
    let refusal = |task: TaskId| {
        format!(
            "you did not delegate task {task}: only its delegator or the builder changes its \
             size. Say in a comment on the task what you think its size should be"
        )
    };
    assert_eq!(s.size_authority(STEP, agent(WORKER)), Err(refusal(STEP)));
    assert_eq!(s.size_authority(STEP, agent(DESIGN)), Err(refusal(STEP)));
    assert_eq!(s.size_authority(STEP, agent(CHIEF)), Err(refusal(STEP)));
    assert_eq!(s.size_authority(STORY, agent(TECH)), Err(refusal(STORY)));
    assert_eq!(s.size_authority(EPIC, agent(CHIEF)), Err(refusal(EPIC)));
    assert_eq!(s.size_authority(IDEA, agent(TECH)), Ok(()));
    assert_eq!(s.size_authority(LOOSE, agent(CHIEF)), Ok(()));
    assert_eq!(s.size_authority(IDEA, agent(DESIGN)), Err(refusal(IDEA)));
    assert_eq!(s.size_authority(IDEA, agent(WORKER)), Err(refusal(IDEA)));
    assert_eq!(
        s.size_authority(IDEA, Actor::Daemon),
        Err("the daemon does not size tasks".into())
    );
    assert_eq!(s.size_authority(IDEA, agent(CHIEF)), Ok(()));
    assert_eq!(s.size_authority(LOOSE, agent(TECH)), Err(refusal(LOOSE)));
}

#[test]
fn a_size_is_not_changed_once_the_work_is_done_or_cancelled() {
    let mut log = project();
    log.task_by(
        Actor::Agent(TECH),
        IDEA,
        TaskEvent::Cancelled {
            reason: "No need.".into(),
        },
    );
    assert_eq!(
        log.state.size_authority(IDEA, Actor::Builder),
        Err(format!(
            "task {IDEA} is Cancelled: it has no size to change"
        ))
    );
    log.task_by(
        Actor::Agent(WORKER),
        STEP,
        TaskEvent::Reported(report("Done.")),
    );
    log.task_by(
        Actor::Agent(TECH),
        STEP,
        TaskEvent::Reviewed(Verdict::Accept),
    );
    assert_eq!(log.state.size_authority(STEP, Actor::Builder), Ok(()));
    log.task_by(
        Actor::Daemon,
        STEP,
        TaskEvent::Merged {
            commit: CommitId("c".into()),
        },
    );
    assert_eq!(
        log.state.size_authority(STEP, Actor::Builder),
        Err(format!(
            "task {STEP} is Done: its size is the estimate it was worked to"
        ))
    );
}

#[test]
fn outcomes_hold_the_size_beside_turns_send_backs_and_the_time_to_done() {
    let mut log = project();
    let opened = log.state.task(STEP).unwrap().opened;
    log.task_by(Actor::Agent(TECH), STEP, size_set(3, "set when delegated"));
    log.task_by(
        Actor::Agent(TECH),
        STEP,
        size_set(4, "More than it looked."),
    );
    let lease = Lease::first(RunId::from_u128(900));
    log.drive(lease, WORKER);
    log.turn(lease);
    log.turn(lease);
    assert_eq!(
        log.state.task(STEP).unwrap().outcome(),
        TaskOutcome {
            task: STEP,
            size: Some(size(4)),
            first_size: Some(size(3)),
            turns: 2,
            send_backs: 0,
            time_to_done: None,
        }
    );
    log.task_by(
        Actor::Agent(WORKER),
        STEP,
        TaskEvent::Reported(report("First try.")),
    );
    log.task_by(
        Actor::Agent(TECH),
        STEP,
        TaskEvent::Reviewed(Verdict::SendBack {
            note: "Tests fail.".into(),
            effort: None,
        }),
    );
    log.turn(lease);
    log.task_by(
        Actor::Agent(WORKER),
        STEP,
        TaskEvent::Reported(report("Second try.")),
    );
    log.task_by(
        Actor::Agent(TECH),
        STEP,
        TaskEvent::Reviewed(Verdict::Accept),
    );
    let merged = log.task_by(
        Actor::Daemon,
        STEP,
        TaskEvent::Merged {
            commit: CommitId("c".into()),
        },
    );
    let done_after = Timestamp::from_millis(1_000 * merged.0).since(opened);
    assert_eq!(
        log.state.task(STEP).unwrap().outcome(),
        TaskOutcome {
            task: STEP,
            size: Some(size(4)),
            first_size: Some(size(3)),
            turns: 3,
            send_backs: 1,
            time_to_done: Some(done_after),
        }
    );
    assert_eq!(opened, Timestamp::from_millis(10_000));
    assert_eq!(done_after, Duration::from_millis(1_000 * merged.0 - 10_000));
    let all = log.state.outcomes();
    assert_eq!(
        all.iter().map(|o| o.task).collect::<Vec<_>>(),
        [EPIC, STORY, STEP, IDEA, LOOSE]
    );
    assert_eq!(
        all[3],
        TaskOutcome {
            task: IDEA,
            size: None,
            first_size: None,
            turns: 0,
            send_backs: 0,
            time_to_done: None,
        }
    );
    log.task_by(Actor::Agent(TECH), IDEA, size_set(5, "set when raised"));
    log.task_by(Actor::Builder, IDEA, size_set(2, "It is small."));
    let idea = log.state.task(IDEA).unwrap().outcome();
    assert_eq!((idea.size, idea.first_size), (Some(size(2)), Some(size(5))));
}

#[test]
fn a_list_marks_urgent_and_later_tasks_and_the_size_badge() {
    use x100_core::capacity::Priority;
    let mut log = project();
    assert_eq!(log.state.task(STEP).unwrap().marks(), "");
    log.task_by(Actor::Agent(TECH), STEP, size_set(3, "set when delegated"));
    assert_eq!(log.state.task(STEP).unwrap().marks(), "S3");
    log.task_by(
        Actor::Agent(TECH),
        STEP,
        TaskEvent::PrioritySet(Priority::Urgent),
    );
    assert_eq!(log.state.task(STEP).unwrap().marks(), "urgent, S3");
    log.task_by(
        Actor::Agent(TECH),
        STEP,
        TaskEvent::PrioritySet(Priority::Later),
    );
    assert_eq!(log.state.task(STEP).unwrap().marks(), "later, S3");
}
