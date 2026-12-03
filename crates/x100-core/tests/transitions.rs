//! Every transition of the six state machines, and the rejection of every event a state does not
//! accept.

mod common;

use std::time::Duration;

use common::check_table;
use x100_core::MachineKind;
use x100_core::action::{
    self, ActionEvent, ActionKind, ActionState, Classification, ClassifiedBy, Risk,
};
use x100_core::agent::{self, AgentEvent, AgentState, Waiting};
use x100_core::driver::{
    self, ContextFill, DriverEvent, DriverState, EndReason, Failure, Incompatible, PlannedReason,
    RetireReason, StopReason,
};
use x100_core::effort::{Effort, EffortRange};
use x100_core::git::CommitId;
use x100_core::id::{AgentId, InboxItemId, JobId, TaskId, WaitId};
use x100_core::inbox::InboxItem;
use x100_core::job::{self, Interval, JobEvent, JobState};
use x100_core::money::Money;
use x100_core::party::{Actor, Party};
use x100_core::task::{
    self, Assignment, ChangesBy, Outcome, Progress, Report, ReviewState, TaskEvent, TaskState,
    Verdict,
};
use x100_core::time::Timestamp;
use x100_core::trial::{self, Arm, RunScore, TrialEvent, TrialState, Verdict as TrialVerdict};
use x100_core::wait::{Wait, WaitEnd};

#[test]
fn driver_transitions() {
    use DriverEvent as E;
    use DriverState as S;
    let ended = S::Ended(EndReason::Retired(RetireReason::WarmTooLong));
    let failed = S::Failed(Failure::StreamBroke);
    let handing_off = S::HandingOff(PlannedReason::ContextFull);
    let states = [
        S::Starting,
        S::Running,
        S::Warm,
        S::Compacting,
        handing_off.clone(),
        ended.clone(),
        failed.clone(),
    ];

    let turn = E::TurnStarted {
        given: vec![InboxItemId::from_u128(1)],
    };
    let fill = E::ContextReported(ContextFill {
        used: 10,
        window: 100,
    });
    let stop = E::Stopped(StopReason::ReplacedByBuilder);
    let fail = E::Failed(Failure::StreamBroke);
    let given = E::ItemsGiven {
        given: vec![InboxItemId::from_u128(2)],
        via: x100_core::driver::Via::Wait,
    };
    let events = [
        turn.clone(),
        E::TurnEnded,
        given.clone(),
        E::TurnInterrupted,
        fill.clone(),
        E::CompactionStarted,
        E::Compacted,
        E::HandoffStarted(PlannedReason::ContextFull),
        E::Retired(RetireReason::WarmTooLong),
        stop.clone(),
        fail.clone(),
    ];

    let stopped = S::Ended(EndReason::Stopped(StopReason::ReplacedByBuilder));
    let mut accepted = vec![
        (S::Starting, turn.clone(), S::Running),
        (S::Warm, turn, S::Running),
        (S::Running, E::TurnEnded, S::Warm),
        // What arrives during a turn is given to it, and a turn stopped on request ends warm.
        (S::Running, given, S::Running),
        (S::Running, E::TurnInterrupted, S::Warm),
        (
            handing_off.clone(),
            E::TurnEnded,
            S::Ended(EndReason::HandedOff(PlannedReason::ContextFull)),
        ),
        (S::Warm, E::CompactionStarted, S::Compacting),
        (S::Compacting, E::Compacted, S::Warm),
        (
            S::Warm,
            E::HandoffStarted(PlannedReason::ContextFull),
            handing_off.clone(),
        ),
        (S::Warm, E::Retired(RetireReason::WarmTooLong), ended),
    ];
    // Every live state reports its context, can be stopped, and can fail.
    for live in [S::Starting, S::Running, S::Warm, S::Compacting, handing_off] {
        accepted.push((live.clone(), fill.clone(), live.clone()));
        accepted.push((live.clone(), stop.clone(), stopped.clone()));
        accepted.push((live, fail.clone(), failed.clone()));
    }
    check_table(
        MachineKind::Driver,
        driver::next,
        DriverState::name,
        &states,
        &events,
        &accepted,
    );
}

