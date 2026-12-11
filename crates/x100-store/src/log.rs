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
use x100_core::fold::{DaemonState, FoldError, ProjectState, Waiting, WaitingKind};
use x100_core::id::{AgentId, RunId, TaskId};
use x100_core::message::Route;
use x100_core::need::{How, Settled};
use x100_core::party::{Actor, Party};
use x100_core::run::{Lease, LeaseEvent, RunEvent};
use x100_core::task::{Outcome, Report, TaskEvent, TaskFailure};
use x100_core::thread::{
    ActionBrief, ActionStep, ItemBody, NewThreadItem, Step, ThreadItem, ThreadKey, Visibility,
    steer_item_id,
};
use x100_core::time::{Clock, Timestamp};

use crate::db::{self, Durability, Lock};
use crate::error::{Error, Result};
use crate::needs::{self, Cards};
use crate::threads::{self, UpsertOutcome};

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

    fn read_mark(&self, _event: &Self::Event) -> Option<(String, String)> {
        None
    }

    fn needs(&self) -> Vec<Waiting> {
        Vec::new()
    }

    fn settled(
        &self,
        _kind: &WaitingKind,
        _envelopes: &[Envelope<Self::Event>],
        at: Timestamp,
    ) -> Settled {
        Settled {
            at,
            by: Actor::Daemon,
            how: How::Cleared,
        }
    }
}

