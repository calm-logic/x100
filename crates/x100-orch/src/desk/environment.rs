//! The project writer fences an environment operation before granting its single dispatch.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use hmac::{Hmac, Mac};
use serde_json::json;
use sha2::Sha256;
use x100_core::action::{Action, ActionEvent, ActionState, Decision, Request};
use x100_core::credential::{CredentialUse, Via};
use x100_core::environment::http::{
    HttpCredentialUse, HttpEvidence, HttpInput, HttpOperation, HttpStatus,
};
use x100_core::event::ProjectEvent;
use x100_core::evidence::{EvidenceItem, EvidenceKind};
use x100_core::fold::{ActionRecord, ProjectState};
use x100_core::id::{ActionId, DriverId, ProjectId};
use x100_core::inbox::InboxItem;
use x100_core::party::{Actor, Party};
use x100_core::time::{Clock, Timestamp};
use x100_core::tool::ToolCall;
use x100_vault::{DaemonCall, Proxy, Requester};

use super::{Desk, Ticket, fence};
use crate::builder::Refused;
use crate::ctx::{Events, ProjectCtx, Writer};
use crate::{gate, new_id, settle::deliver, store::blocking};

const APPROVAL_LIFETIME: Duration = Duration::from_secs(120);
const PENDING_PER_PROJECT: usize = 128;

pub(super) type PendingCalls = HashMap<(ProjectId, ActionId), Pending>;

fn has_room(pending: &PendingCalls, project: ProjectId) -> bool {
    pending
        .keys()
        .filter(|(owner, _)| *owner == project)
        .count()
        < PENDING_PER_PROJECT
}

pub(super) struct Pending {
    call: DaemonCall,
    proxy: Proxy,
}

impl Pending {
    fn credential_available(&self, project: x100_core::id::ProjectId) -> bool {
        self.call.credential.is_none_or(|reference| {
            self.proxy
                .environment_credential_available(project, reference, &self.call.authority())
        })
    }
}

enum Start {
    Reply(String),
    Dispatch(Box<(ActionRecord, Pending)>),
}

struct Binding {
    operation: HttpOperation,
    requester: Requester,
    live: bool,
}

impl Binding {
    fn of(
        ctx: &ProjectCtx,
        state: &ProjectState,
        driver: DriverId,
        input: &HttpInput,
    ) -> Result<Self, String> {
        let actor = fence(state, driver)?;
        let run = state.driver(driver).expect("fenced run");
        let task = run.task.ok_or("environment HTTP needs an active task")?;
        let env = state.environment(input.environment);
        let operation = HttpOperation {
            project: ctx.id,
            actor,
            task,
            run: driver,
            generation: run.started,
            executor: run.driver.machine,
            environment: input.environment,
            purpose: env.map(|e| e.purpose),
            revision: env.and_then(|e| e.http.as_ref()).map(|http| http.revision),
            expires: ctx.clock.now() + APPROVAL_LIFETIME,
            read: false,
            fingerprint: String::new(),
            request: None,
            approval_request: None,
        };
        let requester = Requester {
            project: ctx.id,
            agent: actor,
            driver,
            purpose: run.driver.purpose,
        };
        Ok(Self {
            operation,
            requester,
            live: state.task_allows_environment_http(actor, task),
        })
    }
}

impl Desk {
    fn proxy(&self) -> Option<Proxy> {
        self.sandboxes.get()?.proxy().cloned()
    }

    pub(crate) fn prune_environment_calls(
        &self,
        project: ProjectId,
        w: &Writer<'_>,
    ) -> x100_store::Result<()> {
        let mut pending = self
            .environment_calls
            .lock()
            .expect("environment HTTP lock");
        let (keys, events) = w.read(|state| {
            let mut keys = Vec::new();
            let mut events = Vec::new();
            let mut candidates: Vec<_> = pending
                .keys()
                .copied()
                .filter(|(owner, _)| *owner == project)
                .collect();
            candidates.sort_unstable();
            for key in candidates {
                match state.action(key.1) {
                    Some(record) if record.state == ActionState::Held => {
                        if let Err(why) =
                            state.check_environment_http(operation(record), w.clock().now())
                        {
                            keys.push(key);
                            events.extend(refused_events(record, w.clock(), why.into()));
                        }
                    }
                    _ => keys.push(key),
                }
            }
            (keys, events)
        });
        if !events.is_empty() {
            w.append(events)?;
        }
        for key in keys {
            pending.remove(&key);
        }
        Ok(())
    }

