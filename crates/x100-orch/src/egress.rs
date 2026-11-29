//! Requests out through the vault's proxy: the gate asked before each goes, and how each ended
//! recorded after, with the credential uses it made. A request the rules let through at low risk
//! is recorded only then, whole.

use std::sync::Arc;

use x100_core::action::{Action, Request};
use x100_core::credential::CredentialUse;
use x100_core::event::ProjectEvent;
use x100_core::id::{ActionId, AgentId, ProjectId};
use x100_core::party::Actor;

use crate::admit::LetOut;
use crate::store::blocking;
use crate::{Orchestrator, admit, ctx, gate, new_id};

impl Orchestrator {
    /// What the vault's proxy asks before a request goes out: the gate, for this daemon's
    /// projects.
    pub fn admission(&self) -> Arc<dyn x100_vault::Admission> {
        Arc::new(Gatekeeper(self.clone()))
    }

    /// A request a driver sent out through the proxy, as its report tells how it ended. `action`
    /// is the gate's, when the gate was asked: it is ended here. A request the gate was not asked
    /// about, to the driver's own provider or to a host the proxy refuses, is recorded whole.
    /// Either way, with the credential uses it made.
    pub async fn egress(
        &self,
        project: ProjectId,
        agent: AgentId,
        request: Request,
        action: Option<ActionId>,
        uses: Vec<CredentialUse>,
        end: EgressEnd,
    ) {
        let let_out = action.and_then(|id| {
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
            driver,
            ..
        } = request
        else {
            return;
        };
        // A refusal says whose request it was, so the Log names the harness that sent it.
        let end = match end {
            EgressEnd::Refused(why) => {
                let harness = ctx
                    .store
                    .log
                    .with_state(|s| s.driver(driver).map(|d| d.driver.harness))
                    .and_then(|h| self.shared.harness(h))
                    .map(|h| h.kind().name().to_owned());
                EgressEnd::Refused(match harness {
                    Some(name) => format!("{name}: {why}"),
                    None => why,
                })
            }
            end => end,
        };
        let mut events: ctx::Events = Vec::new();
        let error = match &end {
            EgressEnd::Went => None,
            EgressEnd::Failed(why) => Some(why.clone()),
            EgressEnd::RefusedByProxy => Some(format!("the proxy refuses {host}")),
            EgressEnd::Refused(why) => Some(why.clone()),
            EgressEnd::NotAdmitted => None,
        };
        match (action, &end) {
            (Some(_), EgressEnd::NotAdmitted) => {}
            (Some(id), _) => match let_out {
                Some(LetOut::Routine(routine)) => {
                    events.push(gate::routine_ended(*routine, error));
                }
                Some(LetOut::Granted) | None => events.push(gate::finished(id, error)),
            },
            (None, EgressEnd::NotAdmitted) => {
                eprintln!("x100: a request to {host} went out before the gate was ready: refused");
            }
            (None, _) => {
                let how = match end {
                    EgressEnd::RefusedByProxy | EgressEnd::Refused(_) => {
                        x100_gate::Settled::RefusedByProxy
                    }
                    _ => x100_gate::Settled::Provider,
                };
                let ruling = x100_gate::settled(how, host, method, path);
                let action = Action {
                    id: new_id(&*ctx.clock, ActionId::new),
                    agent,
                    request: request.clone(),
                };
                match gate::routine(&action, &ruling) {
                    Some(routine) => events.push(gate::routine_ended(routine, error)),
                    None => {
                        events.extend(gate::proposed(&action, &ruling));
                        events.push(gate::finished(action.id, error));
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

/// How a request through the proxy ended, as its report says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EgressEnd {
    /// It went out and was answered, or its tunnel opened.
    Went,
    Failed(String),
    /// The proxy refuses the host; nothing went out.
    RefusedByProxy,
    /// The proxy refused what the request carried, for the reason given; nothing went out.
    Refused(String),
    /// The gate did not let it through; nothing went out.
    NotAdmitted,
}

/// The gate, as the vault's proxy asks it.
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
    ) -> x100_vault::Admit {
        let shared = &self.0.shared;
        let Ok(ctx) = self.0.ctx(requester.project) else {
            return x100_vault::Admit::Refuse {
                action: None,
                why: "x100 refused this: the project is not open".into(),
            };
        };
        let request = Request::Egress {
            driver: requester.driver,
            host: host.to_owned(),
            method: method.to_owned(),
            // A known value an agent sent in the path itself never reaches the record.
            path: shared.redactor.redact_str(path),
            git,
        };
        if matches!(requester.purpose, x100_core::driver::Purpose::Lab { .. }) {
            return lab(&ctx, requester.agent, request).await;
        }
        match admit::admit(shared, &ctx, requester.agent, request).await {
            admit::Admitted::Go(action) => x100_vault::Admit::Go { action },
            admit::Admitted::Refused { action, why } => x100_vault::Admit::Refuse { action, why },
        }
    }
}

/// A lab driver's request out, settled without the gate's judging and recorded: a read goes, and
/// its report ends the action; a write is refused and ended here, and nothing of it goes out.
async fn lab(ctx: &Arc<ctx::ProjectCtx>, agent: AgentId, request: Request) -> x100_vault::Admit {
    let Request::Egress {
        host,
        method,
        path,
        git,
        ..
    } = &request
    else {
        unreachable!("only a request out is admitted here")
    };
    let how = x100_gate::Settled::lab(method, *git);
    let ruling = x100_gate::settled(how, host, method, path);
    let action = Action {
        id: new_id(&*ctx.clock, ActionId::new),
        agent,
        request: request.clone(),
    };
    let id = action.id;
    let mut events = gate::proposed(&action, &ruling);
    let why = "x100 refused this: a lab driver never writes outside the lab";
    if how == x100_gate::Settled::LabWrite {
        events.push(gate::finished(id, Some(why.to_owned())));
    }
    let ctx = Arc::clone(ctx);
    let recorded = blocking(move || ctx.writer().append(events)).await;
    match (recorded, how) {
        (Ok(_), x100_gate::Settled::LabRead) => x100_vault::Admit::Go { action: id },
        (Ok(_), _) => x100_vault::Admit::Refuse {
            action: Some(id),
            why: why.into(),
        },
        (Err(e), _) => x100_vault::Admit::Refuse {
            action: None,
            why: format!("x100 refused this: it could not be recorded ({e})"),
        },
    }
}
