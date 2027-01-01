mod carry;
mod elsewhere;
pub(crate) mod environment;
pub(crate) mod hold;
pub(crate) mod remote;
#[cfg(test)]
mod tests;

use std::collections::{HashMap, VecDeque};
use std::net::SocketAddr;
use std::sync::{Arc, Mutex, OnceLock, Weak};

use tokio::sync::Notify;
use x100_core::action::{Action, Request};
use x100_core::fold::ProjectState;
use x100_core::id::{ActionId, AgentId, InboxItemId};
use x100_core::run::{self, Lease};
use x100_core::tool::ToolCall;
use x100_harness::ToolEndpoint;
use x100_harness::fake::{DaemonTools, Pending};
use x100_integrations::Integrations;
use x100_vault::Redactor;

use crate::connection;
use crate::ctx::{Events, ProjectCtx, Writer};
use crate::elsewhere::Computers;
use crate::sandbox::Sandboxes;
use crate::store::blocking;
use crate::tools::Tool;
use crate::{Settings, Shared};

use carry::{Done, Outcome, Using, carry_out, execute, plan};

const REFUSALS_KEPT: usize = 256;

struct Pass {
    token: String,
    ctx: Arc<ProjectCtx>,
    closed: bool,
    in_flight: u32,
    waits: u32,
    refused_steers: Vec<(u32, hold::Delivery)>,
    let_through: Vec<InboxItemId>,
    last: Option<(ActionId, Tool)>,
    idle: std::time::Duration,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusal {
    pub lease: Lease,
    pub tool: Option<String>,
    pub why: String,
}

pub struct Desk {
    passes: Mutex<HashMap<Lease, Pass>>,
    answered: Notify,
    closing: Notify,
    refusals: Mutex<VecDeque<Refusal>>,
    address: OnceLock<String>,
    settings: Settings,
    redactor: Redactor,
    sandboxes: OnceLock<Arc<Sandboxes>>,
    integrations: OnceLock<Arc<Integrations>>,
    shared: OnceLock<Weak<Shared>>,
    recorder: OnceLock<Arc<dyn x100_recorder::Record>>,
    computers: OnceLock<Arc<dyn Computers>>,
    environment_calls: Mutex<environment::PendingCalls>,
}

struct Ticket {
    desk: Arc<Desk>,
    waiting: bool,
    lease: Lease,
    ctx: Arc<ProjectCtx>,
}

impl Drop for Ticket {
    fn drop(&mut self) {
        if let Some(pass) = self
            .desk
            .passes
            .lock()
            .expect("desk lock")
            .get_mut(&self.lease)
        {
            pass.in_flight -= 1;
            pass.waits -= u32::from(self.waiting);
            if self.waiting
                && pass.waits == 0
                && !pass.closed
                && let Some(ctl) = self.ctx.ctl.get().and_then(|c| c.upgrade())
            {
                let _ = ctl.send(crate::project::Ctl::WaitReleased(self.lease));
            }
        }
        self.desk.answered.notify_waiters();
    }
}

impl Desk {
    pub fn new(settings: Settings, redactor: Redactor) -> Arc<Self> {
        Arc::new(Self {
            passes: Mutex::new(HashMap::new()),
            answered: Notify::new(),
            closing: Notify::new(),
            refusals: Mutex::new(VecDeque::new()),
            address: OnceLock::new(),
            settings,
            redactor,
            sandboxes: OnceLock::new(),
            integrations: OnceLock::new(),
            shared: OnceLock::new(),
            recorder: OnceLock::new(),
            computers: OnceLock::new(),
            environment_calls: Mutex::new(HashMap::new()),
        })
    }

    pub fn attach_integrations(&self, integrations: Arc<Integrations>) {
        let _ = self.integrations.set(integrations);
    }

    pub(crate) fn integrations(&self) -> Option<Arc<Integrations>> {
        self.integrations.get().cloned()
    }

    pub fn attach_recorder(&self, recorder: Arc<dyn x100_recorder::Record>) {
        let _ = self.recorder.set(recorder);
    }

    pub fn attach_computers(&self, computers: Arc<dyn Computers>) {
        let _ = self.computers.set(computers);
    }