fn action_thread_target(
    state: &ProjectState,
    action: &Action,
) -> Option<(ThreadKey, Lease, Option<TaskId>)> {
    let lease = match &action.request {
        Request::Tool { lease, .. }
        | Request::Command { lease, .. }
        | Request::Egress { lease, .. } => *lease,
        Request::EnvironmentHttp(op) => op.lease,
        Request::Merge { run, task } => {
            let on = |d: &&x100_core::fold::LeaseRecord| match task {
                Some(t) => d.task == Some(*t) || d.run.task == Some(*t),
                None => d.run.id == *run,
            };
            state
                .leases()
                .filter(|d| d.run.agent == action.agent && (task.is_none() || on(d)))
                .max_by_key(|d| d.started)
                .or_else(|| state.leases().filter(on).max_by_key(|d| d.started))?
                .lease
        }
    };
    let rec = state.lease(lease);
    let agent = rec.map_or(action.agent, |r| r.run.agent);
    let task = rec
        .and_then(|r| r.task.or(r.run.task))
        .or(match &action.request {
            Request::Merge { task, .. } => *task,
            _ => None,
        });
    Some((ThreadKey::run(agent, lease.run), lease, task))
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

fn action_item(
    state: &ProjectState,
    action: &Action,
    envelope: &Envelope<ProjectEvent>,
    step: Step,
) -> Option<NewThreadItem> {
    let (key, lease, task_id) = action_thread_target(state, action)?;
    let mut item = NewThreadItem::for_run(
        &key,
        lease,
        lease.run,
        format!("action:{}:seq:{}", action.id, envelope.seq.0),
        envelope.at,
        ItemBody::Action {
            action: action.id,
            brief: ActionBrief::of(&action.request),
            steps: vec![ActionStep {
                at: envelope.at,
                step,
            }],
        },
    );
    item.task_id = task_id;
    item.author = "x100".into();
    item.visibility = Visibility::RunPrivate;
    Some(item)
}

fn task_items(
    state: &ProjectState,
    envelope: &Envelope<ProjectEvent>,
    task: TaskId,
    event: &TaskEvent,
    out: &mut Vec<NewThreadItem>,
) {
    let (agent_id, author) = actor_parts(envelope.by);
    let item = |kind: &str, body: ItemBody| {
        NewThreadItem::for_task(
            task,
            format!("task:{task}:{kind}:{}", envelope.seq.0),
            agent_id,
            author.clone(),
            envelope.at,
            body,
        )
    };
    let note = |kind: &str, text: &str| {
        item(
            kind,
            ItemBody::TaskNote {
                kind: kind.into(),
                text: text.to_owned(),
            },
        )
    };
    match event {
        TaskEvent::Reported(report) => {
            out.push(item(
                "report",
                ItemBody::Report {
                    outcome: report.outcome.clone(),
                    summary: report.summary.clone(),
                    coverage: report.coverage.len(),
                },
            ));
            out.extend(lead_report(state, envelope, task, report));
        }
        TaskEvent::Reviewed(verdict) => out.push(item(
            "review",
            ItemBody::Review {
                verdict: verdict.clone(),
            },
        )),
        TaskEvent::ProgressNoted(progress) => out.push(item(
            "progress",
            ItemBody::Progress {
                note: progress.note.clone(),
                done: progress.done,
            },
        )),
        TaskEvent::Cancelled { reason } => out.push(note("cancelled", reason)),
        TaskEvent::MergeFailed { conflict, .. } => out.push(note("merge_failed", conflict)),
        TaskEvent::Merged { commit } => out.push(note("merged", &commit.0)),
        _ => {}
    }
}

fn cannot_see(
    state: &ProjectState,
    envelope: &Envelope<ProjectEvent>,
    run: RunId,
    what: &str,
) -> Option<NewThreadItem> {
    let (agent, task) = state
        .run(run)
        .and_then(|r| Some((r.run.agent, r.run.task?)))?;
    Some(NewThreadItem::for_task(
        task,
        format!("cannot_see:{run}:seq:{}", envelope.seq.0),
        Some(agent),
        agent.to_string(),
        envelope.at,
        ItemBody::CannotSee {
            task,
            run,
            what: what.to_owned(),
        },
    ))
}

fn lead_report(
    state: &ProjectState,
    envelope: &Envelope<ProjectEvent>,
    task: TaskId,
    report: &Report,
) -> Option<NewThreadItem> {
    let automatic = matches!(
        report.outcome,
        Outcome::Failed(TaskFailure::ConnectionFailures(_) | TaskFailure::NoProgress { .. })
    );
    let from_builder = state
        .task(task)
        .and_then(|r| r.state.assignment())
        .is_some_and(|a| a.delegator == Party::Builder);
    if automatic || !from_builder {
        return None;
    }
    let project_lead = state.project().map(|p| p.lead);
    Some(NewThreadItem::for_lead(
        format!("lead_report:{task}:seq:{}", envelope.seq.0),
        project_lead,
        Some(task),
        project_lead.map_or_else(|| "lead".into(), |c| c.to_string()),
        envelope.at,
        ItemBody::LeadReport {
            task,
            seq: envelope.seq,
            outcome: report.outcome.clone(),
            summary: report.summary.clone(),
        },
    ))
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
                out.extend(action_item(self, a, envelope, Step::Proposed));
            }
            ProjectEvent::Action { action, event } => {
                if let Some(rec) = self.action(*action) {
                    out.extend(action_item(self, &rec.action, envelope, Step::of(event)));
                }
            }
            ProjectEvent::EvidenceRecorded(item) => {
                if let EvidenceKind::EnvironmentHttp(evidence) = &item.kind
                    && let Some(rec) = self.action(evidence.operation_id)
                {
                    let step = Step::EnvironmentHttp(Box::new(evidence.as_ref().clone()));
                    out.extend(action_item(self, &rec.action, envelope, step));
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
            ProjectEvent::Task { task, event } => task_items(self, envelope, *task, event, out),
            ProjectEvent::Commented(c) => {
                let task = match &c.on {
                    Target::Task(task) => Some(*task),
                    Target::File(file) => self
                        .file(*file)
                        .and_then(|f| f.file.evidence.as_ref())
                        .map(|ev| ev.task),
                };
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
                if let Some(task) = task {
                    out.push(NewThreadItem::for_task(
                        task,
                        item_id,
                        agent_id,
                        author,
                        envelope.at,
                        body,
                    ));
                }
            }
            ProjectEvent::Run {
                run,
                event: RunEvent::CannotSee { what },
            } => out.extend(cannot_see(self, envelope, *run, what)),
            ProjectEvent::MessageSent(m) => {
                let project_lead = self.project().map(|p| p.lead);
                let (agent_id, author) = match m.route {
                    Route::BuilderToLead => (None, "builder".into()),
                    Route::LeadToBuilder => (
                        project_lead,
                        project_lead.map_or_else(|| "lead".into(), |c| c.to_string()),
                    ),
                    Route::DaemonToBuilder => (None, "daemon".into()),
                    Route::BuilderToAgent { .. } | Route::Between { .. } => return,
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
            _ => {}
        }
    }

    fn read_mark(&self, event: &ProjectEvent) -> Option<(String, String)> {
        let ProjectEvent::Lease {
            lease,
            event: LeaseEvent::SteerRead { items },
        } = event
        else {
            return None;
        };
        let agent = self.lease(*lease)?.run.agent;
        let thread = ThreadKey::run(agent, lease.run).to_string();
        Some((thread, steer_item_id(*lease, *items.first()?)))
    }

    fn needs(&self) -> Vec<Waiting> {
        self.waiting()
    }

    fn settled(
        &self,
        kind: &WaitingKind,
        envelopes: &[Envelope<ProjectEvent>],
        at: Timestamp,
    ) -> Settled {
        x100_core::need::settled(kind, envelopes, at)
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
    pub(crate) redactor: Option<Redactor>,
    #[cfg(feature = "testing")]
    pub(crate) fault_between_item_and_event: bool,
    pub(crate) has_threads: bool,
    needs: Option<Cards>,
}

pub type Committed<E> = (Vec<Envelope<E>>, Vec<(UpsertOutcome, ThreadItem)>);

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
                    redactor: None,
                    #[cfg(feature = "testing")]
                    fault_between_item_and_event: false,
                    has_threads: with_threads,
                    needs: None,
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

    #[cfg(feature = "testing")]
    pub fn inject_fault_between_item_and_event(&self) {
        self.shared().fault_between_item_and_event = true;
    }

    #[cfg(feature = "testing")]
    pub fn total_changes(&self) -> u64 {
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

    pub fn commit_with_items(
        &self,
        events: Vec<(Actor, S::Event)>,
        items: Vec<NewThreadItem>,
    ) -> Result<Committed<S::Event>> {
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
        let items: Vec<NewThreadItem> = items.into_iter().chain(projected).collect();
        let sync = !envelopes.is_empty();
        let written = self.write(&mut sh, &envelopes, items, sync)?;
        Ok((envelopes, written))
    }

    pub fn set_outside_needs(&self, outside: Vec<Waiting>) -> Result<()> {
        let mut sh = self.shared();
        if !sh.has_threads {
            return Ok(());
        }
        let Shared { conn, needs, .. } = &mut *sh;
        let cards = match needs {
            Some(cards) => cards,
            None => needs.insert(needs::load(conn)?),
        };
        if cards.outside == outside {
            return Ok(());
        }
        cards.outside = outside;
        self.write(&mut sh, &[], Vec::new(), true)?;
        Ok(())
    }

    fn write(
        &self,
        sh: &mut Shared<S>,
        envelopes: &[Envelope<S::Event>],
        mut items: Vec<NewThreadItem>,
        sync: bool,
    ) -> Result<Vec<(UpsertOutcome, ThreadItem)>> {
        if sync && sh.has_threads {
            let at = envelopes.last().map_or_else(|| self.now(), |e| e.at);
            let Shared {
                conn, state, needs, ..
            } = &mut *sh;
            let cards = match needs {
                Some(cards) => cards,
                None => needs.insert(needs::load(conn)?),
            };
            items.extend(needs::sync(cards, state, envelopes, at));
        }
        let mut local_next = HashMap::new();
        let written = match write_commit(sh, envelopes, items, &mut local_next) {
            Ok(written) => written,
            Err(e) => {
                sh.state = fold_stored(&sh.conn)?;
                sh.needs = None;
                return Err(e);
            }
        };
        for (thread, next) in local_next {
            sh.next_pos.insert(thread, next);
        }
        for envelope in envelopes {
            sh.followers.retain(|f| f.send(envelope.clone()).is_ok());
        }
        for (outcome, item) in &written {
            if !matches!(outcome, UpsertOutcome::Duplicate(_)) {
                sh.notify_item(item);
            }
        }
        Ok(written)
    }

    pub fn last(&self) -> Option<Seq> {
        self.shared().state.last()
    }

    pub fn now(&self) -> x100_core::time::Timestamp {
        self.inner.clock.now()
    }

    pub fn state(&self) -> S {
        self.shared().state.clone()
    }

    pub fn with_state<R>(&self, f: impl FnOnce(&S) -> R) -> R {
        f(&self.shared().state)
    }

    pub fn read_after(&self, after: Option<Seq>, limit: usize) -> Result<Vec<Envelope<S::Event>>> {
        read::<S::Event>(&self.reader(), Dir::After(after), limit)
    }

    pub fn read_before(
        &self,
        before: Option<Seq>,
        limit: usize,
    ) -> Result<Vec<Envelope<S::Event>>> {
        read::<S::Event>(&self.reader(), Dir::Before(before), limit)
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
        let conn = self.reader();
        let mut stmt = conn.prepare(&sql)?;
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
    pub(crate) fn notify_item(&mut self, item: &ThreadItem) {
        if let Some(fs) = self.thread_followers.get_mut(&item.thread) {
            fs.retain(|f| f.send(item.clone()).is_ok());
        }
    }
}

fn write_commit<S: Folded>(
    sh: &mut Shared<S>,
    envelopes: &[Envelope<S::Event>],
    items: Vec<NewThreadItem>,
    local_next: &mut HashMap<String, u64>,
) -> Result<Vec<(UpsertOutcome, ThreadItem)>> {
    #[cfg(feature = "testing")]
    let fault = std::mem::take(&mut sh.fault_between_item_and_event);
    let Shared {
        conn,
        next_pos,
        redactor,
        has_threads,
        state,
        ..
    } = sh;
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let mut written = Vec::with_capacity(items.len());
    for item in items {
        let out = threads::upsert_in_tx(&tx, next_pos, local_next, item, redactor.as_ref())?;
        written.push(out);
    }
    #[cfg(feature = "testing")]
    if fault {
        return Err(Error::InjectedFault(
            "fault injected between item write and event commit".into(),
        ));
    }
    for e in envelopes {
        let by = serde_json::to_string(&e.by).expect("an actor serialises");
        let event = serde_json::to_string(&e.event).expect("an event serialises");
        tx.execute(
            "INSERT INTO events (seq, at, by, event) VALUES (?1, ?2, ?3, ?4)",
            params![e.seq.0 as i64, e.at.as_millis() as i64, by, event],
        )?;
    }
    if *has_threads {
        for (thread, item_id) in envelopes.iter().filter_map(|e| state.read_mark(&e.event)) {
            written.extend(threads::mark_read_in_tx(&tx, &thread, &item_id)?);
        }
    }
    tx.commit()?;
    Ok(written)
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
