use std::sync::atomic::Ordering;
use std::sync::{Arc, Weak};
use std::time::Duration;

use serde_json::json;
use x100_core::action::{Action, ActionEvent, ActionState, Classification, Request};
use x100_core::environment::remote::{RemoteInput, RemoteOperation, directory_within};
use x100_core::event::ProjectEvent;
use x100_core::fold::{ActionRecord, DaemonState, ProjectState};
use x100_core::id::ActionId;
use x100_core::inbox::InboxItem;
use x100_core::machine::is_machine_name;
use x100_core::party::Actor;
use x100_core::run::Lease;
use x100_core::time::Clock;
use x100_core::tool::ToolCall;
use x100_gate::{Asked, Pending, Ruling, Verdict};

use super::{Desk, Ticket, fence, noted};
use crate::ctx::{Events, ProjectCtx, Writer};
use crate::remote::{self, Running, Told};
use crate::settle::deliver;
use crate::store::blocking;
use crate::tools::Tool;
use crate::{Refused, Shared, gate, new_id, oneoff};

const AT_ONCE: usize = 16;
const SETTLES_WITHIN: Duration = Duration::from_secs(3);
const STOPS_WITHIN: Duration = Duration::from_secs(20);
const LISTED: usize = 10;
const LISTED_OUTPUT: usize = 2 * 1024;

type Rated = (Classification, Events);

enum Claimed {
    Unrated(Box<Pending>),
    Held(String),
    Started(Arc<Running>),
}

impl Desk {
    fn shared(&self) -> Result<Arc<Shared>, String> {
        self.shared
            .get()
            .and_then(Weak::upgrade)
            .ok_or_else(|| "commands on other machines are unavailable".into())
    }

    pub(super) async fn remote_run(
        &self,
        ticket: &Ticket,
        input: RemoteInput,
    ) -> Result<String, String> {
        let shared = self.shared()?;
        let clean = crate::redact::value(&self.redactor, &input)
            .ok_or("the call could not be cleared of credential values, so it is refused")?;
        let proposed = if clean == input {
            let (shared, ctx) = (Arc::clone(&shared), Arc::clone(&ticket.ctx));
            let lease = ticket.lease;
            blocking(move || propose(&shared, &ctx, lease, &input)).await
        } else {
            Err("a command for another machine may not carry a credential value".into())
        };
        let action = match proposed {
            Ok(proposed) => proposed,
            Err(why) => return Err(self.unbound(ticket, clean, why).await),
        };
        let (id, background) = (action.id, operation(&action).is_background());
        let mut rated = None;
        loop {
            match self.claim(&shared, ticket, &action, rated.take()).await? {
                Claimed::Unrated(pending) => {
                    rated = Some(rate(&shared, &ticket.ctx, *pending, ticket.lease).await);
                }
                Claimed::Held(reply) => return Ok(reply),
                Claimed::Started(running) => {
                    let most = match background {
                        true => SETTLES_WITHIN,
                        false => shared.wait_hold,
                    };
                    return Ok(self.hear(ticket, id, &running, most).await);
                }
            }
        }
    }

    async fn unbound(&self, ticket: &Ticket, input: RemoteInput, why: String) -> String {
        let (ctx, lease) = (Arc::clone(&ticket.ctx), ticket.lease);
        let why = self.redactor.redact_str(&why);
        let said = why.clone();
        let recorded = blocking(move || {
            let w = ctx.writer();
            let call = ToolCall::RemoteRun(Box::new(input));
            let action = Action {
                id: new_id(w.clock(), ActionId::new),
                agent: w.read(|s| fence(s, lease))?,
                request: Request::Tool { lease, call },
            };
            let rated = w.read(|s| gate::rule(s, &action)).classification().clone();
            let mut events = vec![gate::proposal(&action)];
            events.extend(turned_down(action.id, rated, &said));
            w.append(events).map(drop).map_err(|e| e.to_string())
        })
        .await;
        recorded.err().unwrap_or(why)
    }

