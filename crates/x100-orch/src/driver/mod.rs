mod end;

pub(crate) use end::{Exit, checkpoint};

use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;
use std::time::Duration;

use tokio::sync::{mpsc, oneshot};
use x100_core::driver::{
    Driver, DriverEvent, Failure, Handoff, OverShare, PlannedReason, RetireReason, RunPurpose,
    StartReason, View,
};
use x100_core::effort::Effort;
use x100_core::event::ProjectEvent;
use x100_core::fold::ProjectState;
use x100_core::harness::{Blocked, ModelOffer};
use x100_core::id::{AgentId, DriverId, InboxItemId, RunId, TaskId};
use x100_core::inbox::InboxItem;
use x100_core::message::Route;
use x100_core::party::{Actor, Party};
use x100_core::terminal::Chunk;
use x100_core::thread::{
    InputKind, ItemBody, NewThreadItem, Partial, SubEvent, ThreadKey, TurnEnd as Ended,
    bound_output,
};
use x100_core::time::Timestamp;
use x100_drivers::terminal::Size;
use x100_drivers::{DriverControl, DriverOutput, Spent, StartError, TurnEnd};
use x100_router::Choice;
use x100_store::UpsertOutcome;

use crate::Shared;
use crate::admit;
use crate::branches::{self, Ready};
use crate::ctx::{Events, ProjectCtx, git_of};
use crate::pack;
use crate::project::Msg;
use crate::redact;
use crate::route;
use crate::spec;
use crate::store::blocking;
use crate::tools::Tool;
use crate::turns;

