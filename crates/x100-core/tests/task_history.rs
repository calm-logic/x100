use std::collections::BTreeSet;
use std::time::Duration;

use x100_core::action::AskMeAbout;
use x100_core::agent::{Agent, AgentEvent};
use x100_core::effort::Effort;
use x100_core::event::{Envelope, ProjectEvent, Seq};
use x100_core::evidence::Shown;
use x100_core::git::CommitId;
use x100_core::id::{AgentId, InboxItemId, RunId, TaskId};
use x100_core::inbox::InboxItem;
use x100_core::money::Money;
use x100_core::party::{Actor, Party};
use x100_core::project::Settings;
use x100_core::run::{Lease, LeaseEvent, LeaseStart, Run, RunEvent, RunPurpose};
use x100_core::task::{Assignment, Opening, Outcome, Report, Task, TaskEvent, Verdict};
use x100_core::task_history::{self, Ask, Range, Series, TaskTimes};
use x100_core::task_search::{TaskFilter, TaskStatus};
use x100_core::testing::opus;
use x100_core::time::Timestamp;

const HOUR: u64 = 3_600_000;
const T0: u64 = 100 * HOUR;

const LEAD: AgentId = AgentId::from_u128(1);
const WORKER: AgentId = AgentId::from_u128(2);

const IDEA: TaskId = TaskId::from_u128(10);
const DROPPED: TaskId = TaskId::from_u128(11);
const BUILT: TaskId = TaskId::from_u128(12);

#[derive(Default)]
struct Log {
    events: Vec<Envelope<ProjectEvent>>,
    now: u64,
}

impl Log {
    fn at(&mut self, hours: f64) -> &mut Self {
        self.now = T0 + (hours * HOUR as f64) as u64;
        self
    }

    fn push(&mut self, event: ProjectEvent) -> &mut Self {
        self.events.push(Envelope {
            seq: Seq(self.events.len() as u64 + 1),
            at: Timestamp::from_millis(self.now),
            by: Actor::Daemon,
            event,
        });
        self
    }

    fn open(&mut self, id: TaskId, title: &str, to: Option<AgentId>) -> &mut Self {
        self.opened(id, title, to);
        if to.is_some() {
            self.task(id, TaskEvent::Started);
        }
        self
    }

    fn opened(&mut self, id: TaskId, title: &str, to: Option<AgentId>) -> &mut Self {
        self.push(ProjectEvent::TaskOpened {
            task: Task {
                id,
                title: title.into(),
                ask: format!("{title}, please."),
                part: None,
                conversation: None,
                raised_by: Party::Agent(LEAD),
                attachments: vec![],
                parent: None,
                specs: vec![],
                codebases: vec![],
            },
            opening: match to {
                Some(assignee) => Opening::Delegated(Assignment {
                    reuse: None,
                    delegator: Party::Builder,
                    parent_run: None,
                    assignee,
                    effort: Effort::Medium,
                    image_generation: false,
                    models: vec![],
                    parent_tier: None,
                    handed_from: None,
                }),
                None => Opening::Raised,
            },
        })
    }

    fn task(&mut self, task: TaskId, event: TaskEvent) -> &mut Self {
        self.push(ProjectEvent::Task { task, event })
    }

    fn report(&mut self, task: TaskId) -> &mut Self {
        self.task(
            task,
            TaskEvent::Reported(Report {
                outcome: Outcome::Completed,
                summary: "Done.".into(),
                shown: Shown::Nothing,
                change: None,
                coverage: Vec::new(),
            }),
        )
    }