    async fn using(&self, call: &ToolCall) -> Using {
        let settings = (self.settings)();
        let integrations = self.integrations.get().cloned();
        let homebox = crate::integrate::prefetch(integrations.as_deref(), call, &settings).await;
        Using {
            redactor: self.redactor.clone(),
            sandboxes: self.sandboxes.get().cloned(),
            integrations,
            settings,
            homebox,
            shared: self.shared.get().and_then(Weak::upgrade),
            recorder: self.recorder.get().cloned(),
            private: self
                .sandboxes
                .get()
                .map(|s| s.private().clone())
                .unwrap_or_default(),
            suppress_comment_wake: false,
            goes_to: None,
        }
    }

    pub(crate) fn listening_at(&self, base: String) {
        let _ = self.address.set(base);
    }

    pub(crate) fn attach(&self, sandboxes: Arc<Sandboxes>) {
        let _ = self.sandboxes.set(sandboxes);
    }

    pub(crate) fn attach_shared(&self, shared: Weak<Shared>) {
        let _ = self.shared.set(shared);
    }

    pub(crate) fn tools_addr(&self) -> Option<SocketAddr> {
        self.address
            .get()
            .and_then(|url| url.strip_prefix("http://"))
            .and_then(|a| a.parse().ok())
    }

    pub(crate) fn issue(&self, lease: Lease, ctx: Arc<ProjectCtx>) -> ToolEndpoint {
        let token = new_token();
        let url = self
            .address
            .get()
            .map(|base| format!("{base}/runs/{}/{}/mcp", lease.run, lease.generation))
            .unwrap_or_default();
        self.passes.lock().expect("desk lock").insert(
            lease,
            Pass {
                token: token.clone(),
                ctx,
                closed: false,
                in_flight: 0,
                waits: 0,
                refused_steers: Vec::new(),
                let_through: Vec::new(),
                last: None,
                idle: std::time::Duration::ZERO,
            },
        );
        ToolEndpoint { url, token }
    }

    pub fn refusals(&self) -> Vec<Refusal> {
        self.refusals
            .lock()
            .expect("desk lock")
            .iter()
            .cloned()
            .collect()
    }

    pub(crate) async fn listing(
        &self,
        lease: Lease,
        token: &str,
    ) -> Result<Vec<(Tool, serde_json::Value)>, String> {
        let ctx = self.project_of(lease, token)?;
        let fenced = blocking(move || {
            ctx.store.log.with_state(|s| {
                let agent = fence(s, lease)?;
                let lead = s.is_lead(agent);
                let specs = s.specs_on();
                let purpose = s
                    .lease(lease)
                    .map_or(x100_core::run::RunPurpose::Work, |d| d.run.purpose);
                let machines = s.environments().any(|e| e.machine().is_some());
                Ok(Tool::listed(purpose, lead)
                    .filter(|t| machines || !t.needs_a_machine())
                    .map(|t| (t, crate::tools::offered(t, specs)))
                    .collect())
            })
        })
        .await;
        fenced.map_err(|why| self.refuse(lease, None, why))
    }

    pub fn call(self: &Arc<Self>, lease: Lease, token: &str, call: ToolCall) -> Pending {
        let tool = Tool::of(&call);
        let admitted = self.admit(lease, token, tool);
        let desk = Arc::clone(self);
        let carried = tokio::spawn(async move {
            let ticket = admitted?;
            desk.carry(&ticket, call).await
        });
        Box::pin(async move {
            carried
                .await
                .unwrap_or_else(|e| Err(format!("the call was lost: {e}")))
        })
    }

