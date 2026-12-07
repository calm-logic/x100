use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard};

use rusqlite::{Connection, TransactionBehavior, params};
use serde::Serialize;
use serde::de::DeserializeOwned;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use x100_core::action::{Action, Request};
use x100_core::comment::Target;
use x100_core::event::{DaemonEvent, Envelope, ProjectEvent, Seq};
use x100_core::evidence::EvidenceKind;
use x100_core::fold::{DaemonState, FoldError, ProjectState};
use x100_core::id::{AgentId, RunId, TaskId};
use x100_core::message::Route;
use x100_core::party::{Actor, Party};
use x100_core::task::{Outcome, TaskEvent, TaskFailure};
use x100_core::thread::{
    ActionBrief, ActionStep, ItemBody, NewThreadItem, Pos, Step, ThreadItem, ThreadKey, ThreadKind,
    Visibility,
};
use x100_core::time::Clock;

use crate::db::{self, Durability, Lock};
use crate::error::{Error, Result};
use crate::threads::{self, UpsertMode, UpsertOutcome};

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS events (
    seq   INTEGER PRIMARY KEY,
    at    INTEGER NOT NULL,
    by    TEXT NOT NULL,
    event TEXT NOT NULL
) STRICT;";

pub type Redactor = Arc<dyn Fn(&str) -> String + Send + Sync>;

pub trait Folded: Default + Clone + Send + 'static {
    type Event: Clone + Serialize + DeserializeOwned + Send + 'static;

    fn apply(&mut self, e: &Envelope<Self::Event>) -> Result<(), FoldError>;
    fn last(&self) -> Option<Seq>;

    fn project_items(&self, _envelope: &Envelope<Self::Event>, _out: &mut Vec<NewThreadItem>) {}

    fn hidden_command(_event: &Self::Event) -> Option<&str> {
        None
    }

    fn hidden_commands(&self) -> Vec<String> {
        Vec::new()
    }
}

fn action_thread_target(
    state: &ProjectState,
    action: &Action,
) -> Option<(ThreadKey, RunId, Option<TaskId>)> {
    let driver = match &action.request {
        Request::Tool { driver, .. }
        | Request::Command { driver, .. }
        | Request::Egress { driver, .. } => *driver,
        Request::EnvironmentHttp(op) => op.run,
        Request::Merge { task } => {
            state
                .drivers()
                .filter(|d| {
                    d.driver.agent == action.agent
                        && (d.task == Some(*task) || d.driver.task == Some(*task))
                })
                .max_by_key(|d| d.started)
                .or_else(|| {
                    state
                        .drivers()
                        .filter(|d| d.task == Some(*task) || d.driver.task == Some(*task))
                        .max_by_key(|d| d.started)
                })?
                .driver
                .id
        }
    };
    let rec = state.driver(driver);
    let agent = rec.map_or(action.agent, |r| r.driver.agent);
    let run = rec.map_or_else(|| RunId::from_driver(driver), |r| r.driver.run);
    let task = rec
        .and_then(|r| r.task.or(r.driver.task))
        .or(match &action.request {
            Request::Merge { task } => Some(*task),
            _ => None,
        });
    Some((ThreadKey::driver(agent, driver), run, task))
}

fn actor_parts(actor: Actor) -> (Option<AgentId>, String) {
    match actor {
        Actor::Agent(a) => (Some(a), a.to_string()),
        Actor::Builder => (None, "builder".into()),
        Actor::Daemon => (None, "daemon".into()),
    }
}

fn party_parts(party: Party) -> (Option<AgentId>, String) {
    match party {
        Party::Agent(a) => (Some(a), a.to_string()),
        Party::Builder => (None, "builder".into()),
    }
}

impl Folded for ProjectState {
    type Event = ProjectEvent;

    fn apply(&mut self, e: &Envelope<ProjectEvent>) -> Result<(), FoldError> {
        ProjectState::apply(self, e).map(drop)
    }

    fn last(&self) -> Option<Seq> {
        self.seq()
    }

