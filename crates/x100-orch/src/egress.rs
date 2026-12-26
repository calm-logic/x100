use std::net::IpAddr;
use std::sync::Arc;

use x100_core::action::{Action, Ended, Request};
use x100_core::credential::CredentialUse;
use x100_core::event::ProjectEvent;
use x100_core::id::{ActionId, AgentId, ProjectId};
use x100_core::party::Actor;

use crate::admit::LetOut;
use crate::store::blocking;
use crate::{Orchestrator, admit, ctx, gate, new_id};

impl Orchestrator {
    pub fn admission(&self) -> Arc<dyn x100_vault::Admission> {
        Arc::new(Gatekeeper(self.clone()))
    }

    pub async fn egress(
        &self,
        project: ProjectId,
        agent: AgentId,
        request: Request,
        action: Option<ActionId>,
        uses: Vec<CredentialUse>,
        end: EgressEnd,
    ) {
        let used = action.filter(|_| end != EgressEnd::NotAdmitted);
        let let_out = used.and_then(|id| {
            self.shared
                .in_flight
                .lock()
                .expect("in-flight lock")
                .remove(&id)
        });
        let Ok(ctx) = self.ctx(project) else {
            return;
        };
        let mut request = request;
        if let Request::Egress { path, .. } = &mut request {
            *path = self.shared.redactor.redact_str(path);
        }
        let Request::Egress {
            ref host,
            ref method,
            ref path,
            ..
        } = request
        else {
            return;
        };
        let mut events: ctx::Events = Vec::new();
        let not_sent = |why: String| Ended::NotSent { why };
        let ended = match &end {
            EgressEnd::Went | EgressEnd::NotAdmitted => Ended::CarriedOut,
            EgressEnd::Failed(why) => Ended::Failed { error: why.clone() },
            EgressEnd::NotSent(why) => not_sent(why.clone()),
            EgressEnd::RefusedByProxy => not_sent(format!("the proxy refuses {host}")),
            EgressEnd::Dropped => not_sent(format!("{host} telemetry is dropped by default")),
        };
        match (action, &end) {
            (Some(_), EgressEnd::NotAdmitted) => {}
            (Some(id), _) => match let_out {
                Some(LetOut::Routine(routine)) => {
                    events.push(gate::routine_ended(*routine, ended));
                }
                Some(LetOut::Granted) | None => events.push(gate::ended(id, &ended)),
            },
            (None, EgressEnd::NotAdmitted) => {
                eprintln!("x100: a request to {host} went out before the gate was ready: refused");
            }
            (None, _) => {
                let how = match end {
                    EgressEnd::RefusedByProxy => x100_gate::Settled::RefusedByProxy,
                    EgressEnd::Dropped => x100_gate::Settled::TelemetryDropped,
                    _ => x100_gate::Settled::Provider,
                };
                let ruling = x100_gate::settled(how, host, method, path);
                let action = Action {
                    id: new_id(&*ctx.clock, ActionId::new),
                    agent,
                    request: request.clone(),
                };
                match gate::routine(&action, &ruling) {
                    Some(routine) => events.push(gate::routine_ended(routine, ended)),
                    None => {
                        events.extend(gate::proposed(&action, &ruling));
                        events.push(gate::ended(action.id, &ended));
                    }
                }
            }
        }
        events.extend(
            uses.into_iter()
                .map(|u| (Actor::Daemon, ProjectEvent::CredentialUsed(u))),
        );
        if events.is_empty() {
            return;
        }
        blocking(move || {
            if let Err(e) = ctx.writer().append(events) {
                eprintln!("x100: an egress of project {project} could not be recorded: {e}");
            }
        })
        .await;
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EgressEnd {
    Went,
    Failed(String),
    NotSent(String),
    RefusedByProxy,
    NotAdmitted,
    Dropped,
}

struct Gatekeeper(Orchestrator);

#[async_trait::async_trait]
impl x100_vault::Admission for Gatekeeper {
    async fn admit(
        &self,
        requester: x100_vault::Requester,
        method: &str,
        host: &str,
        path: &str,
        git: Option<x100_core::action::GitService>,
        private: &[IpAddr],
    ) -> x100_vault::Admit {
        let shared = &self.0.shared;
        let Ok(ctx) = self.0.ctx(requester.project) else {
            return x100_vault::Admit::Refuse {
                action: None,
                why: "x100 refused this: the project is not open".into(),
            };
        };
        let request = Request::Egress {
            lease: requester.lease,
            host: host.to_owned(),
            method: method.to_owned(),
            path: shared.redactor.redact_str(path),
            git,
            private: private.to_vec(),
        };
        match admit::admit(shared, &ctx, requester.agent, request).await {
            admit::Admitted::Go(action) => x100_vault::Admit::Go { action },
            admit::Admitted::Refused { action, why } => x100_vault::Admit::Refuse { action, why },
        }
    }

    async fn asks_about(
        &self,
        requester: x100_vault::Requester,
        host: &str,
        private: &[IpAddr],
    ) -> bool {
        let Ok(ctx) = self.0.ctx(requester.project) else {
            return true;
        };
        let (host, private) = (host.to_owned(), private.to_vec());
        blocking(move || {
            ctx.writer()
                .read(|s| x100_gate::asks_about_private(s, &host, &private))
        })
        .await
    }
}
