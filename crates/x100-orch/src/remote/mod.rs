mod output;

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::json;
use tokio::sync::watch;
use tokio::task::AbortHandle;
use tokio::time::{Instant, MissedTickBehavior, interval, sleep, timeout};
use x100_core::environment::remote::{RemoteOperation, RemoteOutcome, RemoteResult};
use x100_core::event::{ProjectEvent, Seq};
use x100_core::id::{ActionId, MachineId, ProjectId};
use x100_core::inbox::InboxItem;
use x100_core::party::Actor;
use x100_core::thread::{ItemBody, NewThreadItem, ThreadKey};
use x100_core::time::Timestamp;
use x100_remote::{
    Command, Directory, Found, Limit, NotRun, Outcome, Run, RunError, Survivors, Target,
    Unreachable,
};
use x100_store::Follow;
use x100_vault::Redactor;

use crate::Shared;
use crate::ctx::ProjectCtx;
use crate::machines::health_after;
use crate::settle::deliver;
use crate::store::blocking;
use output::{Output, with_end};

pub(crate) const REPLY_KEPT: usize = 16 * 1024;

const SHOW_EVERY: Duration = Duration::from_millis(300);
const SHOW_BACKGROUND_EVERY: Duration = Duration::from_secs(2);
const LOOK_FOR: Duration = Duration::from_secs(10 * 60);
const LOOK_AGAIN: Duration = Duration::from_secs(1);
const LOOK_AGAIN_AT_MOST: Duration = Duration::from_secs(30);
const NO_RECORD_AT_MOST: u32 = 3;
const ENDING: Duration = Duration::from_secs(15);

type Key = (ProjectId, ActionId);

#[derive(Default)]
pub(crate) struct Runs(Mutex<HashMap<Key, Arc<Running>>>);

impl Runs {
    pub fn get(&self, project: ProjectId, action: ActionId) -> Option<Arc<Running>> {
        self.0
            .lock()
            .expect("remote runs lock")
            .get(&(project, action))
            .cloned()
    }

    pub fn in_touch_with(&self, machine: MachineId) -> bool {
        self.0
            .lock()
            .expect("remote runs lock")
            .values()
            .any(|r| r.machine == machine && !r.lost.load(Ordering::SeqCst))
    }