    pub(super) async fn discard_environment_calls(&self, ctx: Arc<ProjectCtx>, driver: DriverId) {
        let project = ctx.id;
        let ids = blocking(move || {
            let w = ctx.writer();
            let (ids, events) = w.read(|s| {
                let mut ids = Vec::new();
                let mut events = Vec::new();
                for record in s.held_actions() {
                    if matches!(&record.action.request, Request::EnvironmentHttp(op) if op.run == driver) {
                        ids.push(record.action.id);
                        events.extend(refused_events(record, w.clock(), "the run grant ended".into()));
                    }
                }
                (ids, events)
            });
            if let Err(error) = w.append(events) {
                eprintln!("x100: could not record closure of environment operations for {driver}: {error}");
            }
            ids
        }).await;
        let mut calls = self
            .environment_calls
            .lock()
            .expect("environment HTTP lock");
        for id in ids {
            calls.remove(&(project, id));
        }
    }

    pub(super) async fn environments(&self, ticket: &Ticket) -> Result<String, String> {
        let ctx = Arc::clone(&ticket.ctx);
        let driver = ticket.driver;
        let proxy = self.proxy();
        let redactor = self.redactor.clone();
        blocking(move || {
            let w = ctx.writer();
            let (actor, list) = w.read(|state| {
                let actor = fence(state, driver)?;
                let run = state.driver(driver).expect("fenced run");
                let mut list = Vec::new();
                if let (Some(proxy), Some(task)) = (proxy, run.task)
                    && state.task_allows_environment_http(actor, task)
                {
                    for env in state
                        .environments()
                        .filter(|env| env.http_available_on(run.driver.machine))
                    {
                        let Some(http) = &env.http else { continue };
                        let config = &http.config;
                        let Ok(base_path) =
                            crate::environment_http::validate_http(env.purpose, config)
                        else {
                            continue;
                        };
                        if let Some(reference) = config.credential
                            && !crate::environment_http::credential_visible(
                                &proxy, ctx.id, config, reference,
                            )
                        {
                            continue;
                        }
                        list.push(json!({
                            "id": env.id, "name": env.name, "purpose": env.purpose,
                            "capabilities": { "http": {
                                "methods": crate::environment_http::methods(config),
                                "base_path": base_path,
                                "allowed_paths": config.allowed_paths,
                                "read_endpoints": config.read_endpoints,
                            }},
                        }));
                    }
                }
                Ok::<_, String>((actor, list))
            })?;
            let action = Action {
                id: new_id(w.clock(), ActionId::new),
                agent: actor,
                request: Request::Tool {
                    driver,
                    call: ToolCall::Environments {},
                },
            };
            let rating = w.read(|s| gate::rule(s, &action)).classification().clone();
            let mut events = gate::proposed(&action, &x100_gate::Ruling::Allow(rating));
            events.push(gate::finished(action.id, None));
            w.append(events).map_err(|e| e.to_string())?;
            Ok(redactor.remask(&json!({ "environments": list }).to_string()))
        })
        .await
    }