    fn turn_on(&mut self, task: TaskId) -> &mut Self {
        let item = InboxItemId::from_u128(1_000 + self.events.len() as u128);
        let lease = Lease::first(RunId::from_u128(2_000 + self.events.len() as u128));
        let on = opus();
        self.push(ProjectEvent::Agent {
            agent: WORKER,
            event: AgentEvent::Delivered {
                item,
                what: InboxItem::Task { task },
            },
        });
        self.push(ProjectEvent::RunOpened(Run {
            continues: None,
            id: lease.run,
            agent: WORKER,
            purpose: RunPurpose::Work,
            task: Some(task),
            parent: None,
        }));
        self.push(ProjectEvent::Run {
            run: lease.run,
            event: RunEvent::LeaseGranted {
                generation: lease.generation,
                grant: x100_core::testing::grant(on, Effort::Medium, LeaseStart::Wake),
            },
        });
        self.push(ProjectEvent::Lease {
            lease,
            event: LeaseEvent::TurnStarted { given: vec![item] },
        })
    }
}

fn project() -> Log {
    let mut log = Log::default();
    log.at(0.0).push(ProjectEvent::Created {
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
            code_mode: false,
            after_merge: None,
            pipeline: Vec::new(),
            allowed: BTreeSet::new(),
            reflection: Default::default(),
            effort: x100_core::effort::EffortRange::FULL,
        },
    });
    log.push(ProjectEvent::AgentAdded(Agent {
        id: WORKER,
        name: "UI".into(),
    }));
    log.at(1.0).open(IDEA, "Dark mode", None);
    log.open(DROPPED, "Pop-up banner", None);
    log.at(3.0).open(BUILT, "Email form", Some(WORKER));
    log.at(4.5).turn_on(BUILT);
    log.at(5.0).report(BUILT);
    log.at(5.5).task(
        BUILT,
        TaskEvent::Reviewed(Verdict::SendBack {
            note: "Label the field.".into(),
            effort: None,
        }),
    );
    log.at(6.0).report(BUILT);
    log.at(7.0)
        .task(BUILT, TaskEvent::Reviewed(Verdict::Accept))
        .task(
            BUILT,
            TaskEvent::Merged {
                commit: CommitId("c".into()),
            },
        );
    log.at(8.0).task(
        DROPPED,
        TaskEvent::Cancelled {
            reason: "Not wanted.".into(),
        },
    );
    log
}

fn series(range: Range, bucket_hours: Option<u64>, until_hours: f64) -> Series {
    task_history::series(
        project().events,
        Ask {
            range,
            bucket: bucket_hours.map(|h| Duration::from_millis(h * HOUR)),
            until: Timestamp::from_millis(T0 + (until_hours * HOUR as f64) as u64),
            filter: TaskFilter::default(),
        },
    )
    .expect("the series is worked out")
}

fn bars(series: &Series) -> Vec<(i64, Vec<(TaskStatus, u32)>)> {
    series
        .buckets
        .iter()
        .map(|b| {
            (
                (b.end.as_millis() as i64 - T0 as i64) / HOUR as i64,
                b.counts.iter().map(|c| (c.status, c.tasks)).collect(),
            )
        })
        .collect()
}

#[test]
fn each_bucket_stacks_the_tasks_by_the_status_each_had_at_its_end() {
    use TaskStatus::*;
    let s = series(Range::Day, Some(2), 10.0);
    assert_eq!(s.bucket_ms, 2 * HOUR);
    assert_eq!(s.buckets.len(), 12, "a day in buckets of two hours");
    assert_eq!(
        bars(&s),
        vec![
            (-12, vec![]),
            (-10, vec![]),
            (-8, vec![]),
            (-6, vec![]),
            (-4, vec![]),
            (-2, vec![]),
            (0, vec![]),
            (2, vec![(Open, 2)]),
            (4, vec![(Open, 2), (InProgress, 1)]),
            (6, vec![(Open, 2), (InReview, 1)]),
            (8, vec![(Open, 1), (Done, 1), (Cancelled, 1)]),
            (10, vec![(Open, 1), (Done, 1), (Cancelled, 1)]),
        ]
    );
    for pair in s.buckets.windows(2) {
        assert_eq!(pair[0].end, pair[1].start, "the buckets meet");
    }
    assert_eq!(s.buckets[11].total(), 3);
    assert_eq!(s.buckets[11].of(Done), 1);
}