    fn project_items(&self, envelope: &Envelope<ProjectEvent>, out: &mut Vec<NewThreadItem>) {
        match &envelope.event {
            ProjectEvent::ActionProposed(a) => {
                if let Some((key, run_id, task_id)) = action_thread_target(self, a) {
                    let mut item = NewThreadItem::for_run(
                        &key,
                        run_id,
                        format!("action:{}:seq:{}", a.id, envelope.seq.0),
                        envelope.at,
                        ItemBody::Action {
                            action: a.id,
                            brief: ActionBrief::of(&a.request),
                            steps: vec![ActionStep {
                                at: envelope.at,
                                step: Step::Proposed,
                            }],
                        },
                    );
                    item.task_id = task_id;
                    item.author = "x100".into();
                    item.visibility = Visibility::RunPrivate;
                    out.push(item);
                }
            }
            ProjectEvent::Action { action, event } => {
                if let Some(rec) = self.action(*action)
                    && let Some((key, run_id, task_id)) = action_thread_target(self, &rec.action)
                {
                    let mut item = NewThreadItem::for_run(
                        &key,
                        run_id,
                        format!("action:{}:seq:{}", rec.action.id, envelope.seq.0),
                        envelope.at,
                        ItemBody::Action {
                            action: rec.action.id,
                            brief: ActionBrief::of(&rec.action.request),
                            steps: vec![ActionStep {
                                at: envelope.at,
                                step: Step::of(event),
                            }],
                        },
                    );
                    item.task_id = task_id;
                    item.author = "x100".into();
                    item.visibility = Visibility::RunPrivate;
                    out.push(item);
                }
            }
            ProjectEvent::EvidenceRecorded(item) => {
                if let EvidenceKind::EnvironmentHttp(evidence) = &item.kind
                    && let Some(rec) = self.action(evidence.operation_id)
                    && let Some((key, run_id, task_id)) = action_thread_target(self, &rec.action)
                {
                    let mut action_item = NewThreadItem::for_run(
                        &key,
                        run_id,
                        format!("action:{}:seq:{}", rec.action.id, envelope.seq.0),
                        envelope.at,
                        ItemBody::Action {
                            action: rec.action.id,
                            brief: ActionBrief::of(&rec.action.request),
                            steps: vec![ActionStep {
                                at: envelope.at,
                                step: Step::EnvironmentHttp(Box::new(evidence.as_ref().clone())),
                            }],
                        },
                    );
                    action_item.task_id = task_id;
                    action_item.author = "x100".into();
                    action_item.visibility = Visibility::RunPrivate;
                    out.push(action_item);
                }
                let (agent_id, author) = party_parts(item.by);
                out.push(NewThreadItem::for_task(
                    item.task,
                    format!("evidence:{}", item.id),
                    agent_id,
                    author,
                    envelope.at,
                    ItemBody::Evidence {
                        evidence: item.id,
                        summary: item.summary.clone(),
                        file: item.file,
                    },
                ));
            }
            ProjectEvent::FileAdded(file) => {
                if let Some(ev) = &file.evidence {
                    let (agent_id, author) = actor_parts(envelope.by);
                    out.push(NewThreadItem::for_task(
                        ev.task,
                        format!("evidence_file:{}", file.id),
                        agent_id,
                        author,
                        envelope.at,
                        ItemBody::TaskNote {
                            kind: "evidence_file".into(),
                            text: format!("{} ({})", file.name, file.id),
                        },
                    ));
                }
            }
            ProjectEvent::TaskOpened { task, .. } => {
                let (agent_id, author) = party_parts(task.raised_by);
                out.push(NewThreadItem::for_task(
                    task.id,
                    format!("task_opened:{}", task.id),
                    agent_id,
                    author,
                    envelope.at,
                    ItemBody::TaskOpened {
                        title: task.title.clone(),
                        ask: task.ask.clone(),
                        attachments: task.attachments.clone(),
                    },
                ));
            }
            ProjectEvent::Task { task, event } => {
                let (agent_id, author) = actor_parts(envelope.by);
                match event {
                    TaskEvent::Reported(report) => {
                        out.push(NewThreadItem::for_task(
                            *task,
                            format!("task:{task}:report:{}", envelope.seq.0),
                            agent_id,
                            author,
                            envelope.at,
                            ItemBody::Report {
                                outcome: report.outcome.clone(),
                                summary: report.summary.clone(),
                                coverage: report.coverage.len(),
                            },
                        ));
                        let automatic = matches!(
                            report.outcome,
                            Outcome::Failed(
                                TaskFailure::DriverFailures(_) | TaskFailure::NoProgress { .. }
                            )
                        );
                        if !automatic
                            && self
                                .task(*task)
                                .and_then(|r| r.state.assignment())
                                .is_some_and(|a| a.delegator == Party::Builder)
                        {
                            let chief = self.project().map(|p| p.ceo);
                            let lead_author =
                                chief.map_or_else(|| "lead".into(), |c| c.to_string());
                            out.push(NewThreadItem::for_lead(
                                format!("lead_report:{task}:seq:{}", envelope.seq.0),
                                chief,
                                Some(*task),
                                lead_author,
                                envelope.at,
                                ItemBody::LeadReport {
                                    task: *task,
                                    seq: envelope.seq,
                                    outcome: report.outcome.clone(),
                                    summary: report.summary.clone(),
                                },
                            ));
                        }
                    }
                    TaskEvent::Reviewed(verdict) => {
                        out.push(NewThreadItem::for_task(
                            *task,
                            format!("task:{task}:review:{}", envelope.seq.0),
                            agent_id,
                            author,
                            envelope.at,
                            ItemBody::Review {
                                verdict: verdict.clone(),
                            },
                        ));
                    }
                    TaskEvent::ProgressNoted(progress) => {
                        out.push(NewThreadItem::for_task(
                            *task,
                            format!("task:{task}:progress:{}", envelope.seq.0),
                            agent_id,
                            author,
                            envelope.at,
                            ItemBody::Progress {
                                note: progress.note.clone(),
                                done: progress.done,
                            },
                        ));
                    }
                    TaskEvent::Cancelled { reason } => {
                        out.push(NewThreadItem::for_task(
                            *task,
                            format!("task:{task}:cancelled:{}", envelope.seq.0),
                            agent_id,
                            author,
                            envelope.at,
                            ItemBody::TaskNote {
                                kind: "cancelled".into(),
                                text: reason.clone(),
                            },
                        ));
                    }
                    TaskEvent::MergeFailed { conflict, .. } => {
                        out.push(NewThreadItem::for_task(
                            *task,
                            format!("task:{task}:merge_failed:{}", envelope.seq.0),
                            agent_id,
                            author,
                            envelope.at,
                            ItemBody::TaskNote {
                                kind: "merge_failed".into(),
                                text: conflict.clone(),
                            },
                        ));
                    }
                    TaskEvent::Merged { commit } => {
                        out.push(NewThreadItem::for_task(
                            *task,
                            format!("task:{task}:merged:{}", envelope.seq.0),
                            agent_id,
                            author,
                            envelope.at,
                            ItemBody::TaskNote {
                                kind: "merged".into(),
                                text: commit.0.clone(),
                            },
                        ));
                    }
                    _ => {}
                }
            }
            ProjectEvent::Commented(c) => {
                let (agent_id, author) = party_parts(c.by);
                let item_id = format!("comment:{}", c.id);
                let body = ItemBody::Post {
                    comment: c.id,
                    text: c.body.clone(),
                    in_reply_to: c.in_reply_to,
                    attachments: c.attachments.clone(),
                    mentions: c.mentions.clone(),
                    evidence: c.evidence.clone(),
                    line: c.at.clone(),
                };
                match &c.on {
                    Target::Task(task) => {
                        out.push(NewThreadItem::for_task(
                            *task,
                            item_id,
                            agent_id,
                            author,
                            envelope.at,
                            body,
                        ));
                    }
                    Target::Spec(_) | Target::SpecItem { .. } => {
                        out.push(NewThreadItem::for_spec(
                            c.on.to_string(),
                            item_id,
                            agent_id,
                            author,
                            envelope.at,
                            body,
                        ));
                    }
                    Target::File(file) => {
                        if let Some(ev) = self.file(*file).and_then(|f| f.file.evidence.as_ref()) {
                            out.push(NewThreadItem::for_task(
                                ev.task,
                                item_id,
                                agent_id,
                                author,
                                envelope.at,
                                body,
                            ));
                        } else {
                            out.push(NewThreadItem {
                                thread: file.to_string(),
                                thread_kind: ThreadKind::Task,
                                item_id,
                                run_id: None,
                                driver_id: None,
                                parent_call: None,
                                agent_id,
                                task_id: None,
                                turn: None,
                                author,
                                at: envelope.at,
                                visibility: Visibility::Shared,
                                streaming: false,
                                read_state: None,
                                body,
                            });
                        }
                    }
                }
            }
            ProjectEvent::MessageSent(m) => match m.route {
                Route::BuilderToCeo | Route::CeoToBuilder | Route::DaemonToBuilder => {
                    let chief = self.project().map(|p| p.ceo);
                    let (agent_id, author) = match m.route {
                        Route::BuilderToCeo => (None, "builder".into()),
                        Route::CeoToBuilder => (
                            chief,
                            chief.map_or_else(|| "lead".into(), |c| c.to_string()),
                        ),
                        Route::DaemonToBuilder => (None, "daemon".into()),
                        _ => unreachable!(),
                    };
                    out.push(NewThreadItem::for_lead(
                        format!("message:{}", m.id),
                        agent_id,
                        None,
                        author,
                        envelope.at,
                        ItemBody::LeadMessage {
                            message: m.id,
                            route: m.route,
                            text: m.body.clone(),
                            attachments: m.attachments.clone(),
                            in_reply_to: m.in_reply_to,
                            question: m.question.clone(),
                        },
                    ));
                }
                Route::BuilderToAgent { to } => {
                    if let Some(driver) = self
                        .drivers()
                        .filter(|d| d.driver.agent == to)
                        .max_by_key(|d| (d.state.is_live(), d.started))
                    {
                        let key = ThreadKey::driver(to, driver.driver.id);
                        let mut item = NewThreadItem::for_run(
                            &key,
                            driver.driver.run,
                            format!("message:{}", m.id),
                            envelope.at,
                            ItemBody::LeadMessage {
                                message: m.id,
                                route: m.route,
                                text: m.body.clone(),
                                attachments: m.attachments.clone(),
                                in_reply_to: m.in_reply_to,
                                question: m.question.clone(),
                            },
                        );
                        item.task_id = driver.task.or(driver.driver.task);
                        item.author = "builder".into();
                        out.push(item);
                    }
                }
                Route::Between { from, to } => {
                    if let Some(driver) = self
                        .drivers()
                        .filter(|d| d.driver.agent == to)
                        .max_by_key(|d| (d.state.is_live(), d.started))
                    {
                        let key = ThreadKey::driver(to, driver.driver.id);
                        let mut item = NewThreadItem::for_run(
                            &key,
                            driver.driver.run,
                            format!("message:{}", m.id),
                            envelope.at,
                            ItemBody::Input {
                                kind: x100_core::thread::InputKind::Steer,
                                text: m.body.clone(),
                                inbox: Vec::new(),
                            },
                        );
                        item.task_id = driver.task.or(driver.driver.task);
                        item.author = from.to_string();
                        out.push(item);
                    }
                }
            },
            _ => {}
        }
    }