    async fn claim(
        &self,
        shared: &Arc<Shared>,
        ticket: &Ticket,
        action: &Action,
        rated: Option<Rated>,
    ) -> Result<Claimed, String> {
        let _changing = shared.machines.changing.lock().await;
        let (shared, ctx) = (Arc::clone(shared), Arc::clone(&ticket.ctx));
        let (desk, lease, action) = (Arc::clone(&ticket.desk), ticket.lease, action.clone());
        blocking(move || {
            let (id, op) = (action.id, operation(&action));
            let w = ctx.writer();
            let (ruling, mut events) = match rated {
                Some((rated, spent)) => (w.read(|s| Ruling::now(s, rated)), spent),
                None => match w.read(|s| x100_gate::assess(s, &action, None)) {
                    Verdict::Ruled(ruling) => (ruling, Vec::new()),
                    Verdict::Ask(pending) => return Ok(Claimed::Unrated(Box::new(pending))),
                },
            };
            let mut passes = desk.passes.lock().expect("desk lock");
            let pass = passes.get_mut(&lease).filter(|p| !p.closed);
            let may = match &pass {
                None => Err("the connection that asked for it ended"),
                Some(_) => may_start(&shared, &w, op),
            };
            if let Err(why) = may {
                events.extend(turned_down(id, ruling.classification().clone(), why));
                w.append(events).map_err(|e| e.to_string())?;
                return Err(format!("the command was not run: {why}"));
            }
            events.extend(gate::ruled(id, &ruling));
            let recorded = w.append(events).map_err(|e| e.to_string())?;
            if let Some(pass) = pass {
                pass.last = Some((id, Tool::RemoteRun));
            }
            if ruling.is_held() {
                let why = &ruling.classification().why;
                let words = gate::held_words(id, why, gate::on_approve(&action.request));
                let reply = json!({ "held": id, "message": words });
                return Ok(Claimed::Held(reply.to_string()));
            }
            let running = remote::start(
                &shared,
                &ctx,
                (id, op),
                Told::ByItsCall,
                recorded.first().map(|e| e.seq),
            );
            Ok(Claimed::Started(running))
        })
        .await
    }

    async fn hear(
        &self,
        ticket: &Ticket,
        id: ActionId,
        running: &Running,
        most: Duration,
    ) -> String {
        tokio::select! {
            reply = running.reply() => return reply,
            () = tokio::time::sleep(most) => {}
            () = self.until_closed(ticket.lease) => {}
        }
        if !running.leaves_to_inbox() {
            return running.reply().await;
        }
        let reply = json!({
            "operation_id": id,
            "status": "running",
            "message": "It still runs. How it ends reaches your inbox. `remote_status` shows it \
                        and `remote_stop` ends it.",
            "output": running.shown_at_most(LISTED_OUTPUT),
        });
        self.redactor.remask(&reply.to_string())
    }

    pub(super) async fn remote_status(
        &self,
        ticket: &Ticket,
        asked: Option<ActionId>,
    ) -> Result<String, String> {
        let shared = self.shared()?;
        let (ctx, lease) = (Arc::clone(&ticket.ctx), ticket.lease);
        let runs = blocking(move || {
            let w = ctx.writer();
            let mine = w.read(|s| mine(s, lease, asked))?;
            noted(&w, lease, ToolCall::RemoteStatus { operation: asked })?;
            drop(w);
            let most = match asked {
                Some(_) => remote::REPLY_KEPT,
                None => LISTED_OUTPUT,
            };
            let shown = mine.iter().map(|r| described(&shared, &ctx, r, most));
            Ok::<_, String>(shown.collect::<Vec<_>>())
        })
        .await?;
        let reply = json!({ "operations": runs });
        Ok(self.redactor.remask(&reply.to_string()))
    }

    pub(super) async fn remote_stop(
        &self,
        ticket: &Ticket,
        id: ActionId,
    ) -> Result<String, String> {
        let shared = self.shared()?;
        let (ctx, lease) = (Arc::clone(&ticket.ctx), ticket.lease);
        let held = blocking(move || {
            let w = ctx.writer();
            let mine = w.read(|s| mine(s, lease, Some(id)))?;
            noted(&w, lease, ToolCall::RemoteStop { operation: id })?;
            Ok::<_, String>(mine.iter().any(|r| r.state == ActionState::Held))
        })
        .await?;
        if held {
            return Err("it waits for the builder's decision, so nothing runs yet".into());
        }
        let Some(running) = shared.machines.runs.get(ticket.ctx.id, id) else {
            return self.remote_status(ticket, Some(id)).await;
        };
        running.answers_its_call();
        running.stop("the agent stopped it");
        Ok(self.hear(ticket, id, &running, STOPS_WITHIN).await)
    }

    pub(crate) fn approve_remote(
        &self,
        shared: &Arc<Shared>,
        ctx: &Arc<ProjectCtx>,
        w: &Writer<'_>,
        record: &ActionRecord,
    ) -> Result<(), Refused> {
        let (id, op) = (record.action.id, operation(&record.action));
        let waits = w.read(|s| {
            s.is_paused()
                || s.stop_covering(op.task).is_some()
                || s.stop_holding(op.actor).is_some()
        });
        if waits || shared.draining.load(Ordering::SeqCst) {
            return Err(Refused::WrongState(
                "nothing is started while the work is paused or stopped, so resume it first".into(),
            ));
        }
        let passes = self.passes.lock().expect("desk lock");
        let open = passes
            .get(&op.lease)
            .is_some_and(|p| !p.closed && p.ctx.id == op.project);
        let may = match open {
            true => may_start(shared, w, op),
            false => Err("the connection that asked for it ended"),
        };
        if let Err(why) = may {
            w.append(w.read(|s| dropped(s, w.clock(), record, why)))?;
            return Err(Refused::WrongState(format!(
                "it was not run, and the agent was told to ask again if it is still needed: {why}"
            )));
        }
        let event = ActionEvent::Approved;
        let recorded = w.append(vec![(
            Actor::Builder,
            ProjectEvent::Action { action: id, event },
        )])?;
        let approved = recorded.first().map(|e| e.seq);
        remote::start(shared, ctx, (id, op), Told::ByInbox, approved);
        Ok(())
    }
}