    async fn carry(&self, ticket: &Ticket, call: ToolCall) -> Result<String, String> {
        let (ctx, lease) = (Arc::clone(&ticket.ctx), ticket.lease);
        let settled = matches!(call, ToolCall::Wait { .. } | ToolCall::Report { .. });
        self.caught_up(&ctx, lease, settled).await;
        blocking(move || ctx.commit(|s, _| (connection::prompt_accepted(s, lease), ())))
            .await
            .map_err(|e| format!("the log refused the start of {lease}'s first call: {e}"))?;
        let call = match call {
            ToolCall::EnvHttp(input) => return self.environment_http(ticket, *input).await,
            ToolCall::Environments {} => return self.environments(ticket).await,
            ToolCall::OtherAgents {} => return self.other_agents(ticket).await,
            ToolCall::RemoteRun(input) => return self.remote_run(ticket, *input).await,
            ToolCall::RemoteStatus { operation } => {
                return self.remote_status(ticket, operation).await;
            }
            ToolCall::RemoteStop { operation } => {
                return self.remote_stop(ticket, operation).await;
            }
            call => call,
        };
        let (lease, tool) = (ticket.lease, Tool::of(&call));
        let call = crate::redact::value(&self.redactor, &call)
            .ok_or("the call could not be cleared of credential values, so it is refused")?;
        let mut using = self.using(&call).await;
        using.goes_to = self.goes_to(ticket, &call).await;
        if let ToolCall::Comment {
            on, text, mentions, ..
        } = &call
            && mentions.is_empty()
            && !text.contains('@')
            && let Some(shared) = using.shared.as_ref()
        {
            let ctx = Arc::clone(&ticket.ctx);
            let author = blocking(move || ctx.store.log.with_state(|s| fence(s, lease).ok())).await;
            if let Some(author) = author {
                using.suppress_comment_wake = crate::triage::should_suppress_comment_wake(
                    shared,
                    &ticket.ctx,
                    author,
                    on,
                    text,
                )
                .await;
            }
        }
        if matches!(
            call,
            ToolCall::Report {
                outcome: x100_core::tool::AgentOutcome::Completed,
                ..
            }
        ) {
            let ctx = Arc::clone(&ticket.ctx);
            let is_lead = blocking(move || {
                ctx.store.log.with_state(|s| {
                    let agent = fence(s, lease).ok()?;
                    Some(s.is_lead(agent))
                })
            })
            .await
            .unwrap_or(false);
            if is_lead {
                crate::integrate::maybe_auto_pull(
                    &ticket.ctx,
                    using.integrations.as_deref(),
                    &using.settings,
                )
                .await;
            }
        }
        if matches!(
            call,
            ToolCall::Review {
                verdict: x100_core::task::Verdict::Accept,
                ..
            }
        ) {
            crate::integrate::maybe_auto_pull(
                &ticket.ctx,
                using.integrations.as_deref(),
                &using.settings,
            )
            .await;
        }
        let call = filled(&ticket.ctx, &using, call).await;
        let is_wait = matches!(call, ToolCall::Wait { .. });
        let holds = self.holds(using.shared.as_ref(), &ticket.ctx, lease);
        let recorder = using.recorder.clone();
        let integrations = using.integrations.clone();
        let settings = using.settings.clone();
        let shared = using.shared.clone();
        let ctx = Arc::clone(&ticket.ctx);
        let (action, done) = blocking(move || carry_out(&ctx, &using, lease, call)).await;
        if let Some(action) = action
            && let Some(pass) = self.passes.lock().expect("desk lock").get_mut(&lease)
        {
            pass.last = Some((action, tool));
        }
        match done {
            Err(Outcome::Fenced(why)) => Err(self.refuse(lease, Some(tool), why)),
            Err(Outcome::Refused(why)) => Err(why),
            Ok(Done::Reply(reply)) if is_wait => {
                self.caught_up(&ticket.ctx, lease, true).await;
                if !holds {
                    return Ok(reply);
                }
                if hold::answers_now(&reply) {
                    return Ok(self.steer(ticket, reply).await);
                }
                Ok(self.hold(ticket, reply).await)
            }
            Ok(Done::Reply(reply)) if holds => Ok(self.steer(ticket, reply).await),
            Ok(Done::Reply(reply)) => Ok(reply),
            Ok(Done::Recording(pending)) => {
                crate::evidence::finish(Arc::clone(&ticket.ctx), recorder, pending).await
            }
            Ok(Done::RemoteRepo(pending)) => {
                crate::integrate::finish_remote_repo(
                    Arc::clone(&ticket.ctx),
                    integrations,
                    settings,
                    pending,
                )
                .await
            }
            Ok(Done::UpsertHomebox(pending)) => {
                crate::integrate::finish_upsert_homebox(
                    Arc::clone(&ticket.ctx),
                    integrations,
                    settings,
                    pending,
                )
                .await
            }
            Ok(Done::ClassifyBatch(pending)) => {
                crate::triage::finish_classify_batch(Arc::clone(&ticket.ctx), shared, pending).await
            }
            Ok(Done::Outside(pending)) => {
                let computers = self.computers.get().cloned();
                elsewhere::finish(Arc::clone(&ticket.ctx), shared, computers, pending).await
            }
        }
    }

