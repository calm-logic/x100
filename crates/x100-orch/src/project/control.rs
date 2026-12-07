use tokio::sync::oneshot;
use x100_core::id::{AgentId, DriverId, TaskId};
use x100_drivers::terminal::Size;

use crate::driver::{Cmd, How};

use super::{LiveState, Loop};

impl Loop {
    pub(super) fn stop(&mut self, driver: DriverId, ack: oneshot::Sender<bool>) {
        let Some(stopped) = self
            .pool
            .live
            .values_mut()
            .find(|l| l.driver == driver)
            .and_then(|l| l.stop(How::Builder))
        else {
            let _ = ack.send(false);
            return;
        };
        tokio::spawn(async move {
            let _ = ack.send(stopped.await.is_ok());
        });
    }

    pub(super) fn halt(&mut self, agents: Option<&[AgentId]>, ack: oneshot::Sender<()>) {
        let mut ending = Vec::new();
        for ((agent, _), live) in &mut self.pool.live {
            if agents.is_some_and(|a| !a.contains(agent)) {
                continue;
            }
            if let Some(ended) = live.stop(How::Halt) {
                ending.push(ended);
            }
        }
        tokio::spawn(async move {
            for ended in ending {
                let _ = ended.await;
            }
            let _ = ack.send(());
        });
    }

    pub(super) fn interrupt(
        &self,
        agent: AgentId,
        task: Option<TaskId>,
        ack: oneshot::Sender<bool>,
    ) {
        let asked: Vec<_> = self
            .pool
            .live
            .iter()
            .filter(|((a, slot), live)| {
                *a == agent
                    && live.state == LiveState::Busy
                    && (task.is_none() || slot.is_none() || *slot == task)
            })
            .filter_map(|(_, live)| {
                let (tx, rx) = oneshot::channel();
                live.cmds.send(Cmd::Interrupt(tx)).ok().map(|()| rx)
            })
            .collect();
        tokio::spawn(async move {
            let mut any = false;
            for stopped in asked {
                any |= stopped.await.unwrap_or(false);
            }
            let _ = ack.send(any);
        });
    }

    pub(super) fn resize(&self, driver: DriverId, size: Size, ack: oneshot::Sender<bool>) {
        match self.pool.live.values().find(|l| l.driver == driver) {
            Some(live) => {
                let _ = live.cmds.send(Cmd::Resize(size, ack));
            }
            None => {
                let _ = ack.send(false);
            }
        }
    }
}
