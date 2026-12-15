use std::sync::{Arc, Mutex};

use tokio::sync::{mpsc, oneshot, watch};
use x100_core::id::{AgentId, ProjectId};
use x100_core::run::Lease;

use crate::Orchestrator;

type Holds = Arc<dyn Fn(AgentId) -> bool + Send + Sync>;

#[derive(Default)]
pub(crate) struct Hooks {
    after_grant: Mutex<Option<(Option<AgentId>, mpsc::UnboundedSender<Lease>)>>,
    turn_end_notices: Mutex<Option<(Holds, watch::Receiver<bool>)>>,
}

impl Hooks {
    pub(crate) async fn after_grant(&self, agent: AgentId, lease: Lease) {
        let hold = self.after_grant.lock().expect("hooks lock").clone();
        let Some((_, granted)) = hold.filter(|(only, _)| only.is_none_or(|a| a == agent)) else {
            return;
        };
        let _ = granted.send(lease);
        std::future::pending::<()>().await;
    }
}

impl Hooks {
    pub(crate) async fn before_turn_end_notice(&self, agent: AgentId) {
        let hold = self.turn_end_notices.lock().expect("hooks lock").clone();
        let Some((_, mut released)) = hold.filter(|(holds, _)| holds(agent)) else {
            return;
        };
        let _ = released.wait_for(|released| *released).await;
    }
}

impl Orchestrator {
    pub fn hold_turn_end_notices_of(
        &self,
        holds: impl Fn(AgentId) -> bool + Send + Sync + 'static,
    ) -> watch::Sender<bool> {
        let (release, released) = watch::channel(false);
        *self
            .shared
            .testing
            .turn_end_notices
            .lock()
            .expect("hooks lock") = Some((Arc::new(holds), released));
        release
    }

    pub fn hold_starts_after_grant(&self, only: Option<AgentId>) -> mpsc::UnboundedReceiver<Lease> {
        let (granted, held) = mpsc::unbounded_channel();
        *self.shared.testing.after_grant.lock().expect("hooks lock") = Some((only, granted));
        held
    }

    pub async fn hold_writer(&self, project: ProjectId) -> std::sync::mpsc::Sender<()> {
        let ctx = self.ctx(project).expect("an open project");
        let (release, released) = std::sync::mpsc::channel();
        let (holding, held) = oneshot::channel();
        std::thread::spawn(move || {
            let _writer = ctx.writer();
            let _ = holding.send(());
            let _ = released.recv();
        });
        held.await.expect("the writer is held");
        release
    }

    pub async fn crash(&self) {
        let handles: Vec<_> = self
            .projects
            .lock()
            .expect("projects lock")
            .drain()
            .map(|(_, p)| p)
            .collect();
        for p in handles {
            p.task.abort();
            let _ = p.task.await;
        }
    }
}
