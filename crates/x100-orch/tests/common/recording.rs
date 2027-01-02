use async_trait::async_trait;
use std::sync::Arc;
use x100_core::harness::{HarnessKind, ModelOffer, Support};
use x100_harness::{ConnectionHandle, ConnectionSpec, Harness, StartError};

use super::{Endpoints, Mode, Modes, Starts};

pub struct Recording {
    pub inner: Arc<dyn Harness>,
    pub endpoints: Endpoints,
    pub starts: Starts,
    pub modes: Modes,
}

#[async_trait]
impl Harness for Recording {
    fn kind(&self) -> HarnessKind {
        self.inner.kind()
    }

    fn models(&self) -> Vec<ModelOffer> {
        self.inner.models()
    }

    fn supports(&self) -> Support {
        self.inner.supports()
    }

    async fn start(&self, spec: ConnectionSpec) -> Result<ConnectionHandle, StartError> {
        self.starts.lock().expect("starts lock").push(spec.lease);
        self.modes.lock().expect("modes lock").push(Mode {
            lease: spec.lease,
            code_mode: spec.code_mode,
            long_history: spec.long_history,
        });
        if let Some(endpoint) = &spec.tools {
            self.endpoints
                .lock()
                .expect("endpoints lock")
                .insert(spec.lease, endpoint.clone());
        }
        self.inner.start(spec).await
    }
}