#[test]
fn only_final_driver_states_are_not_live() {
    assert!(DriverState::Warm.is_live());
    assert!(DriverState::HandingOff(PlannedReason::EffortChanged).is_live());
    assert!(!DriverState::Failed(Failure::LastTurnFailed).is_live());
    assert!(!DriverState::Ended(EndReason::Stopped(StopReason::DaemonRestarted)).is_live());
    assert!(!Failure::DaemonRestarted.counts_against_harness());
    assert!(
        Failure::Stalled {
            silent_for: Duration::from_secs(60)
        }
        .counts_against_harness()
    );
}

#[test]
fn agent_transitions() {
    use AgentEvent as E;
    use AgentState as S;
    let for_driver = S::Waiting(Waiting::ForDriver(vec![Incompatible::NoEffortInRange]));
    let on_waits = S::Waiting(Waiting::OnWaits);
    let states = [
        S::Planned,
        S::Working,
        on_waits.clone(),
        for_driver.clone(),
        S::Idle,
        S::Retired,
    ];

    let delivered = E::Delivered {
        item: InboxItemId::from_u128(1),
        what: InboxItem::Task {
            task: TaskId::from_u128(1),
        },
    };
    let wait = Wait {
        id: WaitId::from_u128(1),
        deadline: Timestamp::from_millis(100),
        deadline_job: JobId::from_u128(3),
    };
    let wait_ended = E::WaitEnded {
        wait: wait.id,
        end: WaitEnd::Expired,
    };
    let no_driver = E::NoDriver(vec![Incompatible::NothingAllowed]);
    let range = EffortRange::new(Effort::Low, Effort::High).unwrap();
    let team_changes = [
        E::EffortSet(range),
        E::BudgetSet(Money::from_dollars(5)),
        E::Moved {
            under: AgentId::from_u128(9),
        },
        E::Promoted {
            effort: range,
            budget: Money::from_dollars(5),
        },
        E::AppearanceSet(x100_core::appearance::Appearance::default()),
        E::Demoted {
            parent: AgentId::from_u128(9),
            effort: None,
        },
        E::CharterSet {
            charter: "Measures the site.".into(),
        },
    ];
    let mut events = vec![
        delivered.clone(),
        E::WaitOpened(wait),
        wait_ended.clone(),
        no_driver.clone(),
        E::DriverFound,
        E::StillWaiting,
        E::WentIdle,
        E::Retired,
        E::Reinstated,
    ];
    events.extend(team_changes.iter().cloned());

    let mut accepted = vec![
        (S::Working, events[1].clone(), on_waits.clone()),
        // Another wait, in the turn that waited already.
        (on_waits.clone(), events[1].clone(), on_waits.clone()),
        // Woken from a wait, it ended a turn with its waits open and nothing else to do.
        (S::Working, E::StillWaiting, on_waits.clone()),
        (
            S::Working,
            no_driver.clone(),
            S::Waiting(Waiting::ForDriver(vec![Incompatible::NothingAllowed])),
        ),
        // Tried again while it waits, it takes the latest reasons.
        (
            for_driver.clone(),
            no_driver,
            S::Waiting(Waiting::ForDriver(vec![Incompatible::NothingAllowed])),
        ),
        (for_driver.clone(), E::DriverFound, S::Working),
        (S::Working, E::WentIdle, S::Idle),
        // The wait for a driver reached its deadline and the task was reported failed.
        (for_driver.clone(), E::WentIdle, S::Idle),
        (S::Idle, E::Retired, S::Retired),
        // A planned lead a team change removes before any work reached it.
        (S::Planned, E::Retired, S::Retired),
        // The builder reverted the change that retired it: back, with nothing to do yet.
        (S::Retired, E::Reinstated, S::Idle),
    ];
    for s in [S::Working, on_waits.clone(), for_driver.clone()] {
        accepted.push((s.clone(), wait_ended.clone(), s));
    }
    // Anything reaching the inbox makes a planned, waiting or idle agent work. Team changes leave
    // the state as it is. A retired agent accepts neither.
    for s in [S::Planned, S::Working, on_waits, for_driver, S::Idle] {
        accepted.push((s.clone(), delivered.clone(), S::Working));
        for change in &team_changes {
            accepted.push((s.clone(), change.clone(), s.clone()));
        }
    }
    check_table(
        MachineKind::Agent,
        agent::next,
        AgentState::name,
        &states,
        &events,
        &accepted,
    );
}

