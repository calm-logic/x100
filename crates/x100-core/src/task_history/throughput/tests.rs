use std::collections::BTreeSet;

use super::*;
use crate::action::AskMeAbout;
use crate::agent::{Agent, Position};
use crate::appearance::Appearance;
use crate::effort::{Effort, EffortRange};
use crate::event::Seq;
use crate::git::CommitId;
use crate::id::AgentId;
use crate::money::{Money, Percent};
use crate::party::{Actor, Party};
use crate::project::Settings;
use crate::task::{Assignment, Opening, Outcome, Report, Task, Verdict};
use crate::task_search::TaskStatus;

fn at(text: &str) -> Timestamp {
    parse_time(text, Edge::From).unwrap()
}

fn minutes(text: &str, m: u64) -> Timestamp {
    at(text) + std::time::Duration::from_secs(m * 60)
}

const LEAD: AgentId = AgentId::from_u128(1);
const WORKER: AgentId = AgentId::from_u128(2);

fn assignment(delegator: Party, assignee: AgentId) -> Assignment {
    Assignment::new(delegator, assignee, Effort::Low)
}

fn report() -> Report {
    Report {
        outcome: Outcome::Completed,
        summary: "done".into(),
        shown: Default::default(),
        change: None,
        coverage: Vec::new(),
    }
}

fn opened(id: TaskId, opening: Opening) -> ProjectEvent {
    ProjectEvent::TaskOpened {
        task: Task {
            id,
            title: format!("task {id}"),
            ask: "work".into(),
            part: None,
            raised_by: Party::Builder,
            attachments: vec![],
            parent: None,
            serves: None,
            also_serves: vec![],
            spec_ids: vec![],
            codebases: vec![],
        },
        opening,
    }
}

fn delegated(id: TaskId) -> ProjectEvent {
    opened(id, Opening::Delegated(assignment(Party::Builder, LEAD)))
}

fn ev(task: TaskId, event: TaskEvent) -> ProjectEvent {
    ProjectEvent::Task { task, event }
}

fn merged(task: TaskId) -> ProjectEvent {
    ev(
        task,
        TaskEvent::Merged {
            commit: CommitId("c0ffee".into()),
        },
    )
}

type Log = Vec<(Timestamp, ProjectEvent)>;

/// Reported, accepted and merged, a minute apart from `t`.
fn landed(log: &mut Log, task: TaskId, t: Timestamp) {
    let m = std::time::Duration::from_secs(60);
    log.push((t, ev(task, TaskEvent::Reported(report()))));
    log.push((t + m, ev(task, TaskEvent::Reviewed(Verdict::Accept))));
    log.push((t + m + m, merged(task)));
}

const A: TaskId = TaskId::from_u128(10);
const B: TaskId = TaskId::from_u128(11);
const C: TaskId = TaskId::from_u128(12);
const R: TaskId = TaskId::from_u128(13);
const H: TaskId = TaskId::from_u128(14);
const Q: TaskId = TaskId::from_u128(15);

/// Two days of work, on the fake clock's kind of exact times:
///
/// 1 Dec: A, B, C and the reflection R open. A is merged, B cancelled while planned, R closed.
/// C is reported in the last millisecond of the day.
///
/// 2 Dec: C's report is cancelled at review at midnight exactly. A is reopened and merged again. H
/// is handed on by its lead, and the worker's merge, which the lead reviewed, is H done. Q is
/// assigned and cancelled.
fn script() -> Log {
    let mut log = vec![
        (
            at("2026-12-01T08"),
            ProjectEvent::Created {
                name: "Fernleaf".into(),
                ceo: LEAD,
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
            },
        ),
        (
            at("2026-12-01T08"),
            ProjectEvent::AgentAdded(Agent {
                id: WORKER,
                role: "Worker".into(),
                charter: "Work.".into(),
                position: Position::Worker {
                    parent: LEAD,
                    effort: None,
                    manager: false,
                    budget: None,
                },
                appearance: Appearance::default(),
                max_concurrency: 1,
            }),
        ),
    ];
    log.push((minutes("2026-12-01T09", 10), delegated(A)));
    log.push((minutes("2026-12-01T09", 20), opened(B, Opening::Raised)));
    log.push((minutes("2026-12-01T09", 30), delegated(C)));
    landed(&mut log, A, minutes("2026-12-01T10", 5));
    log.push((
        minutes("2026-12-01T10", 30),
        ev(
            B,
            TaskEvent::Cancelled {
                reason: "not needed".into(),
            },
        ),
    ));
    log.push((at("2026-12-01T11"), delegated(R)));
    log.push((
        minutes("2026-12-01T11", 10),
        ev(R, TaskEvent::Reported(report())),
    ));
    log.push((minutes("2026-12-01T11", 10), ev(R, TaskEvent::Closed)));
    log.push((
        at("2026-12-02") - std::time::Duration::from_millis(1),
        ev(C, TaskEvent::Reported(report())),
    ));

    log.push((
        at("2026-12-02"),
        ev(
            C,
            TaskEvent::Reviewed(Verdict::Discard {
                reason: "a better one won".into(),
            }),
        ),
    ));
    log.push((
        at("2026-12-02T01"),
        ev(
            A,
            TaskEvent::Reopened {
                note: "one more change".into(),
            },
        ),
    ));
    landed(&mut log, A, at("2026-12-02T02"));
    log.push((at("2026-12-02T05"), delegated(H)));
    log.push((
        minutes("2026-12-02T05", 10),
        ev(
            H,
            TaskEvent::Delegated(assignment(Party::Agent(LEAD), WORKER)),
        ),
    ));
    landed(&mut log, H, minutes("2026-12-02T05", 20));
    log.push((
        at("2026-12-02T07"),
        opened(Q, Opening::Delegated(assignment(Party::Builder, LEAD))),
    ));
    log.push((
        minutes("2026-12-02T07", 30),
        ev(
            Q,
            TaskEvent::Cancelled {
                reason: "dropped".into(),
            },
        ),
    ));
    log
}