#[test]
fn a_task_in_progress_counts_in_progress_whether_or_not_anyone_is_on_it() {
    use TaskStatus::*;
    let s = series(Range::Day, Some(1), 5.0);
    let last = bars(&s).into_iter().rev().take(2).collect::<Vec<_>>();
    assert_eq!(
        last,
        vec![
            (5, vec![(Open, 2), (InReview, 1)]),
            (4, vec![(Open, 2), (InProgress, 1)]),
        ]
    );
    let at = series(Range::Day, Some(1), 4.75);
    assert_eq!(
        at.buckets.last().unwrap().counts,
        vec![
            task_history::Count {
                status: Open,
                tasks: 2
            },
            task_history::Count {
                status: InProgress,
                tasks: 1
            },
        ],
        "In progress before and after the worker's turn started at 4.5 h: liveness is apart"
    );
}

#[test]
fn the_bucket_follows_the_range_when_none_is_chosen() {
    let week = series(Range::Week, None, 10.0);
    assert_eq!((week.bucket_ms, week.buckets.len()), (6 * HOUR, 28));
    let day = series(Range::Day, None, 10.0);
    assert_eq!((day.bucket_ms, day.buckets.len()), (HOUR, 24));
    let month = series(Range::Month, None, 10.0);
    assert_eq!((month.bucket_ms, month.buckets.len()), (24 * HOUR, 30));
    let all = series(Range::All, None, 10.0);
    assert_eq!(
        (all.bucket_ms, all.buckets.len()),
        (HOUR / 4, 40),
        "all of it is the ten hours since the log began, in quarter hours"
    );
    assert_eq!(all.buckets[0].start.as_millis(), T0);
    assert_eq!(all.buckets.last().unwrap().end.as_millis(), T0 + 10 * HOUR);
}

#[test]
fn too_many_buckets_are_refused() {
    let err = task_history::series(
        project().events,
        Ask {
            range: Range::Month,
            bucket: Some(Duration::from_secs(60)),
            until: Timestamp::from_millis(T0),
            filter: TaskFilter::default(),
        },
    )
    .unwrap_err();
    assert!(err.contains("too many"), "{err}");
}

#[test]
fn each_task_s_times_are_when_its_state_changed() {
    let h = |hours: f64| Timestamp::from_millis(T0 + (hours * HOUR as f64) as u64);
    let times = task_history::times(project().events).unwrap();
    assert_eq!(
        times,
        vec![
            TaskTimes {
                task: IDEA,
                opened: h(1.0),
                started: None,
                reported: None,
                finished: None,
            },
            TaskTimes {
                task: DROPPED,
                opened: h(1.0),
                started: None,
                reported: None,
                finished: Some(h(8.0)),
            },
            TaskTimes {
                task: BUILT,
                opened: h(3.0),
                started: Some(h(3.0)),
                reported: Some(h(6.0)),
                finished: Some(h(7.0)),
            },
        ]
    );
}

#[test]
fn a_series_counts_only_the_tasks_the_filter_passes_at_each_end() {
    use TaskStatus::*;
    let ask = |filter: TaskFilter| {
        task_history::series(
            project().events,
            Ask {
                range: Range::Day,
                bucket: Some(Duration::from_millis(2 * HOUR)),
                until: Timestamp::from_millis(T0 + 10 * HOUR),
                filter,
            },
        )
        .unwrap()
    };
    let in_review = ask(TaskFilter {
        status: vec![InReview],
        ..TaskFilter::default()
    });
    let totals: Vec<u32> = in_review.buckets.iter().map(|b| b.total()).collect();
    assert_eq!(totals, vec![0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0]);
    let form = ask(TaskFilter {
        query: Some("email".into()),
        ..TaskFilter::default()
    });
    assert_eq!(
        bars(&form)[7..],
        [
            (2, vec![]),
            (4, vec![(InProgress, 1)]),
            (6, vec![(InReview, 1)]),
            (8, vec![(Done, 1)]),
            (10, vec![(Done, 1)]),
        ]
    );
}