    fn admit(self: &Arc<Self>, lease: Lease, token: &str, tool: Tool) -> Result<Ticket, String> {
        let mut passes = self.passes.lock().expect("desk lock");
        let Some(pass) = passes.get_mut(&lease).filter(|p| same(&p.token, token)) else {
            drop(passes);
            let why = format!("this token was not given to {lease}: the call is refused");
            return Err(self.refuse(lease, Some(tool), why));
        };
        if pass.closed {
            let ctx = Arc::clone(&pass.ctx);
            drop(passes);
            let fenced = ctx
                .store
                .log
                .with_state(|s| run::admit(s.live_lease_of(lease.run), lease).err());
            let why = match fenced {
                Some(f) => format!("{f}: its calls are refused"),
                None => format!("{lease} has stopped acting for its agent: its calls are refused"),
            };
            return Err(self.refuse(lease, Some(tool), why));
        }
        pass.in_flight += 1;
        let waiting = tool == Tool::Wait;
        pass.waits += u32::from(waiting);
        Ok(Ticket {
            waiting,
            desk: Arc::clone(self),
            lease,
            ctx: Arc::clone(&pass.ctx),
        })
    }

    pub(crate) async fn image(
        &self,
        lease: Lease,
        token: &str,
        file: x100_core::id::FileId,
    ) -> Option<(String, Vec<u8>)> {
        let ctx = self.project_of(lease, token).ok()?;
        blocking(move || {
            let f = ctx
                .store
                .log
                .with_state(|s| s.file(file).map(|f| f.file.clone()))?;
            if !crate::tools::read_as_image(&f) || crate::tools::unreadable(&f).is_some() {
                return None;
            }
            let bytes = ctx.store.files.read(&f.hash).ok()?;
            Some((f.media_type, bytes))
        })
        .await
    }

    fn project_of(&self, lease: Lease, token: &str) -> Result<Arc<ProjectCtx>, String> {
        let found = self
            .passes
            .lock()
            .expect("desk lock")
            .get(&lease)
            .filter(|p| same(&p.token, token))
            .map(|p| Arc::clone(&p.ctx));
        found.ok_or_else(|| {
            let why = format!("this token was not given to {lease}: the call is refused");
            self.refuse(lease, None, why)
        })
    }

    async fn caught_up(&self, ctx: &ProjectCtx, lease: Lease, settled: bool) {
        tokio::select! {
            () = ctx.caught_up(lease, settled) => {}
            () = self.until_closed(lease) => {}
        }
    }

    async fn until_closed(&self, lease: Lease) {
        loop {
            let closing = self.closing.notified();
            tokio::pin!(closing);
            closing.as_mut().enable();
            if self.closed(lease) {
                return;
            }
            closing.await;
        }
    }

    pub(crate) async fn close(&self, lease: Lease) -> Option<(ActionId, Tool)> {
        loop {
            let answered = self.answered.notified();
            tokio::pin!(answered);
            answered.as_mut().enable();
            let ready = {
                let mut passes = self.passes.lock().expect("desk lock");
                let pass = passes.get_mut(&lease)?;
                pass.closed = true;
                pass.refused_steers.clear();
                (pass.in_flight == 0).then(|| (Arc::clone(&pass.ctx), pass.last))
            };
            self.closing.notify_waiters();
            if let Some((ctx, last)) = ready {
                if !self
                    .environment_calls
                    .lock()
                    .expect("environment HTTP lock")
                    .is_empty()
                {
                    self.discard_environment_calls(ctx, lease).await;
                }
                return last;
            }
            answered.await;
        }
    }

