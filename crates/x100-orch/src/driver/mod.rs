//! One driver's life: record its start, build its start pack, give it turns, record its stream,
//! and end it. A task per driver owns the process handle; the project's loop sends it turns and
//! never touches the handle.
//!
//! A driver that should not go on while its agent is mid-task hands off: right after the turn it
//! was in, it gets one last turn to bring the progress note up to date, with a time limit, and then
//! ends. That last turn, how a driver ends, and what it leaves the next one are in [`end`].

mod end;

pub(crate) use end::{Exit, checkpoint};

use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;
use std::time::Duration;

use tokio::sync::{mpsc, oneshot};
use x100_core::driver::{
    Driver, DriverEvent, Failure, Handoff, OverShare, PlannedReason, Purpose, RetireReason,
    StartReason, View,
};
use x100_core::event::ProjectEvent;
use x100_core::fold::ProjectState;
use x100_core::harness::{Blocked, ModelOffer};
use x100_core::id::{AgentId, DriverId, InboxItemId, TaskId};
use x100_core::inbox::InboxItem;
use x100_core::party::Actor;
use x100_core::terminal::Chunk;
use x100_core::time::Timestamp;
use x100_core::transcript::{Entry, Item, SubEvent, TurnEnd as Ended};
use x100_drivers::terminal::Size;
use x100_drivers::{DriverControl, DriverOutput, Spent, StartError, TurnEnd};
use x100_router::Choice;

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
    /// Give the driver a turn with these inbox items. `carried` is every task it has had a turn
    /// on, this one's included.
    Turn {
        items: Vec<InboxItemId>,
        carried: BTreeSet<TaskId>,
    },
    Stop(How, oneshot::Sender<()>),
    /// The router retired it between turns, with its context past the daemon's share if that is
    /// why.
    End(RetireReason, Option<OverShare>, oneshot::Sender<()>),
    /// Compact before its agent's next turn: its context is past the daemon's share, or a task it
    /// carried was accepted.
    Compact(Option<OverShare>),
    /// A viewer's pane for its terminal. Answered with whether the terminal took it.
    Resize(Size, oneshot::Sender<bool>),
    /// Stop the running turn now, keeping the driver: its supervisor or the builder asked.
    /// Answered with whether a turn was running to stop.
    Interrupt(oneshot::Sender<bool>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum How {
    /// The builder replaced it.
    Builder,
    /// The builder stopped its agent's work, or everything.
    Halt,
    /// The daemon is stopping.
    Shutdown,
    /// The builder took back a path its sandbox shows.
    TakenBack,
}

pub(crate) struct Start {
    pub agent: AgentId,
    pub driver: DriverId,
    /// The task it is started for, whose worktree it works in: `None` for the chief and for a
    /// driver given only items on no task.
    pub task: Option<TaskId>,
    pub choice: Choice,
    pub first: Vec<InboxItemId>,
    pub carried: BTreeSet<TaskId>,
    /// The handoff it takes the agent's work over in, if it does.
    pub handoff: Option<Handoff>,
    /// The provider session it resumes before its prompt cache expires, if it does.
    pub resume: Option<Resume>,
    /// The prompt a model last refused as too long on the agent's task, if one did.
    pub too_long: Option<TooLong>,
}

/// A provider session a new driver resumes.
pub(crate) struct Resume {
    /// The driver that ran it.
    pub from: DriverId,
    pub session: String,
    /// Where its harness kept the session's files. A driver on another of the agent's tasks runs
    /// in another sandbox, where they are copied before it starts.
    pub dir: Option<std::path::PathBuf>,
    /// The task of the driver that ran it. A driver on another task is told it moved.
    pub task: Option<TaskId>,
}

/// The last prompt a model refused as longer than its context window, on the agent's task. A
/// driver whose model's window is no larger is given at most half of each part x100 can shorten:
/// the volatile half of its start pack and each turn's inbox items. The system half (role,
/// charter, rules) is the same for every driver. So the same model is never given the same
/// prompt again.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct TooLong {
    /// The context window of the model that refused it, in tokens.
    pub window: u64,
    /// The characters of what was refused that x100 can shorten.
    pub prompt: Prompt,
}