pub(crate) fn drop_stale(shared: &Shared, ctx: &ProjectCtx) -> x100_store::Result<()> {
    let w = ctx.writer();
    let daemon = shared.daemon.state();
    let events = w.read(|s| {
        s.remote_runs()
            .filter(|(record, _)| record.state == ActionState::Held)
            .filter_map(|(record, op)| {
                let changed = daemon
                    .may_run_remotely(op)
                    .and_then(|()| s.still_grants(op));
                Some(dropped(s, w.clock(), record, changed.err()?))
            })
            .flatten()
            .collect()
    });
    w.append(events).map(drop)
}

pub(crate) fn recover(state: &ProjectState, clock: &dyn Clock) -> Events {
    let why = "the daemon restarted before it was let through";
    state
        .remote_runs()
        .flat_map(|(record, _)| match record.state {
            ActionState::Proposed => {
                let rated = gate::rule(state, &record.action).classification().clone();
                turned_down(record.action.id, rated, why)
            }
            ActionState::Classified => vec![refused(record.action.id, why)],
            ActionState::Held => dropped(state, clock, record, why),
            _ => Vec::new(),
        })
        .collect()
}

fn operation(action: &Action) -> &RemoteOperation {
    let Request::Remote(op) = &action.request else {
        unreachable!("a command for another machine")
    };
    op
}

fn refused(action: ActionId, why: &str) -> (Actor, ProjectEvent) {
    let event = ActionEvent::Refused { error: why.into() };
    (Actor::Daemon, ProjectEvent::Action { action, event })
}

fn turned_down(action: ActionId, rated: Classification, why: &str) -> Events {
    let event = ActionEvent::Classified(rated);
    vec![
        (Actor::Daemon, ProjectEvent::Action { action, event }),
        refused(action, why),
    ]
}

fn dropped(state: &ProjectState, clock: &dyn Clock, record: &ActionRecord, why: &str) -> Events {
    let (action, op) = (record.action.id, operation(&record.action));
    let mut events = vec![refused(action, why)];
    if state.works_on(op.actor, op.task) {
        let result = format!(
            "The command you asked for in {} was not run: {why}. Ask again if it is still needed.",
            op.place()
        );
        let told = InboxItem::Finished { action, result };
        events.push(deliver(clock, op.actor, told));
    }
    events
}

