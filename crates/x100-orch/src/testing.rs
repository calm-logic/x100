use std::sync::Mutex;

use tokio::sync::mpsc;
use x100_core::run::Lease;

use crate::Orchestrator;

#[derive(Default)]
pub(crate) struct Hooks {
    after_grant: Mutex<Option<mpsc::UnboundedSender<Lease>>>,
}

impl Hooks {
    pub(crate) async fn after_grant(&self, lease: Lease) {
        let hold = self.after_grant.lock().expect("hooks lock").clone();
        let Some(granted) = hold else {
            return;
        };
        let _ = granted.send(lease);
        std::future::pending::<()>().await;
    }
}

impl Orchestrator {
    pub fn hold_starts_after_grant(&self) -> mpsc::UnboundedReceiver<Lease> {
        let (granted, held) = mpsc::unbounded_channel();
        *self.shared.testing.after_grant.lock().expect("hooks lock") = Some(granted);
        held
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