    fn hidden_command(event: &ProjectEvent) -> Option<&str> {
        match event {
            ProjectEvent::ObjectiveSet { objective, .. } if !objective.command.is_empty() => {
                Some(&objective.command)
            }
            _ => None,
        }
    }

    fn hidden_commands(&self) -> Vec<String> {
        self.objective()
            .map(|o| o.objective.command.clone())
            .filter(|c| !c.is_empty())
            .into_iter()
            .collect()
    }
}

impl Folded for DaemonState {
    type Event = DaemonEvent;

    fn apply(&mut self, e: &Envelope<DaemonEvent>) -> Result<(), FoldError> {
        DaemonState::apply(self, e).map(drop)
    }

    fn last(&self) -> Option<Seq> {
        self.seq()
    }
}

pub type ProjectLog = EventLog<ProjectState>;
pub type DaemonLog = EventLog<DaemonState>;

pub type Follow<E> = UnboundedReceiver<Envelope<E>>;

pub struct EventLog<S: Folded> {
    inner: Arc<Inner<S>>,
}

impl<S: Folded> Clone for EventLog<S> {
    fn clone(&self) -> Self {
        Self {
            inner: self.inner.clone(),
        }
    }
}

struct Inner<S: Folded> {
    clock: Arc<dyn Clock>,
    shared: Mutex<Shared<S>>,
    reader: Mutex<Connection>,
    _lock: Lock,
}