    pub(super) async fn environment_http(
        &self,
        ticket: &Ticket,
        input: HttpInput,
    ) -> Result<String, String> {
        let ctx = Arc::clone(&ticket.ctx);
        let started = ctx.clock.now();
        let id = input
            .operation_id
            .unwrap_or_else(|| new_id(&*ctx.clock, ActionId::new));
        let driver = ticket.driver;
        let lookup = Arc::clone(&ctx);
        let desk = Arc::clone(&ticket.desk);
        let (mut binding, env, duplicate, input) = blocking(move || {
            let w = lookup.writer();
            desk.prune_environment_calls(lookup.id, &w)
                .map_err(|e| e.to_string())?;
            w.read(|state| {
                let binding = Binding::of(&lookup, state, driver, &input)?;
                let duplicate =
                    existing(state, id, binding.operation.actor, binding.operation.task)?;
                Ok::<_, String>((
                    binding,
                    state.environment(input.environment).cloned(),
                    duplicate,
                    input,
                ))
            })
        })
        .await?;
        if let Some(reply) = duplicate {
            return Ok(reply);
        }

        let prepared = async {
            if !binding.live {
                return Err("the operation needs an active task and run grant".into());
            }
            let proxy = self.proxy().ok_or("environment HTTP is unavailable")?;
            let env = env.as_ref().ok_or("there is no such environment")?;
            let built = crate::environment_http::prepare(
                &proxy,
                &self.redactor,
                binding.requester,
                env,
                &input,
                binding.operation.executor,
            )
            .await?;
            Ok::<_, String>((
                Pending {
                    proxy,
                    call: built.call,
                },
                built.request,
                built.approval_request,
                built.read,
            ))
        }
        .await;

        let mut failure = None;
        let pending = match prepared {
            Ok((pending, request, approval_request, read)) => {
                binding.operation.request = Some(request);
                binding.operation.approval_request = approval_request;
                binding.operation.read = read;
                Some(pending)
            }
            Err(why) => {
                failure = Some(why);
                None
            }
        };
        let desk = Arc::clone(&ticket.desk);
        let write_ctx = Arc::clone(&ctx);
        let start = blocking(move || {
            let w = write_ctx.writer();
            desk.prune_environment_calls(write_ctx.id, &w)
                .map_err(|e| e.to_string())?;
            let mut passes = desk.passes.lock().expect("desk lock");
            if let Some(reply) =
                w.read(|s| existing(s, id, binding.operation.actor, binding.operation.task))?
            {
                return Ok(Start::Reply(reply));
            }
            let pass = passes
                .get_mut(&driver)
                .filter(|p| !p.closed)
                .ok_or("the run grant ended")?;
            if let Some(pending) = &pending {
                binding.operation.fingerprint =
                    fingerprint(&binding.operation, id, &pass.token, &pending.call);
                failure = w.read(|s| authority(s, &binding.operation, w.clock().now()).err());
                if failure.is_none() && !pending.credential_available(binding.operation.project) {
                    failure = Some("the environment credential is unavailable".into());
                }
            }
            let action = Action {
                id,
                agent: binding.operation.actor,
                request: Request::EnvironmentHttp(Box::new(binding.operation)),
            };
            let mut record = ActionRecord {
                action,
                proposed: started,
                state: ActionState::Allowed,
                classification: None,
                decided: None,
                error: None,
            };
            let ruling = w.read(|s| gate::rule(s, &record.action));
            let op = operation(&record);
            if ruling.is_held() && failure.is_none() {
                let mut held = desk
                    .environment_calls
                    .lock()
                    .expect("environment HTTP lock");
                if has_room(&held, op.project) {
                    w.append(gate::proposed(&record.action, &ruling))
                        .map_err(|e| e.to_string())?;
                    held.insert((op.project, id), pending.expect("validated request"));
                    let desk = Arc::downgrade(&desk);
                    let ctx = Arc::downgrade(&write_ctx);
                    let delay = op.expires.since(w.clock().now());
                    tokio::spawn(async move {
                        tokio::time::sleep(delay).await;
                        if let (Some(desk), Some(ctx)) = (desk.upgrade(), ctx.upgrade()) {
                            blocking(move || {
                                if let Err(error) = desk.prune_environment_calls(ctx.id, &ctx.writer()) {
                                    eprintln!("x100: could not expire pending environment operations: {error}");
                                }
                            }).await;
                        }
                    });
                    pass.last = Some((id, crate::tools::Tool::EnvHttp));
                    return Ok(Start::Reply(progress(id, "held")));
                }
                failure = Some("the environment approval queue is full".into());
            }
            if let Some(why) = failure {
                let mut events = vec![gate::proposal(&record.action)];
                events.push(action_event(
                    id,
                    ActionEvent::Classified(ruling.classification().clone()),
                ));
                events.push(action_event(
                    id,
                    ActionEvent::Refused { error: why.clone() },
                ));
                let evidence = result(
                    &record,
                    w.clock().now(),
                    HttpStatus::Refused,
                    Some(why),
                    None,
                );
                events.push(evidence_event(op, &evidence));
                w.append(events).map_err(|e| e.to_string())?;
                return Ok(Start::Reply(reply(&evidence)));
            }
            w.append(gate::proposed(&record.action, &ruling))
                .map_err(|e| e.to_string())?;
            record.proposed = w.read(|s| s.action(id).expect("recorded claim").proposed);
            pass.last = Some((id, crate::tools::Tool::EnvHttp));
            Ok::<_, String>(Start::Dispatch(Box::new((
                record,
                pending.expect("validated request"),
            ))))
        })
        .await?;
        match start {
            Start::Reply(reply) => Ok(reply),
            Start::Dispatch(claim) => {
                let (record, pending) = *claim;
                dispatch(ctx, record, pending).await
            }
        }
    }