fn envelopes(log: Log) -> Vec<Envelope<ProjectEvent>> {
    log.into_iter()
        .enumerate()
        .map(|(i, (at, event))| Envelope {
            seq: Seq(i as u64 + 1),
            at,
            by: Actor::Daemon,
            event,
        })
        .collect()
}

/// The throughput of `log` over `range`, every task counted.
fn over(log: Log, range: Range) -> Result<Throughput, Error> {
    filtered(log, range, TaskFilter::default())
}

fn filtered(log: Log, range: Range, filter: TaskFilter) -> Result<Throughput, Error> {
    throughput(
        envelopes(log),
        Ask {
            range,
            now: at(NOW),
            filter,
        },
    )
}

fn row(start: &str, counts: [u32; 5]) -> Row {
    let [opened, done, cancelled, reflections_closed, open_at_end] = counts;
    Row {
        start: at(start),
        opened,
        done,
        cancelled,
        reflections_closed,
        open_at_end,
    }
}

fn range(bucket: Bucket, from: &str, to: &str) -> Range {
    Range {
        bucket,
        from: Some(parse_time(from, Edge::From).unwrap()),
        to: Some(parse_time(to, Edge::To).unwrap()),
    }
}

const NOW: &str = "2026-12-02T12";

#[test]
fn days_count_opens_first_merges_cancels_and_reflections_apart() {
    let t = over(script(), range(Bucket::Day, "2026-12-01", "2026-12-02"));
    let t = t.unwrap();
    assert_eq!(t.bucket, Bucket::Day);
    assert_eq!((t.from, t.to), (at("2026-12-01"), at("2026-12-03")));
    // Day 1: A, B, C, R opened; A done; B cancelled; R closed apart; C open.
    // Day 2: H and Q opened; H done, A not again, C never; C and Q cancelled; none open.
    assert_eq!(
        t.rows,
        [
            row("2026-12-01", [4, 1, 1, 1, 1]),
            row("2026-12-02", [2, 1, 2, 0, 0]),
        ]
    );
    assert_eq!(
        t.totals,
        Totals {
            opened: 6,
            done: 2,
            cancelled: 3,
            reflections_closed: 1,
            open_at_start: 0,
            open_at_end: 0,
        }
    );
}

#[test]
fn hours_split_at_their_edges_and_a_reopen_is_open_again() {
    let t = over(
        script(),
        range(Bucket::Hour, "2026-12-01T23", "2026-12-02T03"),
    )
    .unwrap();
    assert_eq!((t.from, t.to), (at("2026-12-01T23"), at("2026-12-02T04")));
    assert_eq!(
        t.rows,
        [
            // C's report in the hour's last millisecond changes nothing; C is still open.
            row("2026-12-01T23", [0, 0, 0, 0, 1]),
            // The cancel at midnight exactly falls in the new day's first hour.
            row("2026-12-02T00", [0, 0, 1, 0, 0]),
            // A reopened.
            row("2026-12-02T01", [0, 0, 0, 0, 1]),
            // A merged again: not done a second time, but no longer open.
            row("2026-12-02T02", [0, 0, 0, 0, 0]),
            row("2026-12-02T03", [0, 0, 0, 0, 0]),
        ]
    );
    assert_eq!(t.totals.open_at_start, 1);
    assert_eq!(t.totals.open_at_end, 0);
    assert_eq!(t.totals.cancelled, 1);
    assert_eq!(t.totals.done, 0);

    // The handed-on merge at 05:22 is H done: the lead that handed it on reviewed it.
    let t = over(
        script(),
        range(Bucket::Hour, "2026-12-02T04", "2026-12-02T06"),
    )
    .unwrap();
    assert_eq!(
        t.rows,
        [
            row("2026-12-02T04", [0, 0, 0, 0, 0]),
            row("2026-12-02T05", [1, 1, 0, 0, 0]),
            row("2026-12-02T06", [0, 0, 0, 0, 0]),
        ]
    );
}