pub(crate) struct Shared<S: Folded> {
    pub(crate) conn: Connection,
    pub(crate) state: S,
    pub(crate) followers: Vec<UnboundedSender<Envelope<S::Event>>>,
    pub(crate) next_pos: HashMap<String, u64>,
    pub(crate) thread_followers: HashMap<String, Vec<UnboundedSender<ThreadItem>>>,
    pub(crate) agent_followers: HashMap<AgentId, Vec<UnboundedSender<(Pos, ThreadItem)>>>,
    pub(crate) redactor: Option<Redactor>,
    pub(crate) fault_between_item_and_event: bool,
    pub(crate) has_threads: bool,
}

impl<S: Folded> EventLog<S> {
    pub fn open(path: &Path, clock: Arc<dyn Clock>) -> Result<Self> {
        Self::open_inner(path, clock, false)
    }

    pub(crate) fn open_with_threads(path: &Path, clock: Arc<dyn Clock>) -> Result<Self> {
        Self::open_inner(path, clock, true)
    }

    fn open_inner(path: &Path, clock: Arc<dyn Clock>, with_threads: bool) -> Result<Self> {
        let lock = Lock::take(path.with_extension("lock"))?;
        let conn = db::connect(path, Durability::Full)?;
        db::migrate(&conn, "events", SCHEMA)?;
        if with_threads {
            db::migrate(&conn, "thread_items", threads::SCHEMA)?;
        }
        let state = fold_stored::<S>(&conn)?;
        let reader = db::connect_readonly(path)?;
        Ok(Self {
            inner: Arc::new(Inner {
                clock,
                shared: Mutex::new(Shared {
                    conn,
                    state,
                    followers: Vec::new(),
                    next_pos: HashMap::new(),
                    thread_followers: HashMap::new(),
                    agent_followers: HashMap::new(),
                    redactor: None,
                    fault_between_item_and_event: false,
                    has_threads: with_threads,
                }),
                reader: Mutex::new(reader),
                _lock: lock,
            }),
        })
    }

