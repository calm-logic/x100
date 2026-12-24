use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::{Ch, ProjectPart, ProjectState, Stamp};
use crate::control::{Stop, StopTarget};
use crate::fold::{Corrupt, Fail, Record, unknown};
use crate::id::{AgentId, TaskId};
use crate::job::{JobState, ProjectJob, ProjectRoutine};
use crate::time::Timestamp;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StopRecord {
    pub stop: Stop,
    pub at: Timestamp,
}

impl ProjectState {
    pub fn paused_since(&self) -> Option<Timestamp> {
        self.project.as_ref()?.paused
    }

    pub fn is_paused(&self) -> bool {
        self.paused_since().is_some()
    }

    pub fn resumed_at(&self) -> Option<Timestamp> {
        self.project.as_ref()?.resumed
    }

    pub fn stops(&self) -> &BTreeMap<StopTarget, StopRecord> {
        &self.stops
    }

    pub fn stop_holding(&self, agent: AgentId) -> Option<&StopRecord> {
        self.stops.values().find(|s| s.stop.agents.contains(&agent))
    }

    pub fn stop_covering(&self, task: TaskId) -> Option<&StopRecord> {
        self.stops.values().find(|s| s.stop.tasks.contains(&task))
    }

    pub fn runnable_jobs(&self) -> impl Iterator<Item = &crate::fold::JobRecord<ProjectJob>> + '_ {
        let paused = self.is_paused();
        self.jobs.values().filter(move |j| {
            !paused
                || matches!(
                    j.job.does,
                    ProjectJob::Routine(ProjectRoutine::EndWarmPeriod { .. })
                )
        })
    }

    pub(super) fn paused(&mut self, s: Stamp, ch: &mut Ch) -> Result<(), Fail> {
        let project = self.project_mut()?;
        if project.paused.is_some() {
            return Err((None, Corrupt::AlreadyPaused));
        }
        project.paused = Some(s.at);
        ch.part(ProjectPart::Sidebar).part(ProjectPart::Settings);
        Ok(())
    }

    pub(super) fn resumed(&mut self, s: Stamp, ch: &mut Ch) -> Result<(), Fail> {
        let project = self.project_mut()?;
        let since = project.paused.take().ok_or((None, Corrupt::NotPaused))?;
        project.resumed = Some(s.at);
        let mut moved = Vec::new();
        for j in self.jobs.values_mut() {
            let JobState::Scheduled { due, every } = j.state else {
                continue;
            };
            let ProjectJob::Routine(routine) = &j.job.does else {
                continue;
            };
            if matches!(
                routine,
                ProjectRoutine::EndWarmPeriod { .. } | ProjectRoutine::Reflect
            ) {
                continue;
            }
            let by = s.at.since(since.max(j.scheduled));
            j.state = JobState::Scheduled {
                due: due + by,
                every,
            };
            if let ProjectRoutine::WaitDeadline { agent, wait } = routine {
                moved.push((*agent, *wait, by));
            }
            ch.record(Record::Job(j.job.id));
        }
        for (agent, wait, by) in moved {
            if let Some(w) = self
                .agents
                .get_mut(&agent)
                .and_then(|a| a.waits.get_mut(&wait))
            {
                w.deadline = w.deadline + by;
            }
        }
        ch.part(ProjectPart::Sidebar)
            .part(ProjectPart::Settings)
            .part(ProjectPart::Log);
        Ok(())
    }

    pub(super) fn stopped(&mut self, s: Stamp, stop: &Stop, ch: &mut Ch) -> Result<(), Fail> {
        if self.stops.contains_key(&stop.target) {
            return Err((None, Corrupt::AlreadyStopped));
        }
        for agent in &stop.agents {
            self.agent_mut(*agent)?;
            ch.record(Record::Agent(*agent));
        }
        for task in &stop.tasks {
            if !self.tasks.contains_key(task) {
                return Err(unknown(Record::Task(*task)));
            }
            ch.record(Record::Task(*task));
        }
        self.stops.insert(
            stop.target,
            StopRecord {
                stop: stop.clone(),
                at: s.at,
            },
        );
        ch.part(ProjectPart::Team).part(ProjectPart::Tasks);
        Ok(())
    }

    pub(super) fn started_again(&mut self, target: StopTarget, ch: &mut Ch) -> Result<(), Fail> {
        let record = self
            .stops
            .remove(&target)
            .ok_or((None, Corrupt::NotStopped))?;
        for agent in record.stop.agents {
            ch.record(Record::Agent(agent));
        }
        for task in record.stop.tasks {
            ch.record(Record::Task(task));
        }
        ch.part(ProjectPart::Team).part(ProjectPart::Tasks);
        Ok(())
    }
}
