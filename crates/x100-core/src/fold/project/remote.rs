use super::*;
use crate::action::{ActionEvent, ActionState, Request};
use crate::environment::EnvironmentStatus;
use crate::environment::remote::{RemoteOperation, RemoteResult};
use crate::id::ActionId;
use crate::party::Actor;

type Refusal = Result<(), &'static str>;

const PAUSED: &str = "the project is paused";
const STOPPED: &str = "the builder stopped the work it belongs to";

impl ProjectState {
    pub fn remote_run(&self, id: ActionId) -> Option<(&ActionRecord, &RemoteOperation)> {
        let record = self.action(id)?;
        let Request::Remote(op) = &record.action.request else {
            return None;
        };
        Some((record, op))
    }

    pub fn remote_runs(&self) -> impl Iterator<Item = (&ActionRecord, &RemoteOperation)> {
        self.actions().filter_map(|r| match &r.action.request {
            Request::Remote(op) => Some((r, op.as_ref())),
            _ => None,
        })
    }

    pub fn open_remote_runs(&self) -> impl Iterator<Item = (&ActionRecord, &RemoteOperation)> {
        self.remote_runs()
            .filter(|(r, _)| matches!(r.state, ActionState::Allowed | ActionState::Approved))
    }

    pub fn remote_result(&self, id: ActionId) -> Option<&RemoteResult> {
        self.remote_results.get(&id)
    }

    pub fn still_grants(&self, op: &RemoteOperation) -> Refusal {
        let env = self
            .environment(op.environment)
            .ok_or("the environment was taken away")?;
        let same = env.machine() == Some((op.machine, op.workdir.as_str()))
            && env.name == op.environment_name
            && env.purpose == op.purpose
            && env.status == EnvironmentStatus::Active;
        if !same {
            return Err("the environment changed");
        }
        Ok(())
    }

    pub fn may_go_on_remotely(&self, op: &RemoteOperation) -> Refusal {
        if self.is_paused() {
            return Err(PAUSED);
        }
        if self.stop_covering(op.task).is_some() || self.stop_holding(op.actor).is_some() {
            return Err(STOPPED);
        }
        if !self.works_on(op.actor, op.task) {
            return Err("its task is no longer in progress");
        }
        self.still_grants(op)?;
        if !op.is_background() && self.live_lease_of(op.lease.run) != Some(op.lease) {
            return Err("the connection that asked for it ended");
        }
        Ok(())
    }

    pub fn may_go_on_after(&self, event: &ProjectEvent, op: &RemoteOperation) -> Refusal {
        match event {
            ProjectEvent::Paused => Err(PAUSED),
            ProjectEvent::Stopped(stop)
                if stop.tasks.contains(&op.task) || stop.agents.contains(&op.actor) =>
            {
                Err(STOPPED)
            }
            _ => self.may_go_on_remotely(op),
        }
    }

    pub fn may_start_remotely(&self, op: &RemoteOperation) -> Refusal {
        self.may_go_on_remotely(op)?;
        let lease = self
            .lease(op.lease)
            .ok_or("the connection that asked for it ended")?;
        let acting = self.live_lease_of(op.lease.run) == Some(op.lease)
            && self.acting_leases(op.actor).contains(&op.lease)
            && lease.run.agent == op.actor;
        if !acting {
            return Err("the connection that asked for it ended");
        }
        if lease.task != Some(op.task) {
            return Err("the connection that asked for it works on another task now");
        }
        Ok(())
    }

    pub(super) fn admit_remote(&self, id: ActionId, event: &ActionEvent) -> Refusal {
        let Some((_, op)) = self.remote_run(id) else {
            return Ok(());
        };
        let clean = self.remote_result(id).map(RemoteResult::ran_to_its_end);
        match (event, clean) {
            (ActionEvent::Allowed | ActionEvent::Approved, _) => self.may_start_remotely(op),
            (ActionEvent::CarriedOut, Some(true)) | (ActionEvent::Failed { .. }, Some(false)) => {
                Ok(())
            }
            (ActionEvent::CarriedOut, _) => {
                Err("a remote command is carried out only when its clean end is recorded")
            }
            (ActionEvent::Failed { .. }, _) => {
                Err("a remote command fails only when how it ended is recorded")
            }
            _ => Ok(()),
        }
    }

    pub(super) fn remote_ended(
        &mut self,
        s: Stamp,
        id: ActionId,
        result: &RemoteResult,
        ch: &mut Ch,
    ) -> Result<(), Fail> {
        let record = Record::Action(id);
        let refuse = |why| Err((Some(record), Corrupt::RemoteRun(why)));
        let Some((action, _)) = self.remote_run(id) else {
            return Err(unknown(record));
        };
        if s.by != Actor::Daemon {
            return refuse("only the daemon records how a remote command ended");
        }
        if !matches!(action.state, ActionState::Allowed | ActionState::Approved) {
            return refuse("only a remote command that was let through can end");
        }
        if self.remote_results.contains_key(&id) {
            return refuse("a remote command ends once");
        }
        self.remote_results.insert(id, result.clone());
        ch.record(record);
        Ok(())
    }
}