    pub(crate) fn decide_environment_http(
        &self,
        ctx: &Arc<ProjectCtx>,
        w: &Writer<'_>,
        record: ActionRecord,
        decision: Decision,
    ) -> Result<(), Refused> {
        let op = operation(&record);
        let id = record.action.id;
        let key = (op.project, id);
        let passes = self.passes.lock().expect("desk lock");
        let mut held = self
            .environment_calls
            .lock()
            .expect("environment HTTP lock");
        if decision == Decision::Denied {
            let mut evidence = result(
                &record,
                w.clock().now(),
                HttpStatus::Refused,
                Some("the builder denied this operation".into()),
                None,
            );
            evidence.approval = Some(decision);
            w.append(vec![
                (
                    Actor::Builder,
                    ProjectEvent::Action {
                        action: id,
                        event: ActionEvent::Denied,
                    },
                ),
                evidence_event(op, &evidence),
                deliver(
                    w.clock(),
                    op.actor,
                    x100_gate::tell_agent(id, decision, Some(reply(&evidence))),
                ),
            ])?;
            held.remove(&key);
            return Ok(());
        }
        let failure = w
            .read(|s| authority(s, op, w.clock().now()))
            .err()
            .or_else(|| {
                let pass = passes
                    .get(&op.run)
                    .filter(|pass| !pass.closed && pass.ctx.id == op.project);
                match (pass, held.get(&key)) {
                    (Some(pass), Some(pending))
                        if fingerprint(op, id, &pass.token, &pending.call) == op.fingerprint =>
                    {
                        (!pending.credential_available(op.project))
                            .then(|| "the environment credential is unavailable".into())
                    }
                    _ => {
                        Some("the immutable request or its run grant is no longer available".into())
                    }
                }
            });
        let mut once = x100_gate::AllowedOnce::new();
        once.grant(&record.action, Some(op.task));
        let task = w.read(|s| s.driver(op.run).and_then(|r| r.task));
        let failure = failure.or_else(|| {
            (once.take(op.actor, task, &record.action.request) != Some(id))
                .then(|| "the approval is for a different task".into())
        });
        if let Some(why) = failure {
            refuse_held(w, &record, why.clone())?;
            held.remove(&key);
            return Err(Refused::WrongState(why));
        }

        w.append(vec![(
            Actor::Builder,
            ProjectEvent::Action {
                action: id,
                event: ActionEvent::Approved,
            },
        )])?;
        let claimed = w.read(|s| s.action(id).expect("recorded claim").clone());
        let pending = held.remove(&key).expect("checked pending operation");
        let ctx = Arc::clone(ctx);
        tokio::spawn(async move {
            if dispatch(ctx, claimed, pending).await.is_err() {
                eprintln!("x100: environment operation {id} could not record its outcome");
            }
        });
        Ok(())
    }
}

fn operation(record: &ActionRecord) -> &HttpOperation {
    let Request::EnvironmentHttp(op) = &record.action.request else {
        unreachable!("environment HTTP action")
    };
    op
}

fn action_event(action: ActionId, event: ActionEvent) -> (Actor, ProjectEvent) {
    (Actor::Daemon, ProjectEvent::Action { action, event })
}

fn authority(state: &ProjectState, op: &HttpOperation, now: Timestamp) -> Result<(), String> {
    state.check_environment_http(op, now)?;
    if !op.read {
        for other in state.actions() {
            if !matches!(&other.action.request, Request::EnvironmentHttp(prior) if prior.environment == op.environment && !prior.read)
            {
                continue;
            }
            if matches!(other.state, ActionState::Allowed | ActionState::Approved) {
                return Err("another write is dispatching to this environment".into());
            }
            if state
                .http_evidence(other.action.id)
                .is_some_and(|e| e.status == HttpStatus::Unknown)
                && !state.http_reconciled(other.action.id)
            {
                return Err(
                    "an earlier write has unknown outcome and needs builder reconciliation".into(),
                );
            }
        }
    }
    Ok(())
}

