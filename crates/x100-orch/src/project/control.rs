use tokio::sync::oneshot;
use x100_core::id::{AgentId, TaskId};
use x100_core::run::{Lease, RetireReason};
use x100_harness::terminal::Size;

use crate::connection::{Cmd, How};

use super::{LiveState, Loop};

impl Loop {
    pub(super) fn inbox_changed(&self, agent: Option<AgentId>) {
        for ((a, _), live) in &self.pool.live {
            if live.state == LiveState::Busy && agent.is_none_or(|id| *a == id) {
                let _ = live.cmds.send(Cmd::Inbox);
            }
        }
    }

    pub(super) async fn release_paused(&mut self) {
        if !self.ctx.store.log.with_state(|s| s.is_paused()) {
            return;
        }
        let warm: Vec<_> = self
            .pool
            .live
            .iter()
            .filter(|(_, live)| live.state == LiveState::Warm)
            .map(|(slot, _)| *slot)
            .collect();
        for slot in warm {
            self.end(slot, RetireReason::SlotNeeded, None).await;
        }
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

    pub(super) fn caught_up(&self, lease: Lease, settled: bool, ack: oneshot::Sender<()>) {
        if let Some(live) = self.pool.live.values().find(|l| l.lease == lease) {
            let _ = live.cmds.send(Cmd::CaughtUp { settled, ack });
        }
    }

    pub(super) fn resize(&self, lease: Lease, size: Size, ack: oneshot::Sender<bool>) {
        match self.pool.live.values().find(|l| l.lease == lease) {
            Some(live) => {
                let _ = live.cmds.send(Cmd::Resize(size, ack));
            }
            None => {
                let _ = ack.send(false);
            }
        }
    }
}