    pub(crate) fn approved(
        &self,
        ctx: &Arc<ProjectCtx>,
        w: &Writer,
        action: &Action,
        head: Events,
    ) -> Result<String, String> {
        let Request::Tool { call, .. } = &action.request else {
            unreachable!("only a tool call is approved here")
        };
        let using = tokio::runtime::Handle::current().block_on(self.using(call));
        let recorder = using.recorder.clone();
        let integrations = using.integrations.clone();
        let settings = using.settings.clone();
        let shared = using.shared.clone();
        let planned = plan(ctx, w, &using, action);
        match execute(ctx, w, &using, action, head, planned, true) {
            Ok(Done::Reply(reply)) => Ok(reply),
            Ok(Done::Recording(pending)) => {
                tokio::spawn(crate::evidence::finish(Arc::clone(ctx), recorder, pending));
                Ok(crate::evidence::UNDER_WAY.into())
            }
            Ok(Done::RemoteRepo(pending)) => {
                tokio::spawn(crate::integrate::finish_remote_repo(
                    Arc::clone(ctx),
                    integrations,
                    settings,
                    pending,
                ));
                Ok("Enabling the remote repository is under way.".into())
            }
            Ok(Done::UpsertHomebox(pending)) => {
                tokio::spawn(crate::integrate::finish_upsert_homebox(
                    Arc::clone(ctx),
                    integrations,
                    settings,
                    pending,
                ));
                Ok("Upserting the project in Homebox is under way.".into())
            }
            Ok(Done::ClassifyBatch(pending)) => {
                tokio::spawn(crate::triage::finish_classify_batch(
                    Arc::clone(ctx),
                    shared,
                    pending,
                ));
                Ok("Batch classification is under way.".into())
            }
            Ok(Done::Outside(pending)) => {
                let computers = self.computers.get().cloned();
                tokio::spawn(elsewhere::finish(
                    Arc::clone(ctx),
                    shared,
                    computers,
                    pending,
                ));
                Ok("The message is being sent.".into())
            }
            Err(Outcome::Fenced(why) | Outcome::Refused(why)) => Err(why),
        }
    }

    fn refuse(&self, lease: Lease, tool: Option<Tool>, why: String) -> String {
        let what = tool.map_or("a listing of the tools", Tool::name);
        eprintln!("x100: refused {what} from {lease}: {why}");
        let mut kept = self.refusals.lock().expect("desk lock");
        if kept.len() == REFUSALS_KEPT {
            kept.pop_front();
        }
        kept.push_back(Refusal {
            lease,
            tool: tool.map(|t| t.name().to_owned()),
            why: why.clone(),
        });
        why
    }
}

impl DaemonTools for Desk {
    fn call(
        self: Arc<Self>,
        lease: Lease,
        endpoint: Option<ToolEndpoint>,
        call: ToolCall,
    ) -> Pending {
        let token = endpoint.map(|e| e.token).unwrap_or_default();
        Desk::call(&self, lease, &token, call)
    }
}

async fn filled(ctx: &Arc<ProjectCtx>, using: &Using, call: ToolCall) -> ToolCall {
    let ToolCall::RequestAccess {
        path,
        access,
        reason,
        ..
    } = call
    else {
        return call;
    };
    let private = using.private.clone();
    let ctx = Arc::clone(ctx);
    let written = path.clone();
    let found = blocking(move || {
        let private = ctx.store.log.with_state(|s| private.with_project(s));
        crate::access::look(&written, &private).ok()
    })
    .await;
    ToolCall::RequestAccess {
        path,
        access,
        reason,
        found,
    }
}

fn fence(state: &ProjectState, lease: Lease) -> Result<AgentId, String> {
    let record = state
        .lease(lease)
        .ok_or_else(|| format!("{lease} is not in its project's log"))?;
    let agent = record.run.agent;
    run::admit(state.live_lease_of(lease.run), lease)
        .map_err(|f| format!("{f}: its calls are refused"))?;
    if state.stop_holding(agent).is_some() {
        return Err(format!(
            "the builder stopped {agent}'s work, so {lease}'s calls are refused"
        ));
    }
    let acting = state.acting_leases(agent);
    if acting.contains(&lease) {
        Ok(agent)
    } else if let Some(d) = acting.first() {
        Err(format!(
            "{lease} no longer acts for {agent}: {d} does, and its calls are refused"
        ))
    } else {
        Err(format!("{lease} does not act for {agent}"))
    }
}

fn noted(w: &Writer<'_>, lease: Lease, call: ToolCall) -> Result<(), String> {
    let action = Action {
        id: crate::new_id(w.clock(), ActionId::new),
        agent: w.read(|s| fence(s, lease))?,
        request: Request::Tool { lease, call },
    };
    let rated = w
        .read(|s| crate::gate::rule(s, &action))
        .classification()
        .clone();
    let mut events = crate::gate::proposed(&action, &x100_gate::Ruling::Allow(rated));
    events.push(crate::gate::finished(action.id, None));
    w.append(events).map(drop).map_err(|e| e.to_string())
}

fn new_token() -> String {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).expect("the system's random number generator");
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn same(a: &str, b: &str) -> bool {
    a.len() == b.len()
        && a.bytes()
            .zip(b.bytes())
            .fold(0, |acc, (x, y)| acc | (x ^ y))
            == 0
}