#[test]
fn a_range_widens_to_whole_buckets_and_ends_where_it_says() {
    // From 10:30 to 11:10 (exclusive) is the hours of 10:00 and 11:00. A merged at 10:07 counts,
    // and the reflection closed at 11:10 does too, as its hour is in the range.
    let t = over(
        script(),
        Range {
            bucket: Bucket::Hour,
            from: Some(minutes("2026-12-01T10", 30)),
            to: Some(minutes("2026-12-01T11", 10)),
        },
    )
    .unwrap();
    assert_eq!(
        t.rows,
        [
            row("2026-12-01T10", [0, 1, 1, 0, 1]),
            row("2026-12-01T11", [1, 0, 0, 1, 1]),
        ]
    );
    // A, B and C were open at 10:00.
    assert_eq!(t.totals.open_at_start, 3);
}

#[test]
fn an_empty_range_has_no_rows_and_a_quiet_one_has_rows_of_nothing() {
    let edge = Range {
        bucket: Bucket::Day,
        from: Some(at("2026-12-02")),
        to: Some(at("2026-12-02")),
    };
    let t = over(script(), edge).unwrap();
    assert!(t.rows.is_empty());
    assert_eq!(
        t.totals,
        Totals {
            open_at_start: 1,
            open_at_end: 1,
            ..Totals::default()
        }
    );

    let t = over(script(), range(Bucket::Day, "2026-12-05", "2026-12-06")).unwrap();
    assert_eq!(
        t.rows,
        [
            row("2026-12-05", [0, 0, 0, 0, 0]),
            row("2026-12-06", [0, 0, 0, 0, 0]),
        ]
    );

    // A log with no tasks, before and after anything happened.
    let t = over(
        vec![],
        range(Bucket::Hour, "2026-12-01T09", "2026-12-01T09"),
    )
    .unwrap();
    assert_eq!(t.rows, [row("2026-12-01T09", [0, 0, 0, 0, 0])]);
    assert_eq!(t.totals, Totals::default());
}

#[test]
fn the_default_range_is_the_projects_whole_life_in_days() {
    let t = over(script(), Range::default()).unwrap();
    assert_eq!(t.bucket, Bucket::Day);
    assert_eq!((t.from, t.to), (at("2026-12-01"), at("2026-12-03")));
    assert_eq!(t.rows.len(), 2);
    assert_eq!(t.totals.opened, 6);

    // An empty project's life is now's bucket.
    let t = over(vec![], Range::default()).unwrap();
    assert_eq!(t.rows, [row("2026-12-02", [0, 0, 0, 0, 0])]);
}

#[test]
fn a_range_backwards_or_too_long_is_refused() {
    let backwards = Range {
        bucket: Bucket::Day,
        from: Some(at("2026-12-02")),
        to: Some(at("2026-12-01")),
    };
    assert_eq!(
        over(script(), backwards),
        Err(Error::Range(RangeError::Backwards {
            from: "2026-12-02".into(),
            to: "2026-12-01".into()
        }))
    );
    let long = range(Bucket::Hour, "2026-01-01", "2027-12-31");
    assert_eq!(
        over(script(), long),
        Err(Error::Range(RangeError::TooLong { rows: 730 * 24 }))
    );
    assert!(over(script(), range(Bucket::Day, "2026-01-01", "2027-12-31")).is_ok());
}