#[test]
fn job_transitions() {
    let every = Interval::new(Duration::from_millis(5)).unwrap();
    let once = JobState::Scheduled {
        due: Timestamp::from_millis(10),
        every: None,
    };
    let repeating = JobState::Scheduled {
        due: Timestamp::from_millis(10),
        every: Some(every),
    };
    let states = [once, repeating, JobState::Done, JobState::Cancelled];

    let fired = |ms| JobEvent::Fired {
        at: Timestamp::from_millis(ms),
    };
    let cancel = JobEvent::Cancelled { by: Actor::Builder };
    let events = [fired(9), fired(10), fired(23), cancel];

    let accepted = [
        (once, fired(10), JobState::Done),
        (once, fired(23), JobState::Done),
        (
            repeating,
            fired(10),
            JobState::Scheduled {
                due: Timestamp::from_millis(15),
                every: Some(every),
            },
        ),
        // Due at 10, 15 and 20 while it was not fired: it fires once, and is next due at 25.
        (
            repeating,
            fired(23),
            JobState::Scheduled {
                due: Timestamp::from_millis(25),
                every: Some(every),
            },
        ),
        (once, cancel, JobState::Cancelled),
        (repeating, cancel, JobState::Cancelled),
    ];
    check_table(
        MachineKind::Job,
        job::next,
        JobState::name,
        &states,
        &events,
        &accepted,
    );
}

#[test]
fn a_job_never_fires_early() {
    let once = JobState::Scheduled {
        due: Timestamp::from_millis(10),
        every: None,
    };
    let err = job::next(
        &once,
        &JobEvent::Fired {
            at: Timestamp::from_millis(9),
        },
    )
    .unwrap_err();
    assert_eq!(err.event, "Fired before due");
}

#[test]
fn action_transitions() {
    use ActionEvent as E;
    use ActionState as S;
    let states = [
        S::Proposed,
        S::Classified,
        S::Allowed,
        S::Held,
        S::Approved,
        S::Denied,
        S::CarriedOut,
        S::Failed,
    ];
    let classified = E::Classified(Classification {
        kind: ActionKind::DeployToProduction,
        risk: Risk::High,
        by: ClassifiedBy::Rules,
        why: "deploys to production".into(),
    });
    let failed = E::Failed {
        error: "exit 1".into(),
    };
    let events = [
        classified.clone(),
        E::Allowed,
        E::Held,
        E::Approved,
        E::Denied,
        E::CarriedOut,
        failed.clone(),
    ];
    let accepted = [
        (S::Proposed, classified, S::Classified),
        (S::Classified, E::Allowed, S::Allowed),
        (S::Classified, E::Held, S::Held),
        (S::Held, E::Approved, S::Approved),
        (S::Held, E::Denied, S::Denied),
        (S::Allowed, E::CarriedOut, S::CarriedOut),
        (S::Approved, E::CarriedOut, S::CarriedOut),
        (S::Allowed, failed.clone(), S::Failed),
        (S::Approved, failed, S::Failed),
    ];
    check_table(
        MachineKind::Action,
        action::next,
        |s| s.name(),
        &states,
        &events,
        &accepted,
    );
}

