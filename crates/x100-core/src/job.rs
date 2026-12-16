use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::capacity::Account;
use crate::effort::Effort;
use crate::harness::HarnessModel;
use crate::id::{AgentId, JobId, TaskId, WaitId};
use crate::machine::{MachineKind, Rejected};
use crate::party::Actor;
use crate::run::Lease;
use crate::time::Timestamp;

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Job<D> {
    pub id: JobId,
    pub when: Schedule,
    pub does: D,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Schedule {
    Once { at: Timestamp },
    Every { first: Timestamp, every: Interval },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "Duration", into = "Duration")]
pub struct Interval(Duration);

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("a repeat must be at least a millisecond")]
pub struct ZeroInterval;

impl Interval {
    pub fn new(every: Duration) -> Result<Self, ZeroInterval> {
        if every.as_millis() > 0 {
            Ok(Self(every))
        } else {
            Err(ZeroInterval)
        }
    }

    pub fn get(self) -> Duration {
        self.0
    }
}

impl TryFrom<Duration> for Interval {
    type Error = ZeroInterval;

    fn try_from(d: Duration) -> Result<Self, ZeroInterval> {
        Interval::new(d)
    }
}

impl From<Interval> for Duration {
    fn from(i: Interval) -> Duration {
        i.0
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProjectJob {
    Wake {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        conversation: Option<crate::id::MessageId>,
        reflects: bool,
        scheduled_by: AgentId,
        agent: AgentId,
        note: String,
    },
    Delegate {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        conversation: Option<crate::id::MessageId>,
        scheduled_by: AgentId,
        name: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reuse: Option<crate::id::RunId>,
        title: String,
        ask: String,
        effort: Effort,
        #[serde(default)]
        parent: Option<TaskId>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        parent_tier: Option<crate::harness::Tier>,
    },
    Routine(ProjectRoutine),
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProjectRoutine {
    EndWarmPeriod { lease: Lease },
    WaitDeadline { agent: AgentId, wait: WaitId },
    RoomWaitDeadline { agent: AgentId },
    Reflect,
    RetryHeld { agent: AgentId },
    Watchdog,
    AfterMerge,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DaemonJob {
    EndCoolOff(HarnessModel),
    ResetWindow { account: Account, window: String },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobState {
    Scheduled {
        due: Timestamp,
        every: Option<Interval>,
    },
    Done,
    Cancelled,
}

impl JobState {
    pub fn initial(when: &Schedule) -> JobState {
        match *when {
            Schedule::Once { at } => JobState::Scheduled {
                due: at,
                every: None,
            },
            Schedule::Every { first, every } => JobState::Scheduled {
                due: first,
                every: Some(every),
            },
        }
    }

    pub fn name(&self) -> &'static str {
        match self {
            JobState::Scheduled { .. } => "Scheduled",
            JobState::Done => "Done",
            JobState::Cancelled => "Cancelled",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobEvent {
    Fired { at: Timestamp },
    Cancelled { by: Actor },
}

impl JobEvent {
    pub fn name(&self) -> &'static str {
        match self {
            JobEvent::Fired { .. } => "Fired",
            JobEvent::Cancelled { .. } => "Cancelled",
        }
    }
}

pub fn next(state: &JobState, event: &JobEvent) -> Result<JobState, Rejected> {
    let rejected = |event: &'static str| Rejected {
        machine: MachineKind::Job,
        state: state.name(),
        event,
    };
    match (*state, *event) {
        (JobState::Scheduled { due, .. }, JobEvent::Fired { at }) if at < due => {
            Err(rejected("Fired before due"))
        }
        (JobState::Scheduled { every: None, .. }, JobEvent::Fired { .. }) => Ok(JobState::Done),
        (
            JobState::Scheduled {
                due,
                every: Some(every),
            },
            JobEvent::Fired { at },
        ) => Ok(JobState::Scheduled {
            due: next_after(due, every, at),
            every: Some(every),
        }),
        (JobState::Scheduled { .. }, JobEvent::Cancelled { .. }) => Ok(JobState::Cancelled),
        _ => Err(rejected(event.name())),
    }
}

fn next_after(due: Timestamp, every: Interval, at: Timestamp) -> Timestamp {
    let step = u64::try_from(every.get().as_millis())
        .unwrap_or(u64::MAX)
        .max(1);
    let behind = at.as_millis().saturating_sub(due.as_millis());
    let steps = behind / step + 1;
    Timestamp::from_millis(due.as_millis().saturating_add(steps.saturating_mul(step)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    proptest! {
        #[test]
        fn a_repeating_job_is_next_due_at_the_first_time_in_its_series_after_it_fired(
            due in 0u64..1_000_000, every in 1u64..10_000, late in 0u64..1_000_000
        ) {
            let interval = Interval::new(Duration::from_millis(every)).unwrap();
            let at = Timestamp::from_millis(due + late);
            let due_at = Timestamp::from_millis(due);
            let state = JobState::Scheduled { due: due_at, every: Some(interval) };
            let after = next(&state, &JobEvent::Fired { at }).unwrap();
            let JobState::Scheduled { due: next_due, .. } = after else {
                panic!("a repeating job stays scheduled");
            };
            let next_due = next_due.as_millis();
            prop_assert!(next_due > at.as_millis());
            prop_assert!(next_due - at.as_millis() <= every);
            prop_assert_eq!((next_due - due) % every, 0);
        }
    }

    #[test]
    fn a_zero_repeat_cannot_be_made() {
        assert_eq!(Interval::new(Duration::ZERO), Err(ZeroInterval));
        assert!(serde_json::from_str::<Interval>(r#"{"secs":0,"nanos":0}"#).is_err());
    }
}