    pub async fn end_all(&self, project: ProjectId, why: &str) {
        let running: Vec<_> = self
            .0
            .lock()
            .expect("remote runs lock")
            .iter()
            .filter(|((owner, _), _)| *owner == project)
            .map(|(_, r)| Arc::clone(r))
            .collect();
        for run in &running {
            run.stop(why);
        }
        let until = Instant::now() + ENDING;
        for run in &running {
            let left = until.saturating_duration_since(Instant::now());
            if !run.lost.load(Ordering::SeqCst) {
                let _ = timeout(left, run.reply()).await;
            }
            run.abort();
        }
        self.0
            .lock()
            .expect("remote runs lock")
            .retain(|(owner, _), _| *owner != project);
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Told {
    ByItsCall,
    ByInbox,
    Already,
}

enum Begin {
    Start(x100_store::Result<Follow<ProjectEvent>>),
    LookUp,
}

pub(crate) struct Running {
    machine: MachineId,
    output: Mutex<Output>,
    stop: watch::Sender<Option<String>>,
    reply: watch::Sender<Option<String>>,
    told: Mutex<Told>,
    lost: AtomicBool,
    work: Mutex<Option<AbortHandle>>,
}

impl Running {
    fn new(machine: MachineId, redactor: &Redactor, told: Told) -> Self {
        Self {
            machine,
            output: Mutex::new(Output::new(redactor)),
            stop: watch::Sender::new(None),
            reply: watch::Sender::new(None),
            told: Mutex::new(told),
            lost: AtomicBool::new(false),
            work: Mutex::new(None),
        }
    }

    pub fn stop(&self, why: &str) {
        self.stop.send_if_modified(|asked| {
            let first = asked.is_none();
            asked.get_or_insert_with(|| why.to_owned());
            first
        });
    }

    fn why_stopped(&self) -> Option<String> {
        self.stop.borrow().clone()
    }

    pub async fn reply(&self) -> String {
        let mut reply = self.reply.subscribe();
        let ended = reply.wait_for(Option::is_some).await;
        ended
            .ok()
            .and_then(|r| r.clone())
            .unwrap_or_else(|| "x100 stopped before it heard how this ended".into())
    }

    pub fn leaves_to_inbox(&self) -> bool {
        let mut told = self.told.lock().expect("told lock");
        if *told == Told::Already {
            return false;
        }
        *told = Told::ByInbox;
        true
    }

    fn tells_inbox(&self) -> bool {
        let mut told = self.told.lock().expect("told lock");
        std::mem::replace(&mut *told, Told::Already) == Told::ByInbox
    }

    pub fn answers_its_call(&self) {
        let mut told = self.told.lock().expect("told lock");
        if *told == Told::ByInbox {
            *told = Told::ByItsCall;
        }
    }

    fn shown(&self) -> String {
        self.output.lock().expect("output lock").block()
    }

    pub fn shown_at_most(&self, most: usize) -> String {
        last_of(&self.shown(), most)
    }

    fn abort(&self) {
        if let Some(work) = self.work.lock().expect("work lock").take() {
            work.abort();
        }
    }
}

pub(crate) fn start(
    shared: &Arc<Shared>,
    ctx: &Arc<ProjectCtx>,
    (id, op): (ActionId, &RemoteOperation),
    told: Told,
    let_through: Option<Seq>,
) -> Arc<Running> {
    let follow = ctx.store.log.follow_after(let_through);
    spawn(shared, ctx, (id, op), told, Begin::Start(follow))
}

pub(crate) fn look_up_unfinished(shared: &Arc<Shared>, ctx: &Arc<ProjectCtx>) {
    let open: Vec<_> = ctx.store.log.with_state(|s| {
        s.open_remote_runs()
            .map(|(record, op)| (record.action.id, op.clone()))
            .collect()
    });
    for (id, op) in open {
        spawn(shared, ctx, (id, &op), Told::ByInbox, Begin::LookUp);
    }
}

fn spawn(
    shared: &Arc<Shared>,
    ctx: &Arc<ProjectCtx>,
    (id, op): (ActionId, &RemoteOperation),
    told: Told,
    begin: Begin,
) -> Arc<Running> {
    let running = Arc::new(Running::new(op.machine, &shared.redactor, told));
    running
        .lost
        .store(matches!(begin, Begin::LookUp), Ordering::SeqCst);
    let mut runs = shared.machines.runs.0.lock().expect("remote runs lock");
    runs.insert((ctx.id, id), Arc::clone(&running));
    let drive = Drive {
        shared: Arc::clone(shared),
        ctx: Arc::clone(ctx),
        id,
        op: op.clone(),
        running: Arc::clone(&running),
        began: ctx.store.log.with_state(|s| {
            let record = s.action(id);
            record.map_or_else(|| ctx.clock.now(), |r| r.decided.unwrap_or(r.proposed))
        }),
    };
    let work = tokio::spawn(drive.drive(begin));
    *running.work.lock().expect("work lock") = Some(work.abort_handle());
    running
}

struct Drive {
    shared: Arc<Shared>,
    ctx: Arc<ProjectCtx>,
    id: ActionId,
    op: RemoteOperation,
    running: Arc<Running>,
    began: Timestamp,
}

impl Drive {
    async fn drive(self, begin: Begin) {
        let (result, seen_before) = match begin {
            Begin::Start(follow) => (self.run(follow).await, None),
            Begin::LookUp => (self.look_up().await, self.shown_before().await),
        };
        self.settle(result, seen_before).await;
    }

    async fn run(&self, follow: x100_store::Result<Follow<ProjectEvent>>) -> RemoteResult {
        let run = match run_of(self.id, &self.op) {
            Ok(run) => run,
            Err(why) => return RemoteResult::not_run(why),
        };
        let (target, ssh) = match (self.sealed_target(), self.shared.machines.ssh()) {
            (Ok(target), Ok(ssh)) => (target, ssh),
            (Err(why), _) => return RemoteResult::not_run(why),
            (_, Err(e)) => return RemoteResult::not_run(e.to_string()),
        };
        self.show(None).await;
        let heard = Arc::clone(&self.running);
        let mut hear = move |chunk: x100_remote::Chunk<'_>| {
            heard.output.lock().expect("output lock").hear(&chunk);
        };
        let ran = ssh.run(&target, &run, &mut hear, self.told_to_stop(follow));
        tokio::pin!(ran);
        let mut tick = interval(match self.op.is_background() {
            true => SHOW_BACKGROUND_EVERY,
            false => SHOW_EVERY,
        });
        tick.set_missed_tick_behavior(MissedTickBehavior::Delay);
        let ended = loop {
            tokio::select! {
                ended = &mut ran => break ended,
                _ = tick.tick() => self.show_change().await,
            }
        };
        self.running.output.lock().expect("output lock").finish();
        match ended {
            Ok((ending, _)) => RemoteResult {
                output: Some(self.running.output.lock().expect("output lock").summary()),
                ..self.over(ending)
            },
            Err(RunError::NotRun(why)) => {
                if let NotRun::Unreachable(reason) = &why {
                    self.note_unreachable(reason).await;
                }
                RemoteResult::not_run(why.to_string())
            }
            Err(RunError::AlreadyStarted | RunError::Unchecked | RunError::Lost { .. }) => {
                self.running.lost.store(true, Ordering::SeqCst);
                self.show_change().await;
                self.look_up().await
            }
        }
    }

    async fn told_to_stop(&self, follow: x100_store::Result<Follow<ProjectEvent>>) {
        let mut stop = self.running.stop.subscribe();
        let log = &self.ctx.store.log;
        let Ok(mut follow) = follow else {
            self.running.stop("the project's log cannot be followed");
            return;
        };
        loop {
            if stop.borrow_and_update().is_some() {
                return;
            }
            if let Err(why) = log.with_state(|s| s.may_go_on_remotely(&self.op)) {
                self.running.stop(why);
                return;
            }
            tokio::select! {
                _ = stop.changed() => {}
                event = follow.recv() => {
                    let may = match event {
                        Some(e) => log.with_state(|s| s.may_go_on_after(&e.event, &self.op)),
                        None => Err("the project was closed"),
                    };
                    if let Err(why) = may {
                        self.running.stop(why);
                    }
                }
            }
        }
    }

    async fn look_up(&self) -> RemoteResult {
        let until = Instant::now() + LOOK_FOR;
        let mut pause = LOOK_AGAIN;
        let mut no_record = 0;
        loop {
            let answer = self.ask_how_it_ended().await;
            if !self.is_still_the_machine().await {
                return RemoteResult {
                    outcome: RemoteOutcome::Unknown {
                        why: "the machine was confirmed under another address or host key since, \
                              so the one it was sent to can no longer be asked"
                            .into(),
                    },
                    survivors: None,
                    output: None,
                };
            }
            let why = match answer {
                Ok(Found::Over(ending)) => return self.over(ending),
                Ok(Found::NotRun(why)) => return RemoteResult::not_run(why.to_string()),
                Ok(found @ Found::Barred) => return RemoteResult::not_run(found.to_string()),
                Ok(found) => {
                    no_record += u32::from(found == Found::Unknown);
                    found.to_string()
                }
                Err(why) => why,
            };
            let taken_away = self
                .ctx
                .store
                .log
                .with_state(|s| s.environment(self.op.environment).is_none());
            if taken_away || no_record >= NO_RECORD_AT_MOST || Instant::now() >= until {
                return RemoteResult {
                    outcome: RemoteOutcome::Unknown { why },
                    survivors: None,
                    output: None,
                };
            }
            sleep(pause).await;
            pause = (pause * 2).min(LOOK_AGAIN_AT_MOST);
        }
    }

    async fn ask_how_it_ended(&self) -> Result<Found, String> {
        let target = self.sealed_target()?;
        let ssh = self.shared.machines.ssh().map_err(|e| e.to_string())?;
        let result = ssh.end(&target, &self.id.into()).await;
        if let Err(reason @ Unreachable::HostKeyChanged) = &result {
            self.note_unreachable(reason).await;
        }
        result.map_err(|e| e.to_string())
    }

    fn sealed_target(&self) -> Result<Target, String> {
        Target::of(&self.op.reach).ok_or_else(|| "the machine is not reached over SSH".into())
    }

    async fn is_still_the_machine(&self) -> bool {
        let _changing = self.shared.machines.changing.lock().await;
        self.shared.daemon.with_state(|d| {
            let known = d.machine(self.op.machine);
            known.is_some_and(|m| m.reach == self.op.reach)
        })
    }

    fn over(&self, ending: x100_remote::Ending) -> RemoteResult {
        let outcome = match ending.outcome {
            Outcome::Exited(code) => RemoteOutcome::Exited { code },
            Outcome::TimedOut => RemoteOutcome::TimedOut,
            Outcome::Stopped => RemoteOutcome::Stopped {
                why: self
                    .running
                    .why_stopped()
                    .unwrap_or_else(|| "x100 lost contact with it and then ended it".into()),
            },
            Outcome::LinkDropped => RemoteOutcome::LinkDropped,
            Outcome::Unwatched => RemoteOutcome::Unwatched,
        };
        RemoteResult {
            outcome,
            survivors: match ending.survivors {
                Survivors::Counted(left) => Some(left),
                Survivors::Unknown => None,
            },
            output: None,
        }
    }

    async fn note_unreachable(&self, why: &Unreachable) {
        let health = health_after(&Err(why.clone()));
        let (machine, reach) = (self.op.machine, &self.op.reach);
        if let Err(e) = self.shared.machine_seen(machine, reach, health).await {
            eprintln!("x100: the health of {machine} is not recorded: {e}");
        }
    }

    async fn show_change(&self) {
        let changed = self
            .running
            .output
            .lock()
            .expect("output lock")
            .take_change();
        if changed {
            self.show(None).await;
        }
    }

    async fn show(&self, end: Option<(&RemoteResult, &str)>) {
        let item = self.item(self.running.shown(), end);
        let (ctx, id) = (Arc::clone(&self.ctx), self.id);
        blocking(move || {
            if let Err(e) = ctx.store.threads.upsert(item) {
                eprintln!("x100: the output of remote command {id} is not in its thread: {e}");
            }
        })
        .await;
    }

    async fn shown_before(&self) -> Option<String> {
        let (ctx, id, op) = (Arc::clone(&self.ctx), self.id, self.op.clone());
        blocking(move || shown_in(&ctx, id, &op)).await
    }

    fn item(&self, block: String, end: Option<(&RemoteResult, &str)>) -> NewThreadItem {
        let op = &self.op;
        let body = ItemBody::Command {
            call: self.id.to_string(),
            command: op.command.clone(),
            cwd: Some(op.place()),
            output: Some(match end {
                Some((_, words)) => with_end(&block, words),
                None => block,
            }),
            exit_code: end.and_then(|(r, _)| r.exit_code()).map(i64::from),
            is_error: end.is_some_and(|(r, _)| !r.succeeded()),
        };
        let key = ThreadKey::run(op.actor, op.lease.run);
        let item_id = RemoteOperation::item_id(self.id);
        let mut item =
            NewThreadItem::for_run(&key, op.lease, op.lease.run, item_id, self.began, body);
        item.task_id = Some(op.task);
        item.streaming = end.is_none();
        item
    }

    async fn settle(&self, result: RemoteResult, seen_before: Option<String>) {
        let result =
            crate::redact::value(&self.shared.redactor, &result).unwrap_or_else(|| RemoteResult {
                outcome: RemoteOutcome::Unknown {
                    why: "how it ended could not be cleared of credential values".into(),
                },
                survivors: None,
                output: None,
            });
        let (stdout, stderr) = {
            let output = self.running.output.lock().expect("output lock");
            (output.stdout(REPLY_KEPT), output.stderr(REPLY_KEPT))
        };
        let reply = json!({
            "operation_id": self.id,
            "status": status(&result.outcome),
            "ran_in": self.op.place(),
            "how_it_ended": result.words(),
            "exit_code": result.exit_code(),
            "stdout": stdout,
            "stderr": stderr,
        });
        let reply = self.shared.redactor.remask(&reply.to_string());
        let words = result.words();
        let block = seen_before.unwrap_or_else(|| self.running.shown());
        let item = self.item(block, Some((&result, &words)));
        let (ctx, id, op) = (Arc::clone(&self.ctx), self.id, self.op.clone());
        let by_inbox = self.running.tells_inbox();
        let answer = reply.clone();
        let recorded = blocking(move || {
            let w = ctx.writer();
            let error = result.error();
            let mut events = vec![
                (
                    Actor::Daemon,
                    ProjectEvent::RemoteRunEnded { action: id, result },
                ),
                crate::gate::finished(id, error),
            ];
            if by_inbox && w.read(|s| s.works_on(op.actor, op.task)) {
                let told = InboxItem::Finished {
                    action: id,
                    result: answer,
                };
                events.push(deliver(w.clock(), op.actor, told));
            }
            w.append_with_items(events, vec![item]).map(drop)
        })
        .await;
        if let Err(e) = recorded {
            eprintln!(
                "x100: how remote command {} ended is not in the log: {e}",
                self.id
            );
        }
        self.shared
            .machines
            .runs
            .0
            .lock()
            .expect("remote runs lock")
            .remove(&(self.ctx.id, self.id));
        self.running.reply.send_replace(Some(reply));
    }
}

pub(crate) fn shown_in(ctx: &ProjectCtx, id: ActionId, op: &RemoteOperation) -> Option<String> {
    let thread = ThreadKey::run(op.actor, op.lease.run).to_string();
    let item = RemoteOperation::item_id(id);
    let commands = ctx
        .store
        .threads
        .read_thread_kind(&thread, "command")
        .ok()?;
    let row = commands.into_iter().find(|row| row.item_id == item)?;
    match row.body {
        ItemBody::Command { output, .. } => output,
        _ => None,
    }
}

pub(crate) fn last_of(text: &str, most: usize) -> String {
    let mut cut = text.len().saturating_sub(most);
    while !text.is_char_boundary(cut) {
        cut += 1;
    }
    text[cut..].to_owned()
}

pub(crate) fn run_of(id: ActionId, op: &RemoteOperation) -> Result<Run, String> {
    Ok(Run {
        operation: id.into(),
        command: op.command.parse::<Command>().map_err(|e| e.to_string())?,
        directory: op
            .directory
            .parse::<Directory>()
            .map_err(|e| e.to_string())?,
        limit: Limit::try_from(op.limit()).map_err(|e| e.to_string())?,
        keep: 0,
    })
}

pub(crate) fn status(outcome: &RemoteOutcome) -> &'static str {
    match outcome {
        RemoteOutcome::Exited { .. } => "exited",
        RemoteOutcome::TimedOut => "timed_out",
        RemoteOutcome::Stopped { .. } => "stopped",
        RemoteOutcome::LinkDropped => "link_dropped",
        RemoteOutcome::Unwatched => "ended",
        RemoteOutcome::NotRun { .. } => "not_run",
        RemoteOutcome::Unknown { .. } => "unknown",
    }
}