#[test]
fn task_transitions() {
    use TaskEvent as E;
    use TaskState as S;
    let a = Assignment {
        delegator: Party::Agent(AgentId::from_u128(9)),
        assignee: AgentId::from_u128(1),
        effort: Effort::Medium,
        models: vec![],
        parent_tier: None,
        handed_from: None,
        fresh: false,
    };
    let higher = Assignment {
        effort: Effort::High,
        ..a.clone()
    };
    let other = Assignment {
        assignee: AgentId::from_u128(2),
        ..a.clone()
    };
    let done = Report {
        outcome: Outcome::Completed,
        summary: "done".into(),
        shown: x100_core::evidence::Shown::Nothing,
        change: None,
        coverage: Vec::new(),
    };
    let requested = ReviewState::Requested;
    let changes = ReviewState::ChangesRequested(ChangesBy::Reviewer);
    let approved = ReviewState::Approved;
    let review = |r: ReviewState| S::InReview(a.clone(), done.clone(), r);
    let states = [
        S::Open,
        S::Pending(a.clone()),
        S::InProgress(a.clone()),
        review(requested),
        review(changes),
        review(approved),
        S::Done(a.clone(), done.clone()),
        S::Cancelled(None, None),
        S::Cancelled(Some(a.clone()), Some(done.clone())),
    ];
    let progress = E::ProgressNoted(Progress {
        note: "half".into(),
        done: None,
    });
    let send_back = E::Reviewed(Verdict::SendBack {
        note: "tests fail".into(),
        effort: Some(Effort::High),
    });
    let merged = E::Merged {
        commit: CommitId("abc".into()),
    };
    let conflict = E::MergeFailed {
        conflict: "src/lib.rs".into(),
        by: ChangesBy::Conflict,
    };
    let links = E::SpecLinksSet(vec![]);
    let cancelled = E::Cancelled {
        reason: "not needed".into(),
    };
    let discard = E::Reviewed(Verdict::Discard {
        reason: "the other way was faster".into(),
    });
    let reassigned = E::Reassigned {
        assignee: AgentId::from_u128(2),
    };
    let reopened = E::Reopened {
        note: "the builder's comments".into(),
    };
    let events = [
        E::Delegated(a.clone()),
        E::Started,
        E::Scheduled,
        reassigned.clone(),
        cancelled.clone(),
        progress.clone(),
        E::EffortChanged(Effort::High),
        links.clone(),
        E::Reported(done.clone()),
        E::Reviewed(Verdict::Accept),
        send_back.clone(),
        discard.clone(),
        merged.clone(),
        conflict.clone(),
        E::Closed,
        reopened.clone(),
    ];
    let gone = S::Cancelled(Some(a.clone()), None);
    let gone_at_review = S::Cancelled(Some(a.clone()), Some(done.clone()));
    let accepted = [
        // Open: assigned, which makes it Pending, or cancelled.
        (S::Open, E::Delegated(a.clone()), S::Pending(a.clone())),
        (S::Open, links.clone(), S::Open),
        (S::Open, cancelled.clone(), S::Cancelled(None, None)),
        // Pending: its assignee starts it, by `start_task` or the first work it records.
        (S::Pending(a.clone()), E::Started, S::InProgress(a.clone())),
        (
            S::Pending(a.clone()),
            progress.clone(),
            S::InProgress(a.clone()),
        ),
        (
            S::Pending(a.clone()),
            E::Reported(done.clone()),
            review(requested),
        ),
        (S::Pending(a.clone()), E::Scheduled, S::Pending(a.clone())),
        (
            S::Pending(a.clone()),
            reassigned.clone(),
            S::Pending(other.clone()),
        ),
        (S::Pending(a.clone()), cancelled.clone(), gone.clone()),
        (S::Pending(a.clone()), links.clone(), S::Pending(a.clone())),
        (
            S::Pending(a.clone()),
            E::EffortChanged(Effort::High),
            S::Pending(higher.clone()),
        ),
        // In progress.
        (
            S::InProgress(a.clone()),
            progress.clone(),
            S::InProgress(a.clone()),
        ),
        (
            S::InProgress(a.clone()),
            E::Scheduled,
            S::InProgress(a.clone()),
        ),
        (
            S::InProgress(a.clone()),
            links.clone(),
            S::InProgress(a.clone()),
        ),
        (
            S::InProgress(a.clone()),
            E::EffortChanged(Effort::High),
            S::InProgress(higher.clone()),
        ),
        (
            S::InProgress(a.clone()),
            reassigned.clone(),
            S::InProgress(other.clone()),
        ),
        (
            S::InProgress(a.clone()),
            E::Reported(done.clone()),
            review(requested),
        ),
        (S::InProgress(a.clone()), cancelled.clone(), gone.clone()),
        // In review, review requested: the reviewer's turn.
        (review(requested), links.clone(), review(requested)),
        (review(requested), E::Scheduled, review(requested)),
        (
            review(requested),
            reassigned.clone(),
            S::InReview(other.clone(), done.clone(), requested),
        ),
        (review(requested), cancelled.clone(), gone_at_review.clone()),
        (review(requested), discard.clone(), gone_at_review.clone()),
        (
            review(requested),
            E::Reviewed(Verdict::Accept),
            review(approved),
        ),
        (review(requested), send_back, review(changes)),
        (
            review(requested),
            E::Closed,
            S::Done(a.clone(), done.clone()),
        ),
        // In review, changes requested: the worker's turn, and its report asks again.
        (review(changes), links.clone(), review(changes)),
        (review(changes), E::Scheduled, review(changes)),
        (
            review(changes),
            reassigned.clone(),
            S::InReview(other.clone(), done.clone(), changes),
        ),
        (review(changes), cancelled.clone(), gone_at_review.clone()),
        (review(changes), discard, gone_at_review),
        (review(changes), progress, review(changes)),
        (
            review(changes),
            E::EffortChanged(Effort::High),
            S::InReview(higher, done.clone(), changes),
        ),
        (
            review(changes),
            E::Reported(done.clone()),
            review(requested),
        ),
        // Approved: x100 merges it, or changes are requested again when the merge fails.
        (review(approved), links, review(approved)),
        (review(approved), E::Scheduled, review(approved)),
        (
            review(approved),
            reassigned,
            S::InReview(other, done.clone(), approved),
        ),
        (review(approved), merged, S::Done(a.clone(), done.clone())),
        (
            review(approved),
            conflict,
            review(ReviewState::ChangesRequested(ChangesBy::Conflict)),
        ),
        // The builder's one way back, for work done and for work cancelled at review, which an
        // earlier build ended Done.
        (
            S::Done(a.clone(), done.clone()),
            reopened.clone(),
            S::InProgress(a.clone()),
        ),
        (
            S::Cancelled(Some(a.clone()), Some(done.clone())),
            reopened,
            S::InProgress(a.clone()),
        ),
    ];
    check_table(
        MachineKind::Task,
        task::next,
        TaskState::name,
        &states,
        &events,
        &accepted,
    );
}