/// The characters a driver was given in the parts x100 can shorten.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Prompt {
    /// The volatile half of its start pack, given with its first turn.
    pub initial: usize,
    /// The input of its turns.
    pub turns: usize,
}

impl TooLong {
    /// The caps on the start pack's volatile half and on each turn's items for a model with
    /// `window` tokens: none for a model whose window is larger than the one that refused.
    pub(crate) fn caps(self, window: u64) -> Option<Prompt> {
        (window <= self.window).then_some(Prompt {
            initial: self.prompt.initial / 2,
            turns: self.prompt.turns / 2,
        })
    }

    /// The smaller of two refusals' parts, for a second refusal on the same task.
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

/// How often a planned handoff's last turn is checked against its time limit, which is on the
/// agent's clock.
const LAST_TURN_CHECK: Duration = Duration::from_millis(100);

/// The turn in progress.
struct Turn {
    given: Vec<InboxItemId>,
    /// [`turns::waits_opened`] as it began.
    waits_before: usize,
    /// Last non-empty redacted text emitted during this turn, included if the task fails for
    /// ending without reporting or waiting so the delegator sees why the agent was stuck.
    last_text: Option<String>,
}

/// A tool call the driver began in its turn and has not had the result of.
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

fn scrub_environment_request(item: &mut Item) {
    if let Item::ToolCall { name, input, .. } = item
        && daemon_tool(name) == Some(Tool::EnvHttp)
    {
        *input = serde_json::json!({"request": "See the daemon's environment HTTP action"});
    }
}

struct Actor_ {
    shared: Arc<Shared>,
    ctx: Arc<ProjectCtx>,
    agent: AgentId,
    driver: DriverId,
    /// The task it is started for, as [`Start::task`].
    task: Option<TaskId>,
    /// Its record, once it is in the log.
    record: Option<Driver>,
    carried: BTreeSet<TaskId>,
    /// The router ended it with the turn that just finished.
    ended: bool,
    offer: Option<ModelOffer>,
    turn: Option<Turn>,
    /// It was started before the project had code, in the scratch directory.
    scratch: bool,
    /// Its terminal's output, redacted as it arrives.
    screen: redact::Screen,
    /// Tool calls of the turn in progress without their results yet, oldest first.
    open: Vec<Open>,
    /// It is handing off, and its last turn began then.
    handing_off: Option<(PlannedReason, Timestamp)>,
    /// Observed extended prompt cache TTL (set to 1h once any request reports `cache_write_long`).
    observed_cache_ttl: Option<Duration>,
    /// Its running turn was asked to stop, so the turn's end as interrupted is expected.
    interrupting: bool,
    /// The prompt a model last refused as too long on this task, which caps this driver's.
    too_long: Option<TooLong>,
    /// The characters it has been given in the parts x100 can shorten.
    prompt: Prompt,
    /// Its harness started it. A failure before then is the daemon's or the machine's to mend,
    /// never the agent's, so its delegator is told instead.
    launched: bool,
    /// The builder's login its sandbox showed it, as it was when it started.
    login: Option<crate::sandbox::ShownLogin>,
    /// The task it acts for as its latest turn began, which the entries of that turn name: the
    /// task it was started for, else the one its agent had taken up. `None` for the chief on no
    /// task.
    acting: Option<TaskId>,
    /// How many turns it has begun, which numbers the entries of each from 1.
    turns: u32,
    /// The turn each tool call began in, so a subagent that goes on after its turn ended is
    /// recorded under the turn that spawned it.
    calls: HashMap<String, u32>,
}

/// What became of an item offered to the transcript.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Recorded {
    New,
    /// Its source was stored already: it is what was told before, told again.
    Duplicate,
    /// The store or the redaction refused it, which says nothing about whether it was told before.
    Failed,
}

/// Where an entry of the transcript belongs beyond the driver's own thread.
#[derive(Default)]
struct Place {
    /// The call of the subagent whose own work it is.
    parent: Option<String>,
    /// The harness's own id for it, so that it is recorded once.
    source: Option<String>,
    /// The call of the subagent it tells of, when it is told in the driver's own thread: its turn
    /// is that call's.
    describes: Option<String>,
}