    pub(crate) fn shared(&self) -> MutexGuard<'_, Shared<S>> {
        self.inner.shared.lock().expect("event log lock poisoned")
    }

    pub(crate) fn reader(&self) -> MutexGuard<'_, Connection> {
        self.inner.reader.lock().expect("reader lock poisoned")
    }

    pub(crate) fn set_redactor(&self, redactor: Redactor) {
        self.shared().redactor = Some(redactor);
    }

    pub(crate) fn inject_fault_between_item_and_event(&self) {
        self.shared().fault_between_item_and_event = true;
    }

    pub(crate) fn total_changes(&self) -> u64 {
        self.shared().conn.total_changes()
    }

    pub fn append(&self, by: Actor, event: S::Event) -> Result<Envelope<S::Event>> {
        let mut done = self.append_all(vec![(by, event)])?;
        Ok(done.pop().expect("one event in, one out"))
    }

    pub fn append_all(&self, events: Vec<(Actor, S::Event)>) -> Result<Vec<Envelope<S::Event>>> {
        let (envelopes, _) = self.commit_with_items(events, Vec::new())?;
        Ok(envelopes)
    }

    #[allow(clippy::type_complexity)]
    pub(crate) fn commit_with_items(
        &self,
        events: Vec<(Actor, S::Event)>,
        items: Vec<NewThreadItem>,
    ) -> Result<(Vec<Envelope<S::Event>>, Vec<(UpsertOutcome, ThreadItem)>)> {
        let mut sh = self.shared();
        let first = sh.state.last().map_or(1, |s| s.0 + 1);
        let envelopes: Vec<_> = events
            .into_iter()
            .zip(first..)
            .map(|((by, event), seq)| Envelope {
                seq: Seq(seq),
                at: self.inner.clock.now(),
                by,
                event,
            })
            .collect();
        let mut projected = Vec::new();
        for envelope in &envelopes {
            if let Err(e) = sh.state.apply(envelope) {
                sh.state = fold_stored(&sh.conn)?;
                return Err(Error::Rejected(Box::new(e)));
            }
            if sh.has_threads {
                sh.state.project_items(envelope, &mut projected);
            }
        }
        let all_items: Vec<NewThreadItem> = items.into_iter().chain(projected).collect();
        let hidden = sh.state.hidden_commands();
        let redactor = sh.redactor.clone();
        let has_threads = sh.has_threads;
        let fault = std::mem::take(&mut sh.fault_between_item_and_event);
        let mut local_next = HashMap::new();
        let written = {
            let Shared { conn, next_pos, .. } = &mut *sh;
            let commit_result = (|| -> Result<Vec<(UpsertOutcome, u64, ThreadItem)>> {
                let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
                let mut results = Vec::with_capacity(all_items.len());
                if has_threads {
                    for item in all_items {
                        let out = threads::upsert_in_tx(
                            &tx,
                            next_pos,
                            &mut local_next,
                            item,
                            UpsertMode::InsertOrFinalize,
                            redactor.as_ref(),
                            &hidden,
                        )?;
                        results.push(out);
                    }
                }
                if fault {
                    return Err(Error::InjectedFault(
                        "fault injected between item write and event commit".into(),
                    ));
                }
                for e in &envelopes {
                    let by = serde_json::to_string(&e.by).expect("an actor serialises");
                    let event = serde_json::to_string(&e.event).expect("an event serialises");
                    tx.execute(
                        "INSERT INTO events (seq, at, by, event) VALUES (?1, ?2, ?3, ?4)",
                        params![e.seq.0 as i64, e.at.as_millis() as i64, by, event],
                    )?;
                }
                if has_threads {
                    for e in &envelopes {
                        if let Some(cmd) = S::hidden_command(&e.event) {
                            threads::scrub_hidden_in_tx(&tx, cmd)?;
                        }
                    }
                }
                tx.commit()?;
                Ok(results)
            })();
            match commit_result {
                Ok(r) => r,
                Err(e) => {
                    sh.state = fold_stored(&sh.conn)?;
                    return Err(e);
                }
            }
        };
        for (thread, next) in local_next {
            sh.next_pos.insert(thread, next);
        }
        for envelope in &envelopes {
            sh.followers.retain(|f| f.send(envelope.clone()).is_ok());
        }
        let mut out_items = Vec::with_capacity(written.len());
        for (outcome, rowid, item) in written {
            if !matches!(outcome, UpsertOutcome::Duplicate(_)) {
                sh.notify_item(rowid, &item);
            }
            out_items.push((outcome, item));
        }
        Ok((envelopes, out_items))
    }

    pub fn last(&self) -> Option<Seq> {
        self.shared().state.last()
    }

    pub fn state(&self) -> S {
        self.shared().state.clone()
    }

    pub fn with_state<R>(&self, f: impl FnOnce(&S) -> R) -> R {
        f(&self.shared().state)
    }

    pub fn read_after(&self, after: Option<Seq>, limit: usize) -> Result<Vec<Envelope<S::Event>>> {
        read::<S::Event>(&self.shared().conn, Dir::After(after), limit)
    }

    pub fn read_before(
        &self,
        before: Option<Seq>,
        limit: usize,
    ) -> Result<Vec<Envelope<S::Event>>> {
        read::<S::Event>(&self.shared().conn, Dir::Before(before), limit)
    }

    pub fn matching(
        &self,
        terms: &[&str],
        before: Option<Seq>,
        limit: usize,
    ) -> Result<Vec<Envelope<S::Event>>> {
        let mut sql = String::from("SELECT seq, at, by, event FROM events WHERE seq < ?1");
        let mut args: Vec<String> = Vec::new();
        for (i, term) in terms.iter().enumerate() {
            let json = serde_json::to_string(term).expect("a string serialises");
            let json = &json[1..json.len() - 1];
            let like = json
                .replace('\\', "\\\\")
                .replace('%', "\\%")
                .replace('_', "\\_");
            sql.push_str(&format!(" AND event LIKE ?{} ESCAPE '\\'", i + 3));
            args.push(format!("%{like}%"));
        }
        sql.push_str(" ORDER BY seq DESC LIMIT ?2");
        let sh = self.shared();
        let mut stmt = sh.conn.prepare(&sql)?;
        let mut params: Vec<rusqlite::types::Value> = vec![
            before.map_or(i64::MAX, |s| s.0 as i64).into(),
            (limit as i64).into(),
        ];
        params.extend(args.into_iter().map(Into::into));
        let rows = stmt.query_map(rusqlite::params_from_iter(params), |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
            ))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (seq, at, by, event) = row?;
            let bad = |source| Error::Undecodable {
                table: "events",
                row: seq as u64,
                source,
            };
            out.push(Envelope {
                seq: Seq(seq as u64),
                at: x100_core::time::Timestamp::from_millis(at as u64),
                by: serde_json::from_str(&by).map_err(bad)?,
                event: serde_json::from_str(&event).map_err(bad)?,
            });
        }
        Ok(out)
    }

    pub fn snapshot_and_follow(&self) -> (S, Follow<S::Event>) {
        let mut sh = self.shared();
        let (tx, rx) = unbounded_channel();
        sh.followers.push(tx);
        (sh.state.clone(), rx)
    }

    pub fn follow_after(&self, after: Option<Seq>) -> Result<Follow<S::Event>> {
        let mut sh = self.shared();
        let (tx, rx) = unbounded_channel();
        let mut from = after;
        loop {
            let page = read::<S::Event>(&sh.conn, Dir::After(from), 1000)?;
            let Some(last) = page.last().map(|e| e.seq) else {
                break;
            };
            from = Some(last);
            for e in page {
                let _ = tx.send(e);
            }
        }
        sh.followers.push(tx);
        Ok(rx)
    }
}