fn fingerprint(op: &HttpOperation, id: ActionId, grant: &str, call: &DaemonCall) -> String {
    let scope = call.environment.as_ref().expect("environment request");
    let mut binding = op.clone();
    binding.fingerprint.clear();
    let bytes = serde_json::to_vec(&(
        binding,
        id,
        call.authority(),
        call.path.as_str(),
        &call.headers,
        &call.body,
        scope.address,
        call.credential,
        &scope.auth_header_template,
    ))
    .expect("operation binding serializes");
    let mut mac =
        Hmac::<Sha256>::new_from_slice(grant.as_bytes()).expect("HMAC accepts the grant key");
    mac.update(&bytes);
    format!("{:x}", mac.finalize().into_bytes())
}

fn progress(id: ActionId, status: &str) -> String {
    json!({ "operation_id": id, "status": status }).to_string()
}

fn existing(
    state: &ProjectState,
    id: ActionId,
    actor: x100_core::id::AgentId,
    task: x100_core::id::TaskId,
) -> Result<Option<String>, String> {
    let Some(record) = state.action(id) else {
        if state.evidence(HttpEvidence::id(id)).is_some() {
            return Err("this operation id is unavailable".into());
        }
        return Ok(None);
    };
    let Request::EnvironmentHttp(op) = &record.action.request else {
        return Err("this operation id is unavailable".into());
    };
    if op.actor != actor || op.task != task {
        return Err("this operation id is unavailable".into());
    }
    let answer = match state.http_evidence(id) {
        Some(e) => reply(e),
        None if record.state == ActionState::Held => progress(id, "held"),
        None => progress(id, "dispatching"),
    };
    Ok(Some(answer))
}

fn reply(evidence: &HttpEvidence) -> String {
    // The evidence also serves the builder's approval view. The tool reply only needs the outcome.
    json!({
        "operation_id": evidence.operation_id, "status": evidence.status,
        "detail": evidence.detail, "output": evidence.output,
    })
    .to_string()
}

fn evidence_event(op: &HttpOperation, evidence: &HttpEvidence) -> (Actor, ProjectEvent) {
    (
        Actor::Daemon,
        ProjectEvent::EvidenceRecorded(EvidenceItem {
            id: HttpEvidence::id(evidence.operation_id),
            task: op.task,
            comment: None,
            captured_on: op.environment,
            by: Party::Agent(op.actor),
            kind: EvidenceKind::EnvironmentHttp(Box::new(evidence.clone())),
            file: None,
            summary: "Environment HTTP operation".into(),
        }),
    )
}

fn result(
    record: &ActionRecord,
    at: Timestamp,
    status: HttpStatus,
    detail: Option<String>,
    dispatched: Option<Timestamp>,
) -> HttpEvidence {
    let op = operation(record);
    HttpEvidence {
        operation_id: record.action.id,
        environment: op.environment,
        purpose: op.purpose,
        executor: op.executor,
        request: op.request.clone(),
        held: matches!(record.state, ActionState::Held | ActionState::Approved),
        approval: (record.state == ActionState::Approved).then_some(Decision::Approved),
        credential_use: HttpCredentialUse::NotAttempted,
        opened: record.proposed,
        dispatched,
        finished: at,
        status,
        detail,
        output: None,
    }
}

async fn dispatch(
    ctx: Arc<ProjectCtx>,
    record: ActionRecord,
    pending: Pending,
) -> Result<String, String> {
    let reference = pending.call.credential;
    let host = pending.call.authority();
    let dispatched = ctx.clock.now();
    let called = pending.proxy.call(pending.call).await;
    let credential_use = called.environment_credential_use(reference);
    blocking(move || {
        let op = operation(&record);
        let w = ctx.writer();
        let (status, detail) = match called.answer {
            Ok((code, _)) if !op.read && (code == 408 || code >= 500) => (
                HttpStatus::Unknown,
                Some("the upstream response leaves the effect of the write unknown".into()),
            ),
            Ok(_) => (HttpStatus::Answered, None),
            Err(why) if called.attempted && !op.read => (HttpStatus::Unknown, Some(why)),
            Err(why) if called.attempted => (HttpStatus::Failed, Some(why)),
            Err(why) => (HttpStatus::Refused, Some(why)),
        };
        let mut evidence = result(&record, w.clock().now(), status, detail, Some(dispatched));
        evidence.credential_use = credential_use;
        evidence.output = called.output;
        let answer = reply(&evidence);
        let mut events = vec![
            gate::finished(record.action.id, evidence.detail.clone()),
            evidence_event(op, &evidence),
        ];
        if let (Some(reference), Some(outcome)) = (reference, called.used) {
            events.push((
                Actor::Daemon,
                ProjectEvent::CredentialUsed(CredentialUse {
                    credential: reference,
                    agent: op.actor,
                    driver: Some(op.run),
                    via: Via::Proxy { host },
                    outcome,
                }),
            ));
        }
        if record.state == ActionState::Approved {
            events.push(deliver(
                w.clock(),
                op.actor,
                InboxItem::Finished {
                    action: record.action.id,
                    result: answer.clone(),
                },
            ));
        }
        w.append(events).map_err(|e| e.to_string())?;
        Ok(answer)
    })
    .await
}