fn may_start(shared: &Shared, w: &Writer<'_>, op: &RemoteOperation) -> Result<(), &'static str> {
    if shared.draining.load(Ordering::SeqCst) {
        return Err("x100 is stopping, so nothing new is started");
    }
    shared.daemon.with_state(|d| d.may_run_remotely(op))?;
    w.read(|s| s.may_start_remotely(op))
}

fn propose(
    shared: &Shared,
    ctx: &ProjectCtx,
    lease: Lease,
    input: &RemoteInput,
) -> Result<Action, String> {
    let w = ctx.writer();
    let daemon = shared.daemon.state();
    let op = w.read(|s| bind(s, &daemon, ctx, lease, input))?;
    may_start(shared, &w, &op)?;
    let id = new_id(w.clock(), ActionId::new);
    remote::run_of(id, &op)?;
    let action = Action {
        id,
        agent: op.actor,
        request: Request::Remote(Box::new(op)),
    };
    w.append(vec![gate::proposal(&action)])
        .map_err(|e| e.to_string())?;
    Ok(action)
}

fn bind(
    state: &ProjectState,
    daemon: &DaemonState,
    ctx: &ProjectCtx,
    lease: Lease,
    input: &RemoteInput,
) -> Result<RemoteOperation, String> {
    let actor = fence(state, lease)?;
    let task = state
        .lease(lease)
        .and_then(|r| r.task)
        .ok_or("a command on another machine needs a task in progress")?;
    let (env, (machine, workdir)) = state
        .environments()
        .filter_map(|e| Some((e, e.machine()?)))
        .find(|(e, _)| e.name == input.environment)
        .ok_or("this project has no machine environment with that name: see `environments`")?;
    let machine = daemon.machine(machine).ok_or("the machine was removed")?;
    let directory = directory_within(workdir, input.directory.as_deref());
    let directory = crate::machines::directory(&directory)?;
    let op = RemoteOperation {
        project: ctx.id,
        actor,
        task,
        lease,
        environment: env.id,
        environment_name: env.name.clone(),
        purpose: env.purpose,
        workdir: workdir.to_owned(),
        machine: machine.id,
        machine_name: machine.name.clone(),
        reach: machine.reach.clone(),
        risk_floor: machine.risk_floor,
        directory: directory.as_str().to_owned(),
        command: input.command.clone(),
        limit: limit(input)?,
        name: input.name.clone(),
    };
    has_room(state, &op)?;
    Ok(op)
}

fn limit(input: &RemoteInput) -> Result<u32, String> {
    let (usual, longest) = match input.name {
        Some(_) => (
            RemoteOperation::BACKGROUND_LONGEST,
            RemoteOperation::BACKGROUND_LONGEST,
        ),
        None => (
            RemoteOperation::FOREGROUND_DEFAULT,
            RemoteOperation::FOREGROUND_LONGEST,
        ),
    };
    let asked = input.timeout.unwrap_or(usual);
    if (1..=longest).contains(&asked) {
        return Ok(asked);
    }
    Err(format!(
        "the timeout is in seconds, from 1 to {longest}. Only a run with a `name` may have more \
         than {}",
        RemoteOperation::FOREGROUND_LONGEST
    ))
}

fn has_room(state: &ProjectState, op: &RemoteOperation) -> Result<(), String> {
    let unended: Vec<_> = state
        .remote_runs()
        .filter(|(r, _)| !r.state.is_over())
        .map(|(_, other)| other)
        .collect();
    if unended.len() >= AT_ONCE {
        return Err(format!(
            "this project already has {AT_ONCE} commands on other machines running or held"
        ));
    }
    let Some(name) = &op.name else {
        return Ok(());
    };
    if !is_machine_name(&name.0) {
        return Err("a background run needs a plain one-word name, such as dev-server".into());
    }
    if unended
        .iter()
        .any(|o| o.name.as_ref() == Some(name) && o.machine == op.machine)
    {
        return Err(format!(
            "a background run named {} is already there",
            name.0
        ));
    }
    Ok(())
}

async fn rate(
    shared: &Arc<Shared>,
    ctx: &Arc<ProjectCtx>,
    pending: Pending,
    lease: Lease,
) -> Rated {
    let settings = (shared.settings)();
    let (asked, spent) = match settings.active_decision_model() {
        None => (Asked::NotConnected, Vec::new()),
        Some(_) => oneoff::classify(shared, ctx, pending.question(), lease).await,
    };
    let ruling = pending.resolve(asked, settings.decision_threshold);
    (ruling.classification().clone(), spent)
}

fn mine(
    state: &ProjectState,
    lease: Lease,
    asked: Option<ActionId>,
) -> Result<Vec<ActionRecord>, String> {
    let actor = fence(state, lease)?;
    let task = state.lease(lease).and_then(|r| r.task);
    let mut mine: Vec<_> = state
        .remote_runs()
        .filter(|(_, op)| op.actor == actor && Some(op.task) == task)
        .filter(|(r, _)| asked.is_none_or(|id| r.action.id == id))
        .map(|(r, _)| r.clone())
        .collect();
    if let Some(id) = asked
        && mine.is_empty()
    {
        return Err(format!("you started no command {id} in this task"));
    }
    mine.sort_unstable_by_key(|r| std::cmp::Reverse((r.proposed, r.action.id)));
    mine.truncate(LISTED);
    Ok(mine)
}

fn described(
    shared: &Shared,
    ctx: &ProjectCtx,
    record: &ActionRecord,
    most: usize,
) -> serde_json::Value {
    let (id, op) = (record.action.id, operation(&record.action));
    let result = ctx.store.log.with_state(|s| s.remote_result(id).cloned());
    let output = match shared.machines.runs.get(ctx.id, id) {
        Some(running) => Some(running.shown_at_most(most)),
        None => remote::shown_in(ctx, id, op).map(|text| remote::last_of(&text, most)),
    };
    let status = match &result {
        Some(result) => remote::status(&result.outcome),
        None if record.state.is_over() => "not_run",
        None if record.state == ActionState::Held => "held",
        None => "running",
    };
    json!({
        "operation_id": id,
        "name": op.name,
        "command": op.command,
        "ran_in": op.place(),
        "status": status,
        "how_it_ended": result.as_ref().map(|r| r.words()).or_else(|| record.error.clone()),
        "exit_code": result.as_ref().and_then(|r| r.exit_code()),
        "output": output,
    })
}