/// Reports how the driver ended, so the loop can count failures in a row and tell the next driver
/// why it starts.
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
        task,
        record: None,
        carried: start.carried.clone(),
        ended: false,
        offer: None,
        turn: None,
        scratch: false,
        screen: redact::Screen::new(&actor_redactor),
        open: Vec::new(),
        handing_off: None,
        observed_cache_ttl: None,
        interrupting: false,
        too_long: start.too_long,
        prompt: Prompt::default(),
        launched: false,
        login: None,
        acting: task,
        turns: 0,
        calls: HashMap::new(),
    };
    let exit = actor.drive(start, &mut cmds, &msgs).await;
    if let Some(rest) = actor.screen.finish(actor.ctx.clock.now()) {
        actor.record_chunk(rest).await;
    }
    // A file write, so on the blocking pool like the store's, where it holds up no other task.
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
        let (agent, driver) = (self.agent, self.driver);
        let harness = self.shared.harness(choice.harness);
        self.offer = harness
            .as_ref()
            .and_then(|h| h.models().into_iter().find(|m| m.model == choice.model));
        let given = first.clone();
        let resumed_from = resume.as_ref().map(|r| r.from);
        let (why, previous, long_cache) = self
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
                // Chief and leads have bursty turns separated by worker waits, so they request
                // extended (one-hour) prompt cache TTL where their harness supports it.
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
                )
            })
            .await;
        let record = Driver {
            id: driver,
            agent,
            harness: choice.harness,
            model: choice.model.clone(),
            effort: choice.effort,
            machine: choice.machine,
            purpose: Purpose::Work,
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
        self.scratch = dir.is_none();
        let dir = dir.unwrap_or_else(|| self.ctx.store.scratch());
        // Held to the end of the driver: it holds the driver's way out.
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
        // A sandbox binds the login's files as they are now, and keeps them for the driver's
        // life. Without one the driver reads the builder's directory itself, never a stale file.
        if placed.contained {
            self.login = spec::login(&self.shared, choice.harness, &*harness)
                .map(crate::sandbox::ShownLogin::now);
        }
        let workspace = spec::workspace(
            self.scratch,
            hands_out,
            placed.contained,
            placed.toolchain.as_deref(),
        );
        let split = self.start_pack(why, workspace).await;
        self.prompt.initial = split.initial.len();
        // The full pack is recorded in the transcript for the builder; only the static system
        // half goes in the harness's system prompt, and volatile state is prepended to turn 1.
        self.transcript(Item::StartPack { text: split.full() })
            .await;
        self.transcript(Item::DriverChanged { from: previous })
            .await;
        let session_dir = placed
            .state
            .parent()
            .map(|home| home.join("x100-sessions").join(choice.harness.to_string()));
        let resume = match (resume, &session_dir) {
            (Some(r), Some(to)) => self.carry_session(r, to.clone()).await,
            (r, _) => r,
        };
        // A session carried from the agent's driver on another task is told where it is now.
        let moved = resume
            .as_ref()
            .filter(|r| r.task != self.task)
            .map(|r| pack::moved_on(r.task, self.task));
        let resume_id = resume.map(|r| r.session);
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
                // Resumed sessions already hold their conversation history; fresh drivers get
                // volatile runtime state prepended to turn 1.
                initial_context: if resume_id.is_some() {
                    moved.unwrap_or_default()
                } else {
                    split.initial.clone()
                },
                resume: resume_id.clone(),
                session_dir: session_dir.clone(),
                long_cache,
            },
        );
        let mut handle = match harness.start(spec).await {
            Ok(h) => h,
            Err(e) if resume_id.is_some() => {
                // Fall back to a fresh cold start so an unreadable or expired provider session
                // never blocks an agent's work.
                eprintln!(
                    "x100: driver {driver} could not resume prior session ({e}); starting fresh"
                );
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
                        self.end(ending.collect(), None).await;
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
                    // The loop that owns this driver is gone, so nothing can use it.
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

    /// The session's files, copied from where the driver that ran it kept them into `to`, for
    /// a driver in another sandbox. A session that cannot be copied is not resumed: the driver
    /// starts with a fresh conversation, as it would for one its harness cannot resume.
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

    /// Appends through the project's writer, so the waits these events end are closed with them.
    async fn append(&self, events: Events) -> Result<(), String> {
        let ctx = Arc::clone(&self.ctx);
        blocking(move || ctx.writer().append(events).map(drop))
            .await
            .map_err(|e| format!("the log refused a driver's events: {e}"))
    }

    /// The agent's worktree, there and up to date with the work of whoever delegated it a task
    /// among `items`, between turns and never mid-turn. Before the project has code, the scratch
    /// directory instead.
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
                now: ctx.clock.now(),
                cap,
                task,
            };
            crate::recall::ensure_shared(&ctx);
            pack::build_split(&ctx.store, ctx.git().as_ref(), agent, &pack)
        })
        .await
    }

    /// Its model's context window in tokens, or a common one before its offer is known.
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

    async fn transcript(&self, item: Item) {
        self.record(item, Place::default()).await;
    }

    /// Records one item, with the redaction every item gets before it is stored, in the thread it
    /// belongs to. An item whose source is stored already is the same item read again, and is not
    /// recorded twice.
    async fn record(&self, mut item: Item, place: Place) -> Recorded {
        scrub_environment_request(&mut item);
        let Some(item) = redact::value(&self.shared.redactor, &item) else {
            eprintln!(
                "x100: an entry of {}'s transcript could not be cleared of credential values and is left out",
                self.agent
            );
            return Recorded::Failed;
        };
        // A subagent's entries, and the entries that say how it began or ended, carry the turn
        // that spawned it, though they may come in a later one.
        let turn = match place.parent.as_ref().or(place.describes.as_ref()) {
            Some(call) => self.calls.get(call).copied(),
            None => (self.turns > 0).then_some(self.turns),
        };
        let entry = Entry {
            at: self.ctx.clock.now(),
            driver: self.driver,
            item,
            task: self.acting,
            turn,
            parent: place.parent,
            source: place.source,
            // Said by the store, which knows where the project's log is as it stores it.
            after: None,
        };
        let (ctx, agent) = (Arc::clone(&self.ctx), self.agent);
        match blocking(move || ctx.store.transcripts.admit(agent, entry)).await {
            Ok(Some(_)) => Recorded::New,
            Ok(None) => Recorded::Duplicate,
            Err(e) => {
                eprintln!("x100: transcript of {}: {e}", self.agent);
                Recorded::Failed
            }
        }
    }

    /// A piece of the driver's terminal, recorded as it arrives so a client follows it live, with
    /// every credential value replaced by its reference.
    async fn record_chunk(&self, chunk: Chunk) {
        let (ctx, driver) = (Arc::clone(&self.ctx), self.driver);
        if let Err(e) = blocking(move || ctx.store.terminals.append(driver, chunk)).await {
            eprintln!("x100: terminal of {driver}: {e}");
        }
    }

    /// The driver is healthy but the log would not take what it did: record why and stop it.
    async fn abort(&mut self, control: &DriverControl, detail: String) -> Exit {
        let exit = self.fail(error(detail)).await;
        control.stop().await;
        exit
    }

    /// Records the turn and gives it to the driver.
    async fn begin_turn(
        &mut self,
        control: &DriverControl,
        items: Vec<InboxItemId>,
        ready: Ready,
        msgs: &mpsc::UnboundedSender<Msg>,
    ) -> Result<(), String> {
        let (agent, driver, task, mut notes) = (self.agent, self.driver, self.task, ready.notes);
        // Past the daemon's cap on build output, the turn says so and what to remove. A figure
        // is as of the agent's last turn, so what has gone since (a merge drops a worktree's
        // build output) is left out.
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
        let (text, items, waits_before) = self
            .read(move |s| {
                let (text, given) = pack::turn_input_within(s, agent, task, &items, &notes, budget);
                (text, given, turns::waits_opened(s, driver))
            })
            .await;
        self.prompt.turns += text.len();
        let (ctx, driver, refreshed) = (Arc::clone(&self.ctx), self.driver, ready.events);
        let given = items.clone();
        let started = blocking(move || {
            ctx.commit(|s, _| match turns::started(s, driver, given, refreshed) {
                Some(events) => (events, true),
                None => (Vec::new(), false),
            })
        })
        .await
        .map_err(|e| format!("the log refused the start of a turn: {e}"))?;
        if !started {
            // A round stopped after the turn was decided: the driver stays warm, the items wait,
            // and the loop decides again, which queues the agent for the next round.
            let _ = msgs.send(Msg::TurnHeld {
                agent: self.agent,
                driver,
                task: self.task,
            });
            return Ok(());
        }
        self.turn = Some(Turn {
            given: items.clone(),
            waits_before,
            last_text: None,
        });
        self.turns += 1;
        self.acting = self
            .read(move |s| s.driver(driver).and_then(|d| d.task))
            .await
            .or(self.task);
        self.transcript(Item::TurnStarted).await;
        // What the driver is given, as it is given: the turn's words, which the inbox items made.
        self.transcript(Item::Input {
            text: text.clone(),
            inbox: items,
        })
        .await;
        // If the driver is already gone, its output ends with the reason and the loop records it.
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
            DriverOutput::Text(text) => self.said(text, None).await,
            DriverOutput::Thinking(text) => {
                self.record(Item::Thinking { text }, Place::default()).await;
            }
            DriverOutput::ToolCall { id, name, input } => self.called(id, name, input, None).await,
            DriverOutput::ToolResult {
                id,
                output,
                is_error,
            } => self.resulted(id, output, is_error, None).await,
            DriverOutput::Subagent { call, event } => self.subagent(call, event, None).await,
            // Only a subagent is given a prompt of its own.
            DriverOutput::Input(_) => {}
            DriverOutput::Placed {
                parent,
                source,
                output,
            } => self.placed(parent, source, *output).await,
            // Answered at once, since the hook pauses the harness's turn while it waits: a held
            // command is denied with a reason that says it is held.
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
                self.event(DriverEvent::Compacted).await?;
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
            // Nothing in the log holds a warning yet, such as a harness version x100 was not
            // tested with, so the daemon's own output is where the builder can see it.
            DriverOutput::Warning(w) => eprintln!(
                "x100: driver {}: {}",
                self.driver,
                self.shared.redactor.redact_str(&w)
            ),
            DriverOutput::Failed(_) => {}
        }
        Ok(None)
    }

    /// What the model said. Recorded for its transcript and nothing else: what the CEO tells the
    /// builder it sends with `message`, so a program's running narration never reaches the chat.
    /// Its last words in the turn are kept for the delegator, unless the harness read them again
    /// from where the driver's last turn put them.
    async fn said(&mut self, text: String, source: Option<String>) {
        let stored = self
            .record(
                Item::Text { text: text.clone() },
                Place {
                    parent: None,
                    source,
                    ..Place::default()
                },
            )
            .await;
        if stored != Recorded::Duplicate
            && !text.trim().is_empty()
            && let Some(turn) = &mut self.turn
        {
            turn.last_text = Some(self.shared.redactor.redact_str(&text));
        }
    }

    /// A tool call of the driver's. One the harness gave an id for, told again, is the same call:
    /// it is recorded once, and opens no second call to wait for a result of.
    async fn called(
        &mut self,
        id: String,
        name: String,
        input: serde_json::Value,
        source: Option<String>,
    ) {
        let recorded = self
            .record(
                Item::ToolCall {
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
            self.calls.insert(id, self.turns);
        }
    }

    async fn resulted(
        &mut self,
        id: String,
        output: String,
        is_error: bool,
        source: Option<String>,
    ) {
        let recorded = self
            .record(
                Item::ToolResult {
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
        }
    }

    /// The life of a subagent, which is told in the thread of the driver that spawned it.
    async fn subagent(&mut self, call: String, event: SubEvent, source: Option<String>) {
        self.record(
            Item::Subagent {
                call: call.clone(),
                event,
            },
            Place {
                parent: None,
                source,
                describes: Some(call),
            },
        )
        .await;
    }

    /// An output that says where it belongs. A subagent's own work is recorded in its own thread
    /// and does nothing else: it is not part of the turn, so it ends none, fails none, says none's
    /// last words and starts or finishes none of the driver's tool calls. What is not a subagent's
    /// is the driver's own, only with the harness's id for it.
    async fn placed(
        &mut self,
        parent: Option<String>,
        source: Option<String>,
        output: DriverOutput,
    ) {
        let Some(parent) = parent else {
            match output {
                DriverOutput::Text(text) => self.said(text, source).await,
                DriverOutput::Thinking(text) => {
                    self.record(
                        Item::Thinking { text },
                        Place {
                            parent: None,
                            source,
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
                other => eprintln!("x100: an output of {other:?} cannot carry a source"),
            }
            return;
        };
        let item = match output {
            DriverOutput::Text(text) => Item::Text { text },
            DriverOutput::Thinking(text) => Item::Thinking { text },
            DriverOutput::Input(text) => Item::Input {
                text,
                inbox: Vec::new(),
            },
            DriverOutput::ToolCall { id, name, input } => Item::ToolCall {
                call: id,
                name,
                input,
            },
            DriverOutput::ToolResult {
                id,
                output,
                is_error,
            } => Item::ToolResult {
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
            item,
            Place {
                parent: Some(parent),
                source,
                ..Place::default()
            },
        )
        .await;
    }

    /// Records what a request used and charges it. A request the harness gave an id for is
    /// charged once: a session read again, as a resumed one is from its top, tells of requests
    /// charged already, and the entry that records one is what says so.
    async fn charge(&mut self, spent: Spent, source: Option<String>) {
        let recorded = self
            .record(
                Item::Usage { usage: spent.usage },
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

    /// The turn stopped on request. What it was given goes back to the inbox, so the comment that
    /// asked for the stop, and anything given with it, starts the next turn, and the driver is
    /// warm for it as after a turn that completed.
    async fn turn_interrupted(&mut self, msgs: &mpsc::UnboundedSender<Msg>) -> Result<(), String> {
        if self.turn.take().is_none() {
            return Ok(());
        }
        self.transcript(Item::TurnEnded {
            how: Ended::Interrupted,
        })
        .await;
        let (ctx, driver) = (Arc::clone(&self.ctx), self.driver);
        let lifetime = self
            .observed_cache_ttl
            .map_or(x100_router::DEFAULT_WARM, |o| {
                x100_router::DEFAULT_WARM.max(o)
            });
        let until = blocking(move || {
            ctx.commit(|_, clock| {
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
                (events, until)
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

    /// It compacts, and is warm again once it says so. Why, when its context is past the
    /// daemon's share, is in the same append.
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

    /// The turn completed: checkpoint the work, count the items handled, and decide what follows,
    /// all in one append. A crash before it gives the items to the next driver, so none is ever
    /// half recorded.
    async fn finish_turn(
        &mut self,
        control: &DriverControl,
        msgs: &mpsc::UnboundedSender<Msg>,
    ) -> Result<(), String> {
        let Some(turn) = self.turn.take() else {
            return Ok(());
        };
        self.transcript(Item::TurnEnded {
            how: Ended::Completed,
        })
        .await;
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
            scratch: self.scratch,
            observed_cache_ttl: self.observed_cache_ttl,
        };
        let harness = self.record.as_ref().map(|r| r.harness);
        let after = blocking(move || {
            if let Some(harness) = harness {
                route::turn_completed(&shared, harness);
            }
            // Everything the turn was given, at its start and since, as answers to its calls.
            close.given = ctx.store.log.with_state(|s| {
                s.agent(agent)
                    .map(|a| a.inbox.held_by(driver).collect())
                    .unwrap_or_default()
            });
            close.checkpoint = end::checkpoint(&ctx, agent, task);
            ctx.commit(|s, clock| turns::close(&shared, s, clock, close))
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

/// Makes sure the agent's worktree is there before `items` are given to a turn, at a turn's start
/// or to a `wait` held open inside one: its task's, which takes main in when the items deliver
/// the task to it again, or its own, which takes main in each time. Blocks.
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

/// A start that failed for a reason only the builder can fix, no login to run on or a program
/// gone from where the daemon found it, is `Unusable`.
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

/// Formats the harnesses allowed in this project, each with the models it offers, for the chief's
/// and leads' start packs.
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