impl<S: Folded> Shared<S> {
    pub(crate) fn notify_item(&mut self, rowid: u64, item: &ThreadItem) {
        if let Some(fs) = self.thread_followers.get_mut(&item.thread) {
            fs.retain(|f| f.send(item.clone()).is_ok());
        }
        if item.thread_kind == ThreadKind::Run
            && let Some(agent) = item.agent_id
            && let Some(fs) = self.agent_followers.get_mut(&agent)
        {
            fs.retain(|f| f.send((Pos(rowid), item.clone())).is_ok());
        }
    }
}

enum Dir {
    After(Option<Seq>),
    Before(Option<Seq>),
}

fn read<E: DeserializeOwned>(
    conn: &Connection,
    dir: Dir,
    limit: usize,
) -> Result<Vec<Envelope<E>>> {
    let (sql, bound) = match dir {
        Dir::After(a) => (
            "SELECT seq, at, by, event FROM events WHERE seq > ?1 ORDER BY seq ASC LIMIT ?2",
            a.map_or(0, |s| s.0) as i64,
        ),
        Dir::Before(b) => (
            "SELECT seq, at, by, event FROM events WHERE seq < ?1 ORDER BY seq DESC LIMIT ?2",
            b.map_or(i64::MAX, |s| s.0 as i64),
        ),
    };
    let mut stmt = conn.prepare_cached(sql)?;
    let rows = stmt.query_map(params![bound, limit as i64], |r| {
        Ok((
            r.get::<_, i64>(0)?,
            r.get::<_, i64>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, String>(3)?,
        ))
    })?;
    let mut out = Vec::new();
    for row in rows {
        let (seq, at, by, event) = row?;
        let bad = |source| Error::Undecodable {
            table: "events",
            row: seq as u64,
            source,
        };
        out.push(Envelope {
            seq: Seq(seq as u64),
            at: x100_core::time::Timestamp::from_millis(at as u64),
            by: serde_json::from_str(&by).map_err(bad)?,
            event: serde_json::from_str(&event).map_err(bad)?,
        });
    }
    Ok(out)
}

fn fold_stored<S: Folded>(conn: &Connection) -> Result<S> {
    let mut state = S::default();
    let mut from = None;
    loop {
        let page = read::<S::Event>(conn, Dir::After(from), 1000)?;
        let Some(last) = page.last().map(|e| e.seq) else {
            return Ok(state);
        };
        from = Some(last);
        for e in &page {
            state.apply(e).map_err(|e| Error::Corrupt(Box::new(e)))?;
        }
    }
}