#[test]
fn times_read_and_print_as_utc_days_and_hours() {
    assert_eq!(at("2026-12-01").as_millis(), 1_796_083_200_000);
    assert_eq!(at("1970-01-01").as_millis(), 0);
    assert_eq!(
        parse_time("2026-12-01T13", Edge::From),
        parse_time("2026-12-01T13:00Z", Edge::From)
    );
    assert_eq!(
        parse_time("2026-12-01T13:00", Edge::To).unwrap(),
        at("2026-12-01T14")
    );
    assert_eq!(
        parse_time("2026-12-31", Edge::To).unwrap(),
        at("2027-01-01")
    );
    assert_eq!(
        parse_time("2028-02-29", Edge::From).unwrap(),
        at("2028-03-01") - std::time::Duration::from_secs(24 * 3600)
    );
    for bad in [
        "2026-02-30",
        "2027-02-29",
        "2026-13-01",
        "2026-12-1",
        "2026-12-01T24",
        "2026-12-01T13:30",
        "1969-12-31",
        "yesterday",
        "",
    ] {
        assert!(parse_time(bad, Edge::From).is_err(), "{bad} was read");
    }
    for t in [
        at("2026-12-01T13"),
        at("2024-02-29T00"),
        at("1999-12-31T23"),
    ] {
        let day = label(Bucket::Day, t);
        let hour = label(Bucket::Hour, t);
        assert_eq!(parse_time(&hour, Edge::From), Ok(t), "{hour}");
        assert_eq!(parse_time(&day, Edge::From), Ok(Bucket::Day.start_of(t)));
    }
    assert_eq!(
        label(Bucket::Hour, at("2026-12-01T13")),
        "2026-12-01T13:00Z"
    );
    assert_eq!(label(Bucket::Day, at("2026-12-01T13")), "2026-12-01");
    assert_eq!("hour".parse(), Ok(Bucket::Hour));
    assert!("week".parse::<Bucket>().is_err());
}

/// The filter is the Tasks view's, read at each bucket's end as the chart reads it: a bucket
/// counts what happened in it to the tasks the filter passes at its end.
#[test]
fn a_filter_counts_only_the_tasks_it_passes_at_each_bucket_s_end() {
    let days = range(Bucket::Day, "2026-12-01", "2026-12-02");
    // Only A, by its id. Its second merge on day 2 is not done again.
    let a = filtered(
        script(),
        days,
        TaskFilter {
            query: Some(A.to_string()),
            ..TaskFilter::default()
        },
    )
    .unwrap();
    assert_eq!(
        a.rows,
        [
            row("2026-12-01", [1, 1, 0, 0, 0]),
            row("2026-12-02", [0, 0, 0, 0, 0]),
        ]
    );
    // Cancelled tasks only: on day 1 B is, and C, still open, is not counted anywhere; on day 2
    // C and Q are.
    let gone = filtered(
        script(),
        days,
        TaskFilter {
            status: vec![TaskStatus::Cancelled],
            ..TaskFilter::default()
        },
    )
    .unwrap();
    assert_eq!(
        gone.rows,
        [
            row("2026-12-01", [1, 0, 1, 0, 0]),
            row("2026-12-02", [1, 0, 2, 0, 0]),
        ]
    );
    // Open tasks: what is open at the start passes, and what ends in a bucket does not.
    let open = filtered(
        script(),
        range(Bucket::Hour, "2026-12-01T10", "2026-12-01T11"),
        TaskFilter::open(),
    )
    .unwrap();
    assert_eq!(
        open.rows,
        [
            row("2026-12-01T10", [0, 0, 0, 0, 1]),
            row("2026-12-01T11", [0, 0, 0, 0, 1]),
        ]
    );
    assert_eq!(open.totals.open_at_start, 3);
    // A filter naming a task the log never opens passes nothing.
    let none = filtered(
        script(),
        days,
        TaskFilter {
            under: Some("T-999".into()),
            ..TaskFilter::default()
        },
    )
    .unwrap();
    assert_eq!(none.totals, Totals::default());
}

/// On a whole project's log as the daemon writes it, what is open at the end is what the
/// project's own fold holds open, and each task opening counts once.
#[test]
fn a_real_log_agrees_with_the_projects_fold() {
    let f = crate::testing::fernleaf();
    let state = ProjectState::fold(&f.log).unwrap();
    let last = f.log.last().unwrap().at;
    let t = throughput(
        f.log.clone(),
        Ask {
            range: Range::default(),
            now: last,
            filter: TaskFilter::default(),
        },
    )
    .unwrap();
    let open = state.tasks().filter(|t| !t.state.is_finished()).count() as u32;
    let done = state
        .tasks()
        .filter(|t| matches!(t.state, TaskState::Done(..)))
        .count() as u32;
    let cancelled = state
        .tasks()
        .filter(|t| matches!(t.state, TaskState::Cancelled(..)))
        .count() as u32;
    assert_eq!(t.totals.opened as usize, state.tasks().count());
    assert_eq!(t.totals.open_at_end, open);
    // Every task that ended is counted once in done, cancelled or closed, as long as none was
    // reopened, which Fernleaf never does.
    assert_eq!(
        t.totals.done + t.totals.reflections_closed + t.totals.cancelled,
        done + cancelled
    );
    assert!(t.totals.done > 0, "{:?}", t.totals);
}