pub(crate) enum Cmd {
    Turn {
        items: Vec<InboxItemId>,
        carried: BTreeSet<TaskId>,
    },
    Stop(How, oneshot::Sender<()>),
    End(RetireReason, Option<OverShare>, oneshot::Sender<()>),
    Compact(Option<OverShare>),
    Resize(Size, oneshot::Sender<bool>),
    Interrupt(oneshot::Sender<bool>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum How {
    Builder,
    Halt,
    Shutdown,
    TakenBack,
}

pub(crate) struct Start {
    pub agent: AgentId,
    pub driver: DriverId,
    pub task: Option<TaskId>,
    pub choice: Choice,
    pub first: Vec<InboxItemId>,
    pub carried: BTreeSet<TaskId>,
    pub handoff: Option<Handoff>,
    pub resume: Option<Resume>,
    pub too_long: Option<TooLong>,
}

pub(crate) struct Resume {
    pub from: DriverId,
    pub session: String,
    pub dir: Option<std::path::PathBuf>,
    pub task: Option<TaskId>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct TooLong {
    pub window: u64,
    pub prompt: Prompt,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Prompt {
    pub initial: usize,
    pub turns: usize,
}

impl TooLong {
    pub(crate) fn caps(self, window: u64) -> Option<Prompt> {
        (window <= self.window).then_some(Prompt {
            initial: self.prompt.initial / 2,
            turns: self.prompt.turns / 2,
        })
    }

    pub(crate) fn tighter(self, other: TooLong) -> TooLong {
        TooLong {
            window: self.window.max(other.window),
            prompt: Prompt {
                initial: self.prompt.initial.min(other.prompt.initial),
                turns: self.prompt.turns.min(other.prompt.turns),
            },
        }
    }
}

const LAST_TURN_CHECK: Duration = Duration::from_millis(100);

struct Turn {
    given: Vec<InboxItemId>,
    waits_before: usize,
    last_text: Option<String>,
}

struct Open {
    id: String,
    name: String,
    input: serde_json::Value,
}

fn daemon_tool(name: &str) -> Option<Tool> {
    let tool = name
        .strip_prefix("mcp__x100__")
        .or_else(|| name.strip_prefix("mcp_x100_"))
        .unwrap_or(name);
    Tool::named(tool)
}

fn scrub_environment_request(body: &mut ItemBody) {
    if let ItemBody::ToolCall { name, input, .. } = body
        && daemon_tool(name) == Some(Tool::EnvHttp)
    {
        *input = serde_json::json!({"request": "See the daemon's environment HTTP action"});
    }
}

fn bound_body(body: &mut ItemBody) {
    match body {
        ItemBody::ToolResult { output, .. } => {
            *output = bound_output(std::mem::take(output));
        }
        ItemBody::Command {
            output: Some(out), ..
        } => {
            *out = bound_output(std::mem::take(out));
        }
        _ => {}
    }
}

fn item_author(agent: AgentId, body: &ItemBody) -> String {
    match body {
        ItemBody::Input {
            kind: InputKind::Builder,
            ..
        } => "builder".into(),
        ItemBody::Input { .. }
        | ItemBody::Action { .. }
        | ItemBody::Compaction { .. }
        | ItemBody::ModelChange { .. }
        | ItemBody::Warning { .. }
        | ItemBody::Error { .. }
        | ItemBody::CaptureGap { .. }
        | ItemBody::Usage { .. }
        | ItemBody::TurnStarted
        | ItemBody::TurnEnded { .. } => "daemon".into(),
        _ => agent.to_string(),
    }
}

fn parse_effort(name: &str) -> Option<Effort> {
    match name {
        "low" => Some(Effort::Low),
        "medium" => Some(Effort::Medium),
        "high" => Some(Effort::High),
        "max" | "xhigh" => Some(Effort::Max),
        _ => None,
    }
}

fn input_kind_for(state: &ProjectState, agent: AgentId, items: &[InboxItemId]) -> InputKind {
    if items.is_empty() {
        return InputKind::Delivery;
    }
    let Some(a) = state.agent(agent) else {
        return InputKind::Delivery;
    };
    let all_builder = items.iter().all(|id| match a.items.get(id) {
        Some(InboxItem::Message { message }) => state
            .message(*message)
            .is_some_and(|m| matches!(m.message.route, Route::BuilderToAgent { .. })),
        Some(InboxItem::Comment { on, comment }) => state.thread(on.clone()).is_some_and(|t| {
            t.iter().any(|e| {
                e.comment()
                    .is_some_and(|c| c.id == *comment && c.by == Party::Builder)
            })
        }),
        _ => false,
    });
    if all_builder {
        InputKind::Builder
    } else {
        InputKind::Delivery
    }
}

struct Actor_ {
    shared: Arc<Shared>,
    ctx: Arc<ProjectCtx>,
    agent: AgentId,
    driver: DriverId,
    run: RunId,
    task: Option<TaskId>,
    record: Option<Driver>,
    carried: BTreeSet<TaskId>,
    ended: bool,
    offer: Option<ModelOffer>,
    turn: Option<Turn>,
    screen: redact::Screen,
    open: Vec<Open>,
    handing_off: Option<(PlannedReason, Timestamp)>,
    observed_cache_ttl: Option<Duration>,
    interrupting: bool,
    too_long: Option<TooLong>,
    prompt: Prompt,
    pending_initial: Option<String>,
    launched: bool,
    login: Option<crate::sandbox::ShownLogin>,
    acting: Option<TaskId>,
    turns: u32,
    seq: u64,
    calls: HashMap<String, (u32, Option<TaskId>)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Recorded {
    New,
    Updated,
    Duplicate,
    Failed,
}

#[derive(Default)]
struct Place {
    parent: Option<String>,
    source: Option<String>,
    describes: Option<String>,
    streaming: bool,
}

pub(crate) async fn run(
    shared: Arc<Shared>,
    ctx: Arc<ProjectCtx>,
    start: Start,
    mut cmds: mpsc::UnboundedReceiver<Cmd>,
    msgs: mpsc::UnboundedSender<Msg>,
) {
    let (agent, driver, task) = (start.agent, start.driver, start.task);
    let actor_redactor = shared.redactor.clone();
    let mut actor = Actor_ {
        shared,
        ctx,
        agent,
        driver,
        run: RunId::from_driver(driver),
        task,
        record: None,
        carried: start.carried.clone(),
        ended: false,
        offer: None,
        turn: None,
        screen: redact::Screen::new(&actor_redactor),
        open: Vec::new(),
        handing_off: None,
        observed_cache_ttl: None,
        interrupting: false,
        too_long: start.too_long,
        prompt: Prompt::default(),
        pending_initial: None,
        launched: false,
        login: None,
        acting: task,
        turns: 0,
        seq: 0,
        calls: HashMap::new(),
    };
    let exit = actor.drive(start, &mut cmds, &msgs).await;
    if let Some(rest) = actor.screen.finish(actor.ctx.clock.now()) {
        actor.record_chunk(rest).await;
    }
    let processes = Arc::clone(&actor.shared.processes);
    if let Err(e) = blocking(move || processes.forget(driver)).await {
        eprintln!("x100: could not cross driver {driver}'s process off the list: {e}");
    }
    actor.shared.fleet.release(driver);
    let _ = msgs.send(Msg::Exited {
        agent,
        driver,
        task,
        exit,
    });
}

impl Actor_ {
    async fn drive(
        &mut self,
        start: Start,
        cmds: &mut mpsc::UnboundedReceiver<Cmd>,
        msgs: &mpsc::UnboundedSender<Msg>,
    ) -> Exit {
        let Start {
            choice,
            first,
            handoff,
            resume,
            ..
        } = start;
        let (agent, driver, self_task) = (self.agent, self.driver, self.task);
        let harness = self.shared.harness(choice.harness);
        self.offer = harness
            .as_ref()
            .and_then(|h| h.models().into_iter().find(|m| m.model == choice.model));
        let given = first.clone();
        let resumed_from = resume.as_ref().map(|r| r.from);
        let (why, previous, long_cache, purpose, run, parent_run) = self
            .read(move |s| {
                let task = given
                    .iter()
                    .find_map(|i| match s.agent(agent)?.items.get(i)? {
                        InboxItem::Task { task } => Some(*task),
                        _ => None,
                    });
                let why = match (handoff, resumed_from) {
                    (Some(h), _) => StartReason::Handoff(h),
                    (None, Some(from)) => StartReason::Resumed { from },
                    (None, None) => {
                        task.map_or(StartReason::Wake, |task| StartReason::NewTask { task })
                    }
                };
                let is_ceo = s.project().is_some_and(|p| p.team.ceo() == agent);
                let purpose = if is_ceo && self_task.is_none() {
                    RunPurpose::Lead
                } else {
                    RunPurpose::Work
                };
                let task_parent_run = self_task
                    .or(task)
                    .and_then(|t| s.task(t))
                    .and_then(|r| r.state.assignment())
                    .and_then(|a| a.parent_run);
                let fallback_run = || {
                    if purpose == RunPurpose::Lead {
                        let existing_lead = s
                            .agent(agent)
                            .into_iter()
                            .flat_map(|a| a.drivers.iter().rev())
                            .filter_map(|id| s.driver(*id))
                            .find(|d| {
                                d.driver.purpose == RunPurpose::Lead && d.driver.task.is_none()
                            })
                            .map(|d| d.driver.run);
                        (
                            existing_lead.unwrap_or_else(|| RunId::from_driver(driver)),
                            None,
                        )
                    } else {
                        (RunId::from_driver(driver), task_parent_run)
                    }
                };
                let (run, parent_run) = match &why {
                    StartReason::Handoff(h) => s
                        .driver(h.replaces)
                        .map(|prev| (prev.driver.run, prev.driver.parent_run))
                        .unwrap_or_else(fallback_run),
                    StartReason::Resumed { from } => s
                        .driver(*from)
                        .filter(|prev| prev.driver.task == self_task)
                        .map(|prev| (prev.driver.run, prev.driver.parent_run))
                        .unwrap_or_else(fallback_run),
                    _ => fallback_run(),
                };
                let long_cache = matches!(
                    s.project().and_then(|p| p.team.position(agent)),
                    Some(
                        x100_core::agent::Position::Ceo { .. }
                            | x100_core::agent::Position::Lead { .. }
                    )
                );
                (
                    why,
                    s.agent(agent).and_then(|a| a.drivers.last().copied()),
                    long_cache,
                    purpose,
                    run,
                    parent_run,
                )
            })
            .await;
        self.run = run;
        let record = Driver {
            id: driver,
            run,
            parent_run,
            agent,
            harness: choice.harness,
            model: choice.model.clone(),
            effort: choice.effort,
            machine: choice.machine,
            purpose,
            view: harness.as_ref().map_or(View::Headless, |h| h.view()),
            why: why.clone(),
            chosen: choice.chosen,
            task: self.task,
        };
        self.record = Some(record.clone());
        let started = {
            let ctx = Arc::clone(&self.ctx);
            blocking(move || ctx.commit(|s, _| (route::started(s, record), ())))
                .await
                .map_err(|e| format!("the log refused a driver's events: {e}"))
        };
        if let Err(e) = started {
            eprintln!("x100: driver {driver} could not be recorded, so it did not start: {e}");
            return Exit::Refused;
        }
        let Some(harness) = harness else {
            let detail = format!("harness {} is not registered", choice.harness);
            return self.fail(error(detail)).await;
        };
        let ready = match self.ready(&first).await {
            Ok(r) => r,
            Err(detail) => return self.fail(error(detail)).await,
        };
        let task = self.task;
        let (dir, hands_out) = self
            .read(move |s| {
                let dir = git_of(s).map(|g| branches::worktree_dir(&g, agent, task));
                (dir, branches::hands_out(s, agent))
            })
            .await;
        let Some(dir) = dir else {
            return self
                .fail(error("The project has no code directory".into()))
                .await;
        };
        let placed = match spec::place(
            &self.shared,
            &self.ctx,
            agent,
            driver,
            self.task,
            choice.harness,
            &*harness,
            &dir,
        )
        .await
        {
            Ok(p) => p,
            Err(detail) => return self.fail(error(detail)).await,
        };
        if placed.contained {
            self.login = spec::login(&self.shared, choice.harness, &*harness)
                .map(crate::sandbox::ShownLogin::now);
        }
        let workspace = spec::workspace(hands_out, placed.contained, placed.toolchain.as_deref());
        let split = self.start_pack(why, workspace).await;
        self.prompt.initial = split.initial.len();
        self.record(
            ItemBody::Input {
                kind: InputKind::StartPack,
                text: split.full(),
                inbox: Vec::new(),
            },
            Place {
                source: Some(format!("x100:{driver}:start_pack")),
                ..Place::default()
            },
        )
        .await;
        self.record(
            ItemBody::ModelChange {
                from: previous,
                model: Some(choice.model.0.clone()),
                effort: Some(choice.effort),
            },
            Place {
                source: Some(format!("x100:{driver}:model_start")),
                ..Place::default()
            },
        )
        .await;
        let session_dir = placed
            .state
            .parent()
            .map(|home| home.join("x100-sessions").join(choice.harness.to_string()));
        let resume = match (resume, &session_dir) {
            (Some(r), Some(to)) => self.carry_session(r, to.clone()).await,
            (r, _) => r,
        };
        let moved = resume
            .as_ref()
            .filter(|r| r.task != self.task)
            .map(|r| pack::moved_on(r.task, self.task));
        let resume_id = resume.map(|r| r.session);
        let initial_context = if resume_id.is_some() {
            moved.unwrap_or_default()
        } else {
            split.initial.clone()
        };
        self.pending_initial = (!initial_context.is_empty()).then(|| initial_context.clone());
        let tools = self.shared.desk.issue(driver, Arc::clone(&self.ctx));
        let spec = spec::build(
            &self.shared,
            &self.ctx,
            &*harness,
            driver,
            &choice,
            dir.clone(),
            split.system.clone(),
            &placed,
            tools.clone(),
            spec::SessionOpts {
                initial_context,
                resume: resume_id.clone(),
                session_dir: session_dir.clone(),
                long_cache,
            },
        );
        let mut handle = match harness.start(spec).await {
            Ok(h) => h,
            Err(e) if resume_id.is_some() => {
                eprintln!(
                    "x100: driver {driver} could not resume prior session ({e}); starting fresh"
                );
                self.pending_initial = (!split.initial.is_empty()).then(|| split.initial.clone());
                let fresh = spec::build(
                    &self.shared,
                    &self.ctx,
                    &*harness,
                    driver,
                    &choice,
                    dir,
                    split.system,
                    &placed,
                    tools,
                    spec::SessionOpts {
                        initial_context: split.initial,
                        resume: None,
                        session_dir: session_dir.clone(),
                        long_cache,
                    },
                );
                match harness.start(fresh).await {
                    Ok(h) => h,
                    Err(e) => return self.fail(start_failure(e)).await,
                }
            }
            Err(e) => return self.fail(start_failure(e)).await,
        };
        self.launched = true;
        if let Some(session) = handle.info().session.clone() {
            let _ = msgs.send(Msg::Session {
                agent,
                driver,
                task: self.task,
                session,
                dir: session_dir,
            });
        }
        let control = handle.control();
        if let Err(detail) = self.begin_turn(&control, first, ready, msgs).await {
            return self.abort(&control, detail).await;
        }
        let mut last_turn_check = tokio::time::interval(LAST_TURN_CHECK);
        loop {
            tokio::select! {
                cmd = cmds.recv() => match cmd {
                    Some(Cmd::Turn { items, carried }) => {
                        self.carried = carried;
                        let ready = match self.ready(&items).await {
                            Ok(r) => r,
                            Err(detail) => return self.abort(&control, detail).await,
                        };
                        if let Err(detail) = self.begin_turn(&control, items, ready, msgs).await {
                            return self.abort(&control, detail).await;
                        }
                    }
                    Some(Cmd::Stop(how, ack)) => {
                        let exit = self.stopped(how, &control).await;
                        let _ = ack.send(());
                        return exit;
                    }
                    Some(Cmd::End(why, over, ack)) => {
                        let over = over.map(DriverEvent::OverShare);
                        let ending = over.into_iter().chain([DriverEvent::Retired(why)]);
                        self.end(ending.collect(), Vec::new(), None).await;
                        control.stop().await;
                        let _ = ack.send(());
                        return Exit::Quiet;
                    }
                    Some(Cmd::Compact(over)) => {
                        if let Err(detail) = self.compact(&control, over).await {
                            return self.abort(&control, detail).await;
                        }
                    }
                    Some(Cmd::Resize(size, ack)) => {
                        let _ = ack.send(control.resize(size).await.is_ok());
                    }
                    Some(Cmd::Interrupt(ack)) => {
                        let running = self.turn.is_some() && self.handing_off.is_none();
                        self.interrupting = running && control.interrupt().await.is_ok();
                        let _ = ack.send(self.interrupting);
                    }
                    None => return self.stopped(How::Shutdown, &control).await,
                },
                out = handle.next() => match out {
                    Some(DriverOutput::Failed(f)) => return self.fail(f).await,
                    Some(out) => {
                        match self.on_output(&control, out, msgs).await {
                            Err(detail) => return self.abort(&control, detail).await,
                            Ok(Some(exit)) => {
                                control.stop().await;
                                return exit;
                            }
                            Ok(None) => {}
                        }
                        if self.ended {
                            control.stop().await;
                            return Exit::Quiet;
                        }
                    }
                    None => return self.fail(Failure::StreamBroke).await,
                },
                _ = last_turn_check.tick(), if self.handing_off.is_some() => {
                    if self.last_turn_overdue() {
                        let exit = self.fail(Failure::LastTurnFailed).await;
                        control.stop().await;
                        return exit;
                    }
                }
            }
        }
    }

    async fn carry_session(&self, r: Resume, to: std::path::PathBuf) -> Option<Resume> {
        let Some(from) = r.dir.clone().filter(|from| *from != to) else {
            return Some(r);
        };
        let (session, driver) = (r.session.clone(), self.driver);
        let copied = blocking(move || spec::carry_session(&from, &to, &session)).await;
        match copied {
            Ok(n) if n > 0 => Some(r),
            Ok(_) => {
                eprintln!(
                    "x100: driver {driver} found no files of session {} to resume; starting fresh",
                    r.session
                );
                None
            }
            Err(e) => {
                eprintln!(
                    "x100: driver {driver} could not copy session {} to resume it ({e}); starting \
                     fresh",
                    r.session
                );
                None
            }
        }
    }

    async fn read<T: Send + 'static>(
        &self,
        f: impl FnOnce(&ProjectState) -> T + Send + 'static,
    ) -> T {
        let ctx = Arc::clone(&self.ctx);
        blocking(move || ctx.store.log.with_state(f)).await
    }

    async fn append(&self, events: Events) -> Result<(), String> {
        let ctx = Arc::clone(&self.ctx);
        blocking(move || ctx.writer().append(events).map(drop))
            .await
            .map_err(|e| format!("the log refused a driver's events: {e}"))
    }

    async fn ready(&self, items: &[InboxItemId]) -> Result<Ready, String> {
        let (ctx, agent, task, items) =
            (Arc::clone(&self.ctx), self.agent, self.task, items.to_vec());
        blocking(move || ready_for(&ctx, agent, task, &items)).await
    }

    async fn start_pack(&self, why: StartReason, workspace: String) -> pack::Split {
        let (ctx, agent, shared) = (Arc::clone(&self.ctx), self.agent, Arc::clone(&self.shared));
        let task = self.task;
        let window = self.window();
        let cap = self
            .too_long
            .and_then(|t| t.caps(window))
            .map(|c| c.initial);
        let share = (self.shared.settings)().start_pack_share.value();
        let driver_model = self
            .record
            .as_ref()
            .map(|d| (d.model.clone(), self.offer.as_ref().map(|o| o.tier)));
        blocking(move || {
            let allowed_drivers = format_allowed_drivers(&ctx, &shared);
            let pack = pack::Pack {
                why,
                workspace,
                window_tokens: window,
                share_percent: share,
                driver_model,
                allowed_drivers,
                cap,
                task,
            };
            pack::build_split(
                &ctx.store,
                Some(&ctx.data_dir),
                ctx.git().as_ref(),
                agent,
                &pack,
            )
        })
        .await
    }

    fn window(&self) -> u64 {
        self.offer.as_ref().map_or(200_000, |o| o.context_window)
    }

    async fn event(&self, event: DriverEvent) -> Result<(), String> {
        let event = ProjectEvent::Driver {
            driver: self.driver,
            event,
        };
        self.append(vec![(Actor::Daemon, event)]).await
    }

    fn next_item_id(&mut self) -> String {
        self.seq += 1;
        format!("x100:{}:{}", self.driver, self.seq)
    }

    pub(super) fn build_item(&mut self, mut body: ItemBody, place: Place) -> Option<NewThreadItem> {
        scrub_environment_request(&mut body);
        bound_body(&mut body);
        let Some(body) = redact::value(&self.shared.redactor, &body) else {
            eprintln!(
                "x100: an item of {}'s thread could not be cleared of credential values and is left out",
                self.agent
            );
            return None;
        };
        let (turn, task_id) = match place.parent.as_ref().or(place.describes.as_ref()) {
            Some(call) => match self.calls.get(call).copied() {
                Some((t, task)) => (Some(t), task),
                None => ((self.turns > 0).then_some(self.turns), self.acting),
            },
            None => ((self.turns > 0).then_some(self.turns), self.acting),
        };
        let (key, run_id) = match place.parent {
            Some(call) => (
                ThreadKey::driver(self.agent, self.driver).child(call.clone()),
                RunId::subagent(self.run, &call),
            ),
            None => (ThreadKey::driver(self.agent, self.driver), self.run),
        };
        let item_id = place.source.unwrap_or_else(|| self.next_item_id());
        let author = item_author(self.agent, &body);
        let mut item = NewThreadItem::for_run(&key, run_id, item_id, self.ctx.clock.now(), body);
        item.task_id = task_id;
        item.turn = turn;
        item.author = author;
        item.streaming = place.streaming;
        Some(item)
    }

    pub(super) async fn thread_item(&mut self, body: ItemBody) {
        self.record(body, Place::default()).await;
    }

    async fn record(&mut self, body: ItemBody, place: Place) -> Recorded {
        let Some(item) = self.build_item(body, place) else {
            return Recorded::Failed;
        };
        let ctx = Arc::clone(&self.ctx);
        match blocking(move || ctx.store.threads.upsert(item)).await {
            Ok((UpsertOutcome::Inserted(_), _)) => Recorded::New,
            Ok((UpsertOutcome::Updated(_), _)) => Recorded::Updated,
            Ok((UpsertOutcome::Duplicate(_), _)) => Recorded::Duplicate,
            Err(e) => {
                eprintln!("x100: thread of {}: {e}", self.agent);
                Recorded::Failed
            }
        }
    }

    async fn confirm_steers(&self, confirmed_text: &str) {
        if confirmed_text.is_empty() {
            return;
        }
        let thread = ThreadKey::driver(self.agent, self.driver).to_string();
        let raw = confirmed_text.to_owned();
        let redacted = self.shared.redactor.redact_str(confirmed_text);
        let ctx = Arc::clone(&self.ctx);
        let _ = blocking(move || -> x100_store::Result<()> {
            let unread = ctx.store.threads.unread_steers(&thread)?;
            for steer in unread {
                let ItemBody::Input { text, .. } = &steer.body else {
                    continue;
                };
                let needle = text.trim();
                if !needle.is_empty() && (raw.contains(needle) || redacted.contains(needle)) {
                    ctx.store.threads.mark_steer_read(&thread, &steer.item_id)?;
                }
            }
            Ok(())
        })
        .await;
    }

    async fn record_chunk(&self, chunk: Chunk) {
        let (ctx, driver) = (Arc::clone(&self.ctx), self.driver);
        if let Err(e) = blocking(move || ctx.store.terminals.append(driver, chunk)).await {
            eprintln!("x100: terminal of {driver}: {e}");
        }
    }

    async fn abort(&mut self, control: &DriverControl, detail: String) -> Exit {
        let exit = self.fail(error(detail)).await;
        control.stop().await;
        exit
    }

    async fn begin_turn(
        &mut self,
        control: &DriverControl,
        items: Vec<InboxItemId>,
        ready: Ready,
        msgs: &mpsc::UnboundedSender<Msg>,
    ) -> Result<(), String> {
        let (agent, driver, task, mut notes) = (self.agent, self.driver, self.task, ready.notes);
        let build_cap = (self.shared.settings)().build_output_cap;
        let measured = self
            .read(move |s| {
                s.agent(agent)
                    .and_then(|a| a.build_output.clone())
                    .filter(|o| o.over(build_cap).is_some())
            })
            .await;
        if let Some(mut output) = measured {
            let note = blocking(move || {
                output
                    .dirs
                    .retain(|d| crate::buildout::is_cargo_target(&d.path));
                output.over(build_cap)
            })
            .await;
            notes.extend(note);
        }
        let window = self.window();
        let cap = self.too_long.and_then(|t| t.caps(window)).map(|c| c.turns);
        let budget = pack::turn_budget(window, cap);
        let (text, items, waits_before, kind) = self
            .read(move |s| {
                let (text, given) = pack::turn_input_within(s, agent, task, &items, &notes, budget);
                let kind = input_kind_for(s, agent, &given);
                (text, given, turns::waits_opened(s, driver), kind)
            })
            .await;
        self.prompt.turns += text.len();
        let turn_num = self.turns + 1;
        let run = self.run;
        let pending_initial = self.pending_initial.clone();
        let stored_text = self.shared.redactor.redact_str(&text);
        let stored_initial = pending_initial
            .as_deref()
            .map(|i| self.shared.redactor.redact_str(i));
        let (ctx, driver, refreshed) = (Arc::clone(&self.ctx), self.driver, ready.events);
        let given = items.clone();
        let started = blocking(move || {
            ctx.commit_with_items(|s, clock| {
                match turns::started(s, driver, given.clone(), refreshed) {
                    Some(events) => {
                        let (current, limit) = s.agent(agent).map_or((None, 1), |a| {
                            (a.open_tasks.last().copied(), a.max_concurrency)
                        });
                        let acting = x100_core::driver::acts_for(limit, task, current);
                        let key = ThreadKey::driver(agent, driver);
                        let now = clock.now();
                        let mut thread_items = Vec::new();
                        let mut start_item = NewThreadItem::for_run(
                            &key,
                            run,
                            format!("x100:{driver}:turn:{turn_num}:start"),
                            now,
                            ItemBody::TurnStarted,
                        );
                        start_item.task_id = acting;
                        start_item.turn = Some(turn_num);
                        thread_items.push(start_item);
                        if let Some(init) = stored_initial {
                            let mut init_item = NewThreadItem::for_run(
                                &key,
                                run,
                                format!("x100:{driver}:turn:{turn_num}:initial_context"),
                                now,
                                ItemBody::Input {
                                    kind: InputKind::InitialContext,
                                    text: init,
                                    inbox: Vec::new(),
                                },
                            );
                            init_item.task_id = acting;
                            init_item.turn = Some(turn_num);
                            thread_items.push(init_item);
                        }
                        let mut input_item = NewThreadItem::for_run(
                            &key,
                            run,
                            format!("x100:{driver}:turn:{turn_num}:input"),
                            now,
                            ItemBody::Input {
                                kind,
                                text: stored_text,
                                inbox: given,
                            },
                        );
                        input_item.task_id = acting;
                        input_item.turn = Some(turn_num);
                        input_item.author = if kind == InputKind::Builder {
                            "builder".into()
                        } else {
                            "daemon".into()
                        };
                        thread_items.push(input_item);
                        (events, thread_items, (true, acting))
                    }
                    None => (Vec::new(), Vec::new(), (false, task)),
                }
            })
        })
        .await
        .map_err(|e| format!("the log refused the start of a turn: {e}"))?;
        if !started.0 {
            let _ = msgs.send(Msg::TurnHeld {
                agent: self.agent,
                driver,
                task: self.task,
            });
            return Ok(());
        }
        self.pending_initial = None;
        self.turn = Some(Turn {
            given: items,
            waits_before,
            last_text: None,
        });
        self.turns = turn_num;
        self.acting = started.1;
        let _ = control.turn(text).await;
        Ok(())
    }

    async fn on_output(
        &mut self,
        control: &DriverControl,
        out: DriverOutput,
        msgs: &mpsc::UnboundedSender<Msg>,
    ) -> Result<Option<Exit>, String> {
        match out {
            DriverOutput::Text(text) => self.said(text, None, false).await,
            DriverOutput::Thinking(text) => {
                self.record(ItemBody::Thinking { text }, Place::default())
                    .await;
            }
            DriverOutput::ToolCall { id, name, input } => self.called(id, name, input, None).await,
            DriverOutput::ToolResult {
                id,
                output,
                is_error,
            } => self.resulted(id, output, is_error, None).await,
            DriverOutput::Command {
                id,
                command,
                cwd,
                output,
                exit_code,
                is_error,
            } => {
                self.commanded(id, command, cwd, output, exit_code, is_error, None, false)
                    .await
            }
            DriverOutput::FileChange {
                id,
                changes,
                status,
                is_error,
            } => {
                self.record(
                    ItemBody::FileChange {
                        call: id,
                        changes,
                        status,
                        is_error,
                    },
                    Place::default(),
                )
                .await;
            }
            DriverOutput::ModelChanged { model, effort } => {
                self.record(
                    ItemBody::ModelChange {
                        from: None,
                        model: Some(model),
                        effort: effort.as_deref().and_then(parse_effort),
                    },
                    Place::default(),
                )
                .await;
            }
            DriverOutput::CaptureGap(detail) => {
                self.record(
                    ItemBody::CaptureGap {
                        call: None,
                        why: Partial::Gap { detail },
                    },
                    Place::default(),
                )
                .await;
            }
            DriverOutput::CompactionBoundary(detail) => {
                self.record(
                    ItemBody::Compaction {
                        detail: Some(detail),
                    },
                    Place::default(),
                )
                .await;
            }
            DriverOutput::Subagent { call, event } => self.subagent(call, event, None).await,
            DriverOutput::Input(_) => {}
            DriverOutput::InputConfirmed(text) => self.confirm_steers(&text).await,
            DriverOutput::Placed {
                parent,
                source,
                streaming,
                output,
            } => self.placed(parent, source, streaming, *output).await,
            DriverOutput::PermissionRequest(request) => {
                let at = (&self.shared, &self.ctx, self.agent, self.driver);
                let decision = admit::hook(at, &request).await;
                let _ = control.answer(request.id, decision).await;
            }
            DriverOutput::Spent(spent) => self.charge(spent, None).await,
            DriverOutput::Context(fill) => {
                self.event(DriverEvent::ContextReported(fill)).await?;
            }
            DriverOutput::Usage(windows) => {
                if let Some(harness) = self.record.as_ref().map(|r| r.harness) {
                    let shared = Arc::clone(&self.shared);
                    blocking(move || route::usage_heard(&shared, harness, windows, None, None))
                        .await;
                }
            }
            DriverOutput::TurnEnded(TurnEnd::Completed) => {
                self.open.clear();
                if let Some((reason, _)) = self.handing_off {
                    return self.last_turn_ended(reason).await.map(Some);
                }
                self.finish_turn(control, msgs).await?;
            }
            DriverOutput::TurnEnded(TurnEnd::Interrupted) if self.interrupting => {
                self.interrupting = false;
                self.open.clear();
                self.turn_interrupted(msgs).await?;
            }
            DriverOutput::TurnEnded(TurnEnd::Interrupted) => {
                return Err("a turn was interrupted that nobody asked to interrupt".into());
            }
            DriverOutput::Compacted => {
                let item = self.build_item(
                    ItemBody::Compaction {
                        detail: Some("compacted".into()),
                    },
                    Place::default(),
                );
                let (ctx, driver) = (Arc::clone(&self.ctx), self.driver);
                blocking(move || {
                    ctx.writer().append_with_items(
                        vec![(
                            Actor::Daemon,
                            ProjectEvent::Driver {
                                driver,
                                event: DriverEvent::Compacted,
                            },
                        )],
                        item.into_iter().collect(),
                    )
                })
                .await
                .map_err(|e| format!("the log refused a driver's events: {e}"))?;
                let _ = msgs.send(Msg::Compacted {
                    agent: self.agent,
                    driver: self.driver,
                    task: self.task,
                });
            }
            DriverOutput::Terminal(chunk) => {
                if let Some(chunk) = self.screen.chunk(chunk) {
                    self.record_chunk(chunk).await;
                }
            }
            DriverOutput::Warning(w) => {
                let redacted = self.shared.redactor.redact_str(&w);
                self.record(ItemBody::Warning { text: redacted }, Place::default())
                    .await;
            }
            DriverOutput::Failed(_) => {}
        }
        Ok(None)
    }

    async fn said(&mut self, text: String, source: Option<String>, streaming: bool) {
        let stored = self
            .record(
                ItemBody::Text { text: text.clone() },
                Place {
                    parent: None,
                    source,
                    streaming,
                    ..Place::default()
                },
            )
            .await;
        if stored != Recorded::Duplicate
            && !streaming
            && !text.trim().is_empty()
            && let Some(turn) = &mut self.turn
        {
            turn.last_text = Some(self.shared.redactor.redact_str(&text));
        }
    }

    async fn called(
        &mut self,
        id: String,
        name: String,
        input: serde_json::Value,
        source: Option<String>,
    ) {
        let recorded = self
            .record(
                ItemBody::ToolCall {
                    call: id.clone(),
                    name: name.clone(),
                    input: input.clone(),
                },
                Place {
                    parent: None,
                    source,
                    ..Place::default()
                },
            )
            .await;
        if recorded == Recorded::Duplicate {
            return;
        }
        self.open.push(Open {
            id: id.clone(),
            name,
            input,
        });
        if self.turns > 0 {
            self.calls.insert(id, (self.turns, self.acting));
        }
    }

    async fn resulted(
        &mut self,
        id: String,
        output: String,
        is_error: bool,
        source: Option<String>,
    ) {
        let confirm = output.clone();
        let recorded = self
            .record(
                ItemBody::ToolResult {
                    call: id.clone(),
                    output,
                    is_error,
                },
                Place {
                    parent: None,
                    source,
                    ..Place::default()
                },
            )
            .await;
        if recorded != Recorded::Duplicate {
            self.open.retain(|o| o.id != id);
            if !is_error {
                self.confirm_steers(&confirm).await;
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    async fn commanded(
        &mut self,
        id: String,
        command: String,
        cwd: Option<String>,
        output: Option<String>,
        exit_code: Option<i64>,
        is_error: bool,
        source: Option<String>,
        streaming: bool,
    ) {
        let recorded = self
            .record(
                ItemBody::Command {
                    call: id.clone(),
                    command: command.clone(),
                    cwd,
                    output,
                    exit_code,
                    is_error,
                },
                Place {
                    parent: None,
                    source,
                    streaming,
                    ..Place::default()
                },
            )
            .await;
        if recorded == Recorded::Duplicate {
            return;
        }
        if streaming {
            if !self.open.iter().any(|o| o.id == id) {
                self.open.push(Open {
                    id,
                    name: "command".into(),
                    input: serde_json::json!({ "command": command }),
                });
            }
        } else {
            self.open.retain(|o| o.id != id);
        }
    }

    async fn subagent(&mut self, call: String, event: SubEvent, source: Option<String>) {
        let body = match event {
            SubEvent::Started {
                kind,
                description,
                model,
                agent,
            } => ItemBody::SubagentStart {
                call: call.clone(),
                child_run: Some(RunId::subagent(self.run, &call)),
                kind,
                description,
                model,
                agent,
            },
            SubEvent::Ended { how } => ItemBody::SubagentEnd {
                call: call.clone(),
                how,
            },
            SubEvent::Partial { why } => ItemBody::CaptureGap {
                call: Some(call.clone()),
                why,
            },
        };
        self.record(
            body,
            Place {
                parent: None,
                source,
                describes: Some(call),
                streaming: false,
            },
        )
        .await;
    }

    async fn placed(
        &mut self,
        parent: Option<String>,
        source: Option<String>,
        streaming: bool,
        output: DriverOutput,
    ) {
        let Some(parent) = parent else {
            match output {
                DriverOutput::Text(text) => self.said(text, source, streaming).await,
                DriverOutput::Thinking(text) => {
                    self.record(
                        ItemBody::Thinking { text },
                        Place {
                            parent: None,
                            source,
                            streaming,
                            ..Place::default()
                        },
                    )
                    .await;
                }
                DriverOutput::Subagent { call, event } => self.subagent(call, event, source).await,
                DriverOutput::Spent(spent) => self.charge(spent, source).await,
                DriverOutput::ToolCall { id, name, input } => {
                    self.called(id, name, input, source).await
                }
                DriverOutput::ToolResult {
                    id,
                    output,
                    is_error,
                } => self.resulted(id, output, is_error, source).await,
                DriverOutput::Command {
                    id,
                    command,
                    cwd,
                    output,
                    exit_code,
                    is_error,
                } => {
                    self.commanded(
                        id, command, cwd, output, exit_code, is_error, source, streaming,
                    )
                    .await
                }
                DriverOutput::FileChange {
                    id,
                    changes,
                    status,
                    is_error,
                } => {
                    self.record(
                        ItemBody::FileChange {
                            call: id,
                            changes,
                            status,
                            is_error,
                        },
                        Place {
                            parent: None,
                            source,
                            streaming,
                            ..Place::default()
                        },
                    )
                    .await;
                }
                DriverOutput::ModelChanged { model, effort } => {
                    self.record(
                        ItemBody::ModelChange {
                            from: None,
                            model: Some(model),
                            effort: effort.as_deref().and_then(parse_effort),
                        },
                        Place {
                            parent: None,
                            source,
                            ..Place::default()
                        },
                    )
                    .await;
                }
                DriverOutput::CompactionBoundary(detail) => {
                    self.record(
                        ItemBody::Compaction {
                            detail: Some(detail),
                        },
                        Place {
                            parent: None,
                            source,
                            ..Place::default()
                        },
                    )
                    .await;
                }
                DriverOutput::CaptureGap(detail) => {
                    self.record(
                        ItemBody::CaptureGap {
                            call: None,
                            why: Partial::Gap { detail },
                        },
                        Place {
                            parent: None,
                            source,
                            ..Place::default()
                        },
                    )
                    .await;
                }
                DriverOutput::Warning(text) => {
                    self.record(
                        ItemBody::Warning { text },
                        Place {
                            parent: None,
                            source,
                            ..Place::default()
                        },
                    )
                    .await;
                }
                DriverOutput::InputConfirmed(text) => self.confirm_steers(&text).await,
                other => eprintln!("x100: an output of {other:?} cannot carry a source"),
            }
            return;
        };
        let body = match output {
            DriverOutput::Text(text) => ItemBody::Text { text },
            DriverOutput::Thinking(text) => ItemBody::Thinking { text },
            DriverOutput::Input(text) => ItemBody::Input {
                kind: InputKind::Delivery,
                text,
                inbox: Vec::new(),
            },
            DriverOutput::ToolCall { id, name, input } => ItemBody::ToolCall {
                call: id,
                name,
                input,
            },
            DriverOutput::ToolResult {
                id,
                output,
                is_error,
            } => ItemBody::ToolResult {
                call: id,
                output,
                is_error,
            },
            other => {
                eprintln!("x100: an output of {other:?} cannot be a subagent's");
                return;
            }
        };
        self.record(
            body,
            Place {
                parent: Some(parent),
                source,
                streaming,
                ..Place::default()
            },
        )
        .await;
    }

    async fn charge(&mut self, spent: Spent, source: Option<String>) {
        let recorded = self
            .record(
                ItemBody::Usage { usage: spent.usage },
                Place {
                    parent: None,
                    source,
                    ..Place::default()
                },
            )
            .await;
        if recorded == Recorded::Duplicate {
            return;
        }
        if spent.usage.cache_write_long > 0 {
            self.observed_cache_ttl = Some(x100_router::LONG_CACHE_LIFETIME);
        }
        let Some(record) = self.record.clone() else {
            return;
        };
        let ctx = Arc::clone(&self.ctx);
        let charged = blocking(move || {
            ctx.commit(|s, clock| {
                let events =
                    route::charged(s, clock, &record, spent.usage, spent.cost, spent.basis);
                (events, ())
            })
        })
        .await;
        if let Err(e) = charged {
            eprintln!("x100: charge for {}: {e}", self.driver);
        }
    }

    async fn turn_interrupted(&mut self, msgs: &mpsc::UnboundedSender<Msg>) -> Result<(), String> {
        if self.turn.take().is_none() {
            return Ok(());
        }
        let ended_item = self.build_item(
            ItemBody::TurnEnded {
                how: Ended::Interrupted,
            },
            Place::default(),
        );
        let (ctx, driver) = (Arc::clone(&self.ctx), self.driver);
        let lifetime = self
            .observed_cache_ttl
            .map_or(x100_router::DEFAULT_WARM, |o| {
                x100_router::DEFAULT_WARM.max(o)
            });
        let until = blocking(move || {
            ctx.commit_with_items(|_, clock| {
                let until = clock.now() + lifetime;
                let job = x100_core::job::Job {
                    id: crate::ids::new_id(clock, x100_core::id::JobId::new),
                    when: x100_core::job::Schedule::Once { at: until },
                    does: x100_core::job::ProjectJob::Routine(
                        x100_core::job::ProjectRoutine::EndWarmPeriod { driver },
                    ),
                };
                let events = vec![
                    (
                        Actor::Daemon,
                        ProjectEvent::Driver {
                            driver,
                            event: DriverEvent::TurnInterrupted,
                        },
                    ),
                    (Actor::Daemon, ProjectEvent::JobScheduled(job)),
                ];
                (events, ended_item.into_iter().collect(), until)
            })
        })
        .await
        .map_err(|e| format!("the log refused the stop of a turn: {e}"))?;
        let _ = msgs.send(Msg::TurnEnded {
            agent: self.agent,
            driver: self.driver,
            task: self.task,
            after: turns::After::Warm { until },
        });
        Ok(())
    }

    async fn compact(
        &mut self,
        control: &DriverControl,
        over: Option<OverShare>,
    ) -> Result<(), String> {
        let driver = self.driver;
        let events = over
            .map(DriverEvent::OverShare)
            .into_iter()
            .chain([DriverEvent::CompactionStarted])
            .map(|event| (Actor::Daemon, ProjectEvent::Driver { driver, event }))
            .collect();
        self.append(events).await?;
        control
            .compact()
            .await
            .map_err(|e| format!("the driver would not compact: {e}"))
    }

    async fn finish_turn(
        &mut self,
        control: &DriverControl,
        msgs: &mpsc::UnboundedSender<Msg>,
    ) -> Result<(), String> {
        let Some(turn) = self.turn.take() else {
            return Ok(());
        };
        let ended_item = self.build_item(
            ItemBody::TurnEnded {
                how: Ended::Completed,
            },
            Place::default(),
        );
        let (ctx, agent, driver, task) =
            (Arc::clone(&self.ctx), self.agent, self.driver, self.task);
        let shared = Arc::clone(&self.shared);
        let mut close = turns::Close {
            agent,
            driver,
            record: self.record.clone(),
            carried: self.carried.clone(),
            given: turn.given,
            waits_before: turn.waits_before,
            last_text: turn.last_text,
            checkpoint: None,
            limit: (self.shared.settings)().turns_without_progress,
            observed_cache_ttl: self.observed_cache_ttl,
        };
        let harness = self.record.as_ref().map(|r| r.harness);
        let after = blocking(move || {
            if let Some(harness) = harness {
                route::turn_completed(&shared, harness);
            }
            close.given = ctx.store.log.with_state(|s| {
                s.agent(agent)
                    .map(|a| a.inbox.held_by(driver).collect())
                    .unwrap_or_default()
            });
            close.checkpoint = end::checkpoint(&ctx, agent, task);
            ctx.commit_with_items(|s, clock| {
                let (events, after) = turns::close(&shared, s, clock, close);
                (events, ended_item.into_iter().collect(), after)
            })
        })
        .await
        .map_err(|e| format!("the log refused the end of a turn: {e}"))?;
        self.ended = after == turns::After::Retired;
        let _ = msgs.send(Msg::TurnEnded {
            agent,
            driver,
            task: self.task,
            after,
        });
        if let turns::After::HandOff(reason) = after {
            self.last_turn(control, reason).await;
        }
        Ok(())
    }
}

pub(crate) fn ready_for(
    ctx: &ProjectCtx,
    agent: AgentId,
    task: Option<TaskId>,
    items: &[InboxItemId],
) -> Result<Ready, String> {
    let (git, hands_out, refresh, taken_over) = ctx.store.log.with_state(|s| {
        let refresh = task
            .filter(|t| branches::delivered(s, agent, *t, items))
            .map(|t| s.task_branches(t).find(|b| b.worker == agent).map(|b| b.id));
        let taken_over = task.and_then(|t| s.task(t)).and_then(|r| r.reassigned_from);
        (
            git_of(s),
            branches::hands_out(s, agent),
            refresh,
            taken_over,
        )
    });
    if let Some(t) = task {
        return branches::ready_task(
            git.as_ref(),
            &ctx.store.scratch(),
            agent,
            t,
            refresh,
            taken_over,
            &*ctx.clock,
        );
    }
    branches::ready(git.as_ref(), &ctx.store.scratch(), agent, hands_out)
}

fn error(detail: String) -> Failure {
    let provider = None;
    Failure::Error { detail, provider }
}

fn start_failure(e: StartError) -> Failure {
    let unusable = |why| Failure::Unusable {
        why,
        detail: e.to_string(),
    };
    match e {
        StartError::NoLogin => unusable(Blocked::LoginNeeded),
        StartError::Spawn(ref io) if io.kind() == std::io::ErrorKind::NotFound => {
            unusable(Blocked::ProgramMissing)
        }
        StartError::Failed { failure, .. } => failure,
        other => error(other.to_string()),
    }
}

fn format_allowed_drivers(ctx: &ProjectCtx, shared: &Shared) -> String {
    let allowed = ctx
        .store
        .log
        .with_state(|s| s.project().map(|p| p.settings.allowed.clone()))
        .unwrap_or_default();
    if allowed.is_empty() {
        return String::new();
    }
    shared.daemon.with_state(|d| {
        let mut lines = Vec::new();
        for h in d.harnesses().filter(|h| allowed.contains(&h.id)) {
            let models: Vec<_> = h
                .models
                .iter()
                .map(|m| format!("{} ({})", m.model.0, m.tier.name()))
                .collect();
            let provider = h
                .kind
                .provider()
                .and_then(|p| serde_json::to_value(p).ok())
                .and_then(|v| v.as_str().map(str::to_owned))
                .unwrap_or_else(|| h.kind.name().to_owned());
            let label = match &h.label {
                Some(l) => format!("{}, {l}", h.kind.name()),
                None => h.kind.name().to_owned(),
            };
            lines.push(format!(
                "- provider `{provider}` ({label}, harness `{}`): {}",
                h.id,
                models.join(", ")
            ));
        }
        lines.join("\n")
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_start_only_the_builder_can_mend_blocks_its_harness_and_others_do_not() {
        let missing = StartError::Spawn(std::io::Error::new(std::io::ErrorKind::NotFound, "gone"));
        assert_eq!(
            start_failure(missing).blocks(),
            Some(Blocked::ProgramMissing)
        );
        assert_eq!(
            start_failure(StartError::NoLogin).blocks(),
            Some(Blocked::LoginNeeded)
        );
        let denied = StartError::Spawn(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            "no",
        ));
        assert_eq!(start_failure(denied).blocks(), None);
        assert_eq!(
            start_failure(StartError::Refused("too old".into())).blocks(),
            None
        );
    }
}