fn refuse_held(w: &Writer<'_>, record: &ActionRecord, why: String) -> Result<(), Refused> {
    w.append(refused_events(record, w.clock(), why))?;
    Ok(())
}

fn refused_events(record: &ActionRecord, clock: &dyn Clock, why: String) -> Events {
    let id = record.action.id;
    let op = operation(record);
    let evidence = result(
        record,
        clock.now(),
        HttpStatus::Refused,
        Some(why.clone()),
        None,
    );
    vec![
        action_event(id, ActionEvent::Refused { error: why }),
        evidence_event(op, &evidence),
        deliver(
            clock,
            op.actor,
            InboxItem::Finished {
                action: id,
                result: reply(&evidence),
            },
        ),
    ]
}

pub(crate) fn recover(state: &ProjectState, clock: &dyn Clock) -> Events {
    let mut events = Vec::new();
    for record in state.actions() {
        let Request::EnvironmentHttp(op) = &record.action.request else {
            continue;
        };
        let id = record.action.id;
        match record.state {
            ActionState::Held => events.extend(refused_events(
                record,
                clock,
                "the daemon restarted and the run grant ended".into(),
            )),
            ActionState::Allowed | ActionState::Approved => {
                let (status, why) = if op.read {
                    (HttpStatus::Failed, "the daemon restarted during the read")
                } else {
                    (
                        HttpStatus::Unknown,
                        "the daemon restarted during dispatch. Reconcile the write before retrying.",
                    )
                };
                let mut evidence = result(
                    record,
                    clock.now(),
                    status,
                    Some(why.into()),
                    Some(record.decided.unwrap_or(record.proposed)),
                );
                evidence.credential_use = HttpCredentialUse::Unknown;
                events.push(gate::finished(id, evidence.detail.clone()));
                events.push(evidence_event(op, &evidence));
                events.push(deliver(
                    clock,
                    op.actor,
                    InboxItem::Finished {
                        action: id,
                        result: reply(&evidence),
                    },
                ));
            }
            _ => {}
        }
    }
    events
}

#[cfg(test)]
mod tests {
    use super::*;
    use x100_core::environment::http::{HttpCapability, HttpMethod};
    use x100_core::id::EnvironmentId;
    use x100_core::settings::DaemonSettings;
    use x100_core::time::FakeClock;
    use x100_vault::{NoKeychain, ProxyConfig, Redactor, Scheme, Vault};