/// Work the builder gives the chief is In progress at once: there is no Pending for it.
#[test]
fn the_builders_work_starts_at_once_and_an_agents_is_pending() {
    use TaskEvent as E;
    use TaskState as S;
    let chief = AgentId::from_u128(1);
    let builders = Assignment::new(Party::Builder, chief, Effort::High);
    assert_eq!(
        TaskState::initial(&x100_core::task::Opening::Delegated(builders.clone())),
        S::InProgress(builders.clone())
    );
    assert_eq!(
        task::next(&S::Open, &E::Delegated(builders.clone())),
        Ok(S::InProgress(builders))
    );
    let leads = Assignment::new(Party::Agent(chief), AgentId::from_u128(2), Effort::Low);
    assert_eq!(
        TaskState::initial(&x100_core::task::Opening::Delegated(leads.clone())),
        S::Pending(leads)
    );
}

/// A task its assignee hands on goes to the new assignee Pending, with the old assignment kept.
/// Its merge makes it Done, reviewed once by the agent that handed it on; cancelled, it is back
/// with that agent to do itself.
#[test]
fn a_task_handed_on_comes_back_to_whoever_handed_it() {
    use TaskEvent as E;
    use TaskState as S;
    let (chief, lead, worker) = (
        AgentId::from_u128(1),
        AgentId::from_u128(2),
        AgentId::from_u128(3),
    );
    let held = Assignment::new(Party::Agent(chief), lead, Effort::Medium);
    let given = Assignment {
        models: vec![x100_core::harness::ModelChoice {
            harness: None,
            model: x100_core::harness::ModelName("test-model".into()),
            effort: Effort::Low,
        }],
        parent_tier: Some(x100_core::harness::Tier::Top),
        ..Assignment::new(Party::Agent(lead), worker, Effort::Low)
    };
    assert_eq!(
        task::next(&S::Open, &E::Delegated(given.clone())),
        Ok(S::Pending(given.clone()))
    );
    let handed = Assignment {
        handed_from: Some(Box::new(held.clone())),
        ..given.clone()
    };
    let done = Report {
        outcome: Outcome::Completed,
        summary: "done".into(),
        shown: x100_core::evidence::Shown::Nothing,
        change: None,
        coverage: Vec::new(),
    };
    let in_progress = S::InProgress(held.clone());
    assert_eq!(
        task::next(&in_progress, &E::Delegated(given.clone())),
        Ok(S::Pending(handed.clone()))
    );
    // Handing on a task still Pending is the lead's work on it too.
    assert_eq!(
        task::next(&S::Pending(held.clone()), &E::Delegated(given.clone())),
        Ok(S::Pending(handed.clone()))
    );
    // Only its assignee hands a task on: a delegation by anyone else is no event of this task.
    let by_other = Assignment::new(Party::Agent(chief), worker, Effort::Low);
    assert!(task::next(&in_progress, &E::Delegated(by_other)).is_err());
    // The worker starts it, and its report goes to the lead.
    let started = task::next(&S::Pending(handed.clone()), &E::Started).unwrap();
    let reported = task::next(&started, &E::Reported(done.clone())).unwrap();
    assert_eq!(
        reported,
        S::InReview(handed.clone(), done.clone(), ReviewState::Requested)
    );
    let approved = task::next(&reported, &E::Reviewed(Verdict::Accept)).unwrap();
    let merged = E::Merged {
        commit: CommitId("abc".into()),
    };
    // Merged, it is Done: the lead that handed it on reviewed it, and the chief does not.
    assert_eq!(
        task::next(&approved, &merged),
        Ok(S::Done(handed.clone(), done.clone()))
    );
    let discard = E::Reviewed(Verdict::Discard {
        reason: "Not this way.".into(),
    });
    assert_eq!(task::next(&reported, &discard), Ok(in_progress.clone()));
    // Cancelled while it waits Pending, it is back with the lead too.
    let cancelled = E::Cancelled {
        reason: "Doing it myself.".into(),
    };
    assert_eq!(
        task::next(&S::Pending(handed), &cancelled),
        Ok(in_progress.clone())
    );
    // Back with the lead after a cancel at review, its own report goes to the chief, and its
    // merge ends the task.
    let reported = task::next(&in_progress, &E::Reported(done.clone())).unwrap();
    let approved = task::next(&reported, &E::Reviewed(Verdict::Accept)).unwrap();
    assert_eq!(task::next(&approved, &merged), Ok(S::Done(held, done)));
}

#[test]
fn trial_transitions() {
    use TrialEvent as E;
    use TrialState as S;
    let discarded = || E::Discarded { why: "why".into() };
    let stopped = || E::Stopped { why: "why".into() };
    let supports = S::Scored(TrialVerdict::Supports);
    let does_not = S::Scored(TrialVerdict::DoesNotSupport);
    let states = [
        S::Proposed,
        S::Running,
        supports,
        does_not,
        S::Committed,
        S::Discarded,
        S::Stopped,
    ];
    let run = E::RunFinished(RunScore {
        arm: Arm::Changed,
        run: 1,
        checks_passed: 3,
        checks_total: 3,
        tool_errors: 0,
        turns: 4,
        duration: Duration::from_secs(30),
        cost: Money::from_micros(1_000),
        judged: None,
    });
    let commit = E::Committed {
        commit: CommitId("abc".into()),
    };
    let events = [
        E::Started,
        run.clone(),
        E::Scored(TrialVerdict::Supports),
        E::Scored(TrialVerdict::DoesNotSupport),
        commit.clone(),
        discarded(),
        stopped(),
    ];
    let accepted = [
        (S::Proposed, E::Started, S::Running),
        (S::Running, run, S::Running),
        (S::Running, E::Scored(TrialVerdict::Supports), supports),
        (
            S::Running,
            E::Scored(TrialVerdict::DoesNotSupport),
            does_not,
        ),
        (S::Running, stopped(), S::Stopped),
        (supports, commit, S::Committed),
        (does_not, discarded(), S::Discarded),
        // A change the runs supported that main can no longer take.
        (supports, discarded(), S::Discarded),
    ];
    check_table(
        MachineKind::Trial,
        trial::next,
        |s| s.name(),
        &states,
        &events,
        &accepted,
    );
}