    #[test]
    fn pending_http_is_bounded_by_project_and_prunes_stale_approvals() {
        let tmp = tempfile::tempdir().unwrap();
        let fern = x100_core::testing::fernleaf();
        let fake = FakeClock::new(fern.log[0].at);
        let clock: Arc<dyn Clock> = Arc::new(fake.clone());
        let store = x100_store::ProjectStore::open(tmp.path(), Arc::clone(&clock)).unwrap();
        for e in fern.log {
            let api_in_progress = matches!(&e.event, ProjectEvent::Task { task, event: x100_core::task::TaskEvent::ProgressNoted(_) } if *task == fern.api);
            fake.set(e.at).unwrap();
            store.log.append(e.by, e.event).unwrap();
            if api_in_progress {
                break;
            }
        }
        let project = ProjectId::from_u128(1);
        let other = ProjectId::from_u128(2);
        let jobs = x100_jobs::Scheduler::new(store.log.clone(), Arc::clone(&clock));
        let ctx = ProjectCtx::new(
            project,
            store,
            tmp.path().to_path_buf(),
            clock,
            Arc::new(x100_core::dice::SeededDice::new(7)),
            Arc::new(DaemonSettings::default),
            jobs,
        );
        let desk = Desk::new(Arc::new(DaemonSettings::default), Redactor::for_values(&[]));
        let vault = Vault::open(&tmp.path().join("vault"), &NoKeychain).unwrap();
        let authority = vault.authority().unwrap();
        let (proxy, _reports) = Proxy::new(vault, authority, ProxyConfig::default()).unwrap();
        let pending = || Pending {
            proxy: proxy.clone(),
            call: DaemonCall {
                method: HttpMethod::Post,
                scheme: Scheme::Https,
                host: "example.test".into(),
                port: None,
                path: "/test".into(),
                credential: None,
                headers: vec![],
                body: vec![],
                timeout: Duration::from_secs(1),
                environment: None,
            },
        };
        let w = ctx.writer();
        let environment = EnvironmentId::local();
        w.append(vec![(
            Actor::Builder,
            ProjectEvent::EnvironmentHttpConfigured {
                environment,
                capability: Some(Box::new(HttpCapability {
                    base_url: "https://example.test".into(),
                    ..Default::default()
                })),
            },
        )])
        .unwrap();
        let input = HttpInput {
            environment,
            method: HttpMethod::Post,
            path: "/test".into(),
            headers: Default::default(),
            query: Default::default(),
            body: None,
            operation_id: None,
        };
        let binding = w
            .read(|s| {
                let run = s.acting_driver_for(fern.backend, Some(fern.api)).unwrap();
                Binding::of(&ctx, s, run, &input)
            })
            .unwrap();
        assert!(binding.live);
        w.read(|s| {
            assert!(
                s.check_environment_http(&binding.operation, fake.now())
                    .is_ok()
            )
        });
        let mut held = desk.environment_calls.lock().unwrap();
        for n in 1..=PENDING_PER_PROJECT {
            held.insert((other, ActionId::from_u128(n as u128)), pending());
        }
        assert!(!has_room(&held, other));
        assert!(has_room(&held, project));
        drop(held);

        let expiry = ActionId::from_u128(1);
        let revision = ActionId::from_u128(2);
        let task = ActionId::from_u128(3);
        let live = ActionId::from_u128(4);
        for id in [expiry, revision, task, live] {
            let mut op = binding.operation.clone();
            match id {
                id if id == expiry => op.expires = fake.now(),
                id if id == revision => op.revision = Some(x100_core::event::Seq(1)),
                id if id == task => op.task = fern.landing,
                _ => {}
            }
            let action = Action {
                id,
                agent: op.actor,
                request: Request::EnvironmentHttp(Box::new(op)),
            };
            let rating = w.read(|s| gate::rule(s, &action)).classification().clone();
            w.append(gate::proposed(&action, &x100_gate::Ruling::Hold(rating)))
                .unwrap();
            desk.environment_calls
                .lock()
                .unwrap()
                .insert((project, id), pending());
        }
        desk.prune_environment_calls(project, &w).unwrap();
        let held = desk.environment_calls.lock().unwrap();
        assert!(held.contains_key(&(project, live)));
        assert!(!has_room(&held, other));
        for (id, reason) in [
            (expiry, "expired"),
            (revision, "capability changed"),
            (task, "task or run grant ended"),
        ] {
            assert!(!held.contains_key(&(project, id)));
            w.read(|s| {
                let ev = s.http_evidence(id).unwrap();
                assert_eq!(ev.status, HttpStatus::Refused);
                assert!(ev.detail.as_ref().unwrap().contains(reason));
            });
        }
        drop(held);
        w.append(vec![(
            Actor::Builder,
            ProjectEvent::Task {
                task: binding.operation.task,
                event: x100_core::task::TaskEvent::Cancelled {
                    reason: "task ended".into(),
                },
            },
        )])
        .unwrap();
        desk.prune_environment_calls(project, &w).unwrap();
        assert!(
            !desk
                .environment_calls
                .lock()
                .unwrap()
                .contains_key(&(project, live))
        );
        w.read(|s| assert_eq!(s.http_evidence(live).unwrap().status, HttpStatus::Refused));
    }
}
