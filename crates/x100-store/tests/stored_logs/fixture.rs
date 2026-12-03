//! A stored-log fixture: the rows a daemon stored, as JSON lines, and the facts the build that
//! stored them folded from them. `stored_logs.rs` replays every fixture through today's code, and
//! `examples/save_stored_log.rs` makes one from a daemon's data directory with the current build.
//!
//! A fixture directory mirrors a daemon's data directory:
//!
//! ```text
//! daemon.jsonl                     the daemon's log: {"seq","at","by","event"} per row
//! projects/<id>/events.jsonl       a project's log, the same columns
//! projects/<id>/transcript.jsonl   {"agent","pos","entry"} per row
//! projects/<id>/terminal.jsonl     {"driver","pos","chunk"} per row, when there are any
//! facts.json                       what the writing build folded from the rows above
//! ```
//!
//! `by`, `event`, `entry` and `chunk` are the stored text itself, unparsed, so a fixture replays
//! exactly what was stored.

#![allow(dead_code)]

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use rusqlite::{Connection, params};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;
use serde_json::{Map, Value, json};
use x100_core::event::{DaemonEvent, ProjectEvent};
use x100_core::fold::{DaemonState, ProjectState};
use x100_core::id::{AgentId, DriverId};
use x100_core::party::Actor;
use x100_core::terminal::Chunk;
use x100_core::time::{FakeClock, Timestamp};
use x100_core::transcript::Entry;
use x100_store::{ProjectStore, Terminals, Transcripts, open_daemon_log, project_dir};

pub const FACTS: &str = "facts.json";

/// One stored row of any of the three tables. `key` is the agent or driver for the transcript and
/// terminal tables, `body` the stored JSON.
struct Row {
    key: Option<String>,
    pos: i64,
    at: Option<i64>,
    by: Option<String>,
    body: String,
}

#[derive(Serialize, Deserialize)]
struct EventLine<'a> {
    seq: i64,
    at: i64,
    #[serde(borrow)]
    by: &'a RawValue,
    #[serde(borrow)]
    event: &'a RawValue,
}

#[derive(Serialize, Deserialize)]
struct TranscriptLine<'a> {
    agent: String,
    pos: i64,
    #[serde(borrow)]
    entry: &'a RawValue,
}

#[derive(Serialize, Deserialize)]
struct TerminalLine<'a> {
    driver: String,
    pos: i64,
    #[serde(borrow)]
    chunk: &'a RawValue,
}

/// A table of a store, how its rows are read and written, and the fixture file that holds them.
#[derive(Clone, Copy)]
enum Table {
    Events,
    Transcript,
    Terminal,
}

impl Table {
    fn file(self) -> &'static str {
        match self {
            Table::Events => "events.jsonl",
            Table::Transcript => "transcript.jsonl",
            Table::Terminal => "terminal.jsonl",
        }
    }

    fn select(self) -> &'static str {
        match self {
            Table::Events => "SELECT NULL, seq, at, by, event FROM events ORDER BY seq",
            Table::Transcript => {
                "SELECT agent, pos, NULL, NULL, entry FROM transcript ORDER BY agent, pos"
            }
            Table::Terminal => {
                "SELECT driver, pos, NULL, NULL, chunk FROM terminal ORDER BY driver, pos"
            }
        }
    }

    fn read(self, conn: &Connection) -> Vec<Row> {
        let mut stmt = conn.prepare(self.select()).expect("a stored table");
        stmt.query_map([], |r| {
            Ok(Row {
                key: r.get(0)?,
                pos: r.get(1)?,
                at: r.get(2)?,
                by: r.get(3)?,
                body: r.get(4)?,
            })
        })
        .expect("rows")
        .map(|r| r.expect("a row"))
        .collect()
    }

    fn line(self, row: &Row) -> String {
        let raw = |s: &str| RawValue::from_string(s.to_owned()).expect("stored JSON");
        let body = raw(&row.body);
        let text = match self {
            Table::Events => {
                let by = raw(row.by.as_deref().expect("an event has its actor"));
                serde_json::to_string(&EventLine {
                    seq: row.pos,
                    at: row.at.expect("an event has its time"),
                    by: &by,
                    event: &body,
                })
            }
            Table::Transcript => serde_json::to_string(&TranscriptLine {
                agent: row.key.clone().expect("a transcript row has its agent"),
                pos: row.pos,
                entry: &body,
            }),
            Table::Terminal => serde_json::to_string(&TerminalLine {
                driver: row.key.clone().expect("a terminal row has its driver"),
                pos: row.pos,
                chunk: &body,
            }),
        };
        text.expect("a line serialises")
    }

    fn insert(self, conn: &Connection, line: &str) {
        let done = match self {
            Table::Events => {
                let l: EventLine = serde_json::from_str(line).expect("an event line");
                conn.execute(
                    "INSERT INTO events (seq, at, by, event) VALUES (?1, ?2, ?3, ?4)",
                    params![l.seq, l.at, l.by.get(), l.event.get()],
                )
            }
            Table::Transcript => {
                let l: TranscriptLine = serde_json::from_str(line).expect("a transcript line");
                conn.execute(
                    "INSERT INTO transcript (agent, pos, entry) VALUES (?1, ?2, ?3)",
                    params![l.agent, l.pos, l.entry.get()],
                )
            }
            Table::Terminal => {
                let l: TerminalLine = serde_json::from_str(line).expect("a terminal line");
                conn.execute(
                    "INSERT INTO terminal (driver, pos, chunk) VALUES (?1, ?2, ?3)",
                    params![l.driver, l.pos, l.chunk.get()],
                )
            }
        };
        done.expect("the row is inserted");
    }
}

const PROJECT_TABLES: [Table; 3] = [Table::Events, Table::Transcript, Table::Terminal];

/// Writes the fixture for the daemon data directory `data` to `to`, with every path in `rename`
/// replaced, longest first, by its neutral stand-in.
pub fn dump(data: &Path, to: &Path, rename: &[(String, String)]) {
    let scrub = |line: String| {
        rename
            .iter()
            .fold(line, |l, (from, to)| l.replace(from.as_str(), to))
    };
    let write = |table: Table, db: &Path, file: PathBuf| {
        let conn = Connection::open(db).expect("a stored database");
        let rows = table.read(&conn);
        if rows.is_empty() && !matches!(table, Table::Events) {
            return;
        }
        let text: String = rows.iter().map(|r| scrub(table.line(r)) + "\n").collect();
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, text).unwrap();
    };
    write(
        Table::Events,
        &data.join("daemon.sqlite"),
        to.join("daemon.jsonl"),
    );
    for project in projects(data) {
        let db = data.join("projects").join(&project).join("store.sqlite");
        for table in PROJECT_TABLES {
            write(
                table,
                &db,
                to.join("projects").join(&project).join(table.file()),
            );
        }
    }
}

/// The project ids under `dir/projects`, sorted.
fn projects(dir: &Path) -> Vec<String> {
    let mut ids: Vec<String> = std::fs::read_dir(dir.join("projects"))
        .into_iter()
        .flatten()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    ids.sort();
    ids
}

/// Puts the fixture at `fixture` into a new daemon data directory at `data`: each database is
/// made by the store itself, the rows are inserted as they were stored, and nothing is folded.
pub fn restore(fixture: &Path, data: &Path) {
    let lines = |file: PathBuf| std::fs::read_to_string(file).unwrap_or_default();
    drop(open_daemon_log(data, clock()).expect("a new daemon log"));
    let conn = Connection::open(data.join("daemon.sqlite")).unwrap();
    for line in lines(fixture.join("daemon.jsonl")).lines() {
        Table::Events.insert(&conn, line);
    }
    for project in projects(fixture) {
        let dir = data.join("projects").join(&project);
        drop(ProjectStore::open(&dir, clock()).expect("a new project store"));
        let conn = Connection::open(x100_store::database_path(&dir)).unwrap();
        for table in PROJECT_TABLES {
            let from = fixture.join("projects").join(&project).join(table.file());
            for line in lines(from).lines() {
                table.insert(&conn, line);
            }
        }
    }
}

fn clock() -> Arc<FakeClock> {
    Arc::new(FakeClock::new(Timestamp::from_millis(0)))
}

/// Opens the data directory `data` as the daemon would and says what it holds. Any row the store
/// cannot read is an `Err` naming it.
pub fn facts(data: &Path) -> Result<Value, String> {
    let daemon = open_daemon_log(data, clock()).map_err(|e| format!("the daemon log: {e}"))?;
    let mut out = Map::new();
    out.insert("daemon".into(), daemon_facts(&daemon.state()));
    let mut projects = Map::new();
    for (id, _) in daemon.state().projects() {
        let dir = project_dir(data, id);
        let store =
            ProjectStore::open(&dir, clock()).map_err(|e| format!("project {id}'s store: {e}"))?;
        let state = store.log.state();
        let mut facts = project_facts(&state);
        let transcripts = transcript_facts(&store.transcripts, &state)
            .map_err(|e| format!("project {id}'s transcripts: {e}"))?;
        let terminals = terminal_facts(&store.terminals, &state)
            .map_err(|e| format!("project {id}'s terminals: {e}"))?;
        facts.insert("transcripts".into(), transcripts);
        facts.insert("terminals".into(), terminals);
        projects.insert(id.to_string(), Value::Object(facts));
    }
    out.insert("projects".into(), Value::Object(projects));
    Ok(Value::Object(out))
}

/// Each project's folded state, as the daemon opens it from `data`.
pub fn states(data: &Path) -> Vec<ProjectState> {
    let daemon = open_daemon_log(data, clock()).expect("the daemon log opens");
    let ids: Vec<_> = daemon.state().projects().map(|(id, _)| id).collect();
    ids.into_iter()
        .map(|id| {
            let store = ProjectStore::open(&project_dir(data, id), clock()).expect("the store");
            store.log.state()
        })
        .collect()
}

/// Every key each project's list held at some point, folding its log one event at a time.
pub fn ever_waiting(data: &Path) -> Vec<x100_core::fold::Key> {
    let daemon = open_daemon_log(data, clock()).expect("the daemon log opens");
    let ids: Vec<_> = daemon.state().projects().map(|(id, _)| id).collect();
    let mut keys = Vec::new();
    for id in ids {
        let store = ProjectStore::open(&project_dir(data, id), clock()).expect("the store");
        let events = store
            .log
            .read_after(None, 1_000_000)
            .expect("the log reads");
        let mut state = ProjectState::default();
        for e in &events {
            state.apply(e).expect("it folds");
            for w in state.waiting() {
                if !keys.contains(&w.key()) {
                    keys.push(w.key());
                }
            }
        }
    }
    keys
}

fn name<T: Serialize>(v: &T) -> Value {
    // An enum's variant name, whatever it carries: the facts compare what a record is, and its
    // payload is compared field by field where it matters.
    match serde_json::to_value(v).expect("serialises") {
        Value::Object(m) => m.keys().next().cloned().map_or(Value::Null, Value::String),
        other => other,
    }
}

fn keyed<I: IntoIterator<Item = (String, Value)>>(items: I) -> Value {
    Value::Object(items.into_iter().collect())
}

fn daemon_facts(s: &DaemonState) -> Value {
    json!({
        "events": s.seq().map_or(0, |s| s.0),
        "machines": keyed(s.machines().map(|m| (m.id.to_string(), json!({
            "name": m.name,
            "cap": m.cap,
            "harnesses": m.harnesses.len(),
        })))),
        "harnesses": keyed(s.harnesses().map(|h| (h.id.to_string(), json!({
            "kind": serde_json::to_value(&h.kind).unwrap(),
            "models": h.models.iter().map(|m| m.model.0.clone()).collect::<Vec<_>>(),
            "tiers": h.models.iter().map(|m| name(&m.tier)).collect::<Vec<_>>(),
        })))),
        "credentials": keyed(s.credentials().map(|c| (c.credential.reference.to_string(), json!({
            "name": c.credential.name,
            "hosts": c.credential.scope.hosts,
            "replaced": c.replaced.is_some(),
        })))),
        "projects": s.projects().map(|(id, _)| id.to_string()).collect::<Vec<_>>(),
        "settings": serde_json::to_value(s.settings()).unwrap(),
        "jobs": keyed(s.jobs().map(|j| (j.job.id.to_string(), json!({
            "does": name(&j.job.does),
            "state": j.state.name(),
            "fired": j.fired,
        })))),
        "cool_offs": s.cool_offs().len(),
    })
}

fn project_facts(s: &ProjectState) -> Map<String, Value> {
    let Some(p) = s.project() else {
        return Map::new();
    };
    let facts = json!({
        "events": s.seq().map_or(0, |s| s.0),
        "name": p.name(),
        "intent": p.identity.as_ref().map(|i| i.intent.clone()),
        "code_dir": p.code_dir,
        "chief": p.ceo.to_string(),
        "settings": serde_json::to_value(&p.settings).unwrap(),
        "preview": p.preview,
        "homebox": p.homebox.is_some(),
        "repository": p.repository,
        "agents": keyed(s.agents().map(|a| (a.id.to_string(), json!({
            // The chief's role is the fold's label for it, not something stored.
            "role": (a.id != p.ceo).then_some(&a.role),
            "position": p.team.position(a.id).map(name),
            "parent": p.team.parent(a.id).map(|p| p.to_string()),
            "retired": p.team.is_retired(a.id),
            "state": a.state.name(),
            "drivers": a.drivers.len(),
            "open_tasks": a.open_tasks.len(),
            "waits": a.waits.len(),
            "memories": a.memories.keys().map(|n| n.0.clone()).collect::<Vec<_>>(),
            "scratchpad": a.scratchpad.entries().iter().map(|e| json!({
                "entry": e.id.0,
                "text": e.text,
                "expires": e.expires,
                "source": e.source.0,
            })).collect::<Vec<_>>(),
            "skills": a.skills.len(),
            "processes": a.processes.keys().map(|n| n.0.clone()).collect::<Vec<_>>(),
            "cost": a.spent.cost,
        })))),
        "drivers": keyed(s.drivers().map(|d| (d.driver.id.to_string(), json!({
            "agent": d.driver.agent.to_string(),
            "harness": d.driver.harness.to_string(),
            "model": d.driver.model.0,
            "purpose": name(&d.driver.purpose),
            "why": name(&d.driver.why),
            "state": d.state.name(),
            "ended": d.ended.is_some(),
            "turns": d.turns,
            "cost": d.spent.cost,
        })))),
        "tasks": keyed(s.tasks().map(|t| {
            let (assignment, report) = match &t.state {
                x100_core::task::TaskState::Open => (None, None),
                x100_core::task::TaskState::Cancelled(a, r) => (a.as_ref(), r.as_ref()),
                x100_core::task::TaskState::Pending(a)
                | x100_core::task::TaskState::InProgress(a) => (Some(a), None),
                x100_core::task::TaskState::InReview(a, r, _)
                | x100_core::task::TaskState::Done(a, r) => (Some(a), Some(r)),
            };
            (t.task.id.to_string(), json!({
                "title": t.task.title,
                "ask": t.task.ask,
                "raised_by": serde_json::to_value(t.task.raised_by).unwrap(),
                "state": t.state.name(),
                "delegator": assignment.map(|a| serde_json::to_value(a.delegator).unwrap()),
                "assignee": assignment.map(|a| a.assignee.to_string()),
                "outcome": report.map(|r| name(&r.outcome)),
                "summary": report.map(|r| r.summary.clone()),
                "progress": t.progress.is_some(),
                "merged": t.merged.is_some(),
                "parent": t.task.parent.map(|p| p.to_string()),
                "serves": t.task.serves.as_ref().map(|p| p.to_string()),
                "thread": t.thread.len(),
            }))
        })),
        "messages": keyed(s.messages().map(|m| (m.message.id.to_string(), json!({
            "route": serde_json::to_value(m.message.route).unwrap(),
            "body": m.message.body,
            "attachments": m.message.attachments.len(),
            "in_reply_to": m.message.in_reply_to.map(|r| r.to_string()),
            "reply": m.reply.map(|r| r.to_string()),
        })))),
        "chat": s.chat().iter().map(|c| name(&c.item)).collect::<Vec<_>>(),
        // Since R16. A fixture from before stores none, and every later build reads its log as
        // granting nothing.
        "grants": s.grants().map(|g| json!({
            "path": g.grant.path,
            "access": serde_json::to_value(g.grant.access).unwrap(),
            "given": name(&g.grant.given),
        })).collect::<Vec<_>>(),
        "jobs": keyed(s.jobs().map(|j| (j.job.id.to_string(), json!({
            "does": name(&j.job.does),
            "state": j.state.name(),
            "fired": j.fired,
        })))),
        "actions": keyed(s.actions().map(|a| (a.action.id.to_string(), json!({
            "agent": a.action.agent.to_string(),
            "request": name(&a.action.request),
            "state": a.state.name(),
            "error": a.error,
        })))),
        "specs": keyed(s.specs().map(|sp| (name(&sp.spec.kind).to_string(), json!({
            "author": sp.spec.author.map_or_else(|| "builder".to_owned(), |id| id.to_string()),
            "revision": sp.spec.revision,
            "status": serde_json::to_value(sp.spec.status).unwrap(),
        })))),
        "files": keyed(s.files().map(|f| (f.file.id.to_string(), json!({
            "name": f.file.name,
            "size": f.file.size,
        })))),
        "trials": keyed(s.trials().map(|t| (t.trial.id.to_string(), json!({
            "change": name(&t.trial.change),
            "state": t.state.name(),
            "runs": t.runs.len(),
            "committed": t.commit.is_some(),
        })))),
        "skills": s.skills().iter().map(|k| serde_json::to_value(&k.skill).unwrap()).collect::<Vec<_>>(),
        // Derived by the fold, never stored: a fixture from a build that had them pins what later
        // builds make of the same log.
        "signals": signal_counts(s),
        "reflections": s.reflections().iter().map(|r| json!({
            "trigger": name(&r.reflection.trigger),
            "signals": r.signals,
            "proposals": r.proposals.len(),
        })).collect::<Vec<_>>(),
        // Derived by the fold: whether the chief's next turn would rate the first message, and
        // the rating once there is one.
        "rating_due": s.rating_due().is_some(),
        "chief_rating": s.chief_rating().map(|r| serde_json::to_value(r).unwrap()),
    });
    match facts {
        Value::Object(m) => m,
        _ => unreachable!("built as an object"),
    }
}

/// How many signals of each kind the fold makes of the log.
pub fn signal_counts(s: &ProjectState) -> Value {
    let mut counts = Map::new();
    for g in s.signals() {
        let kind = serde_json::to_value(g.kind).unwrap();
        let key = kind.as_str().unwrap_or_default().to_owned();
        let n = counts.get(&key).and_then(Value::as_u64).unwrap_or(0);
        counts.insert(key, json!(n + 1));
    }
    Value::Object(counts)
}

/// Every agent's transcript, read whole: how many entries, and of what kinds.
fn transcript_facts(t: &Transcripts, s: &ProjectState) -> x100_store::Result<Value> {
    let agents: Vec<AgentId> = s.agents().map(|a| a.id).collect();
    let mut out = Map::new();
    for agent in agents {
        let entries = t.read(agent, None, usize::MAX)?;
        if entries.is_empty() {
            continue;
        }
        let mut kinds = BTreeMap::<String, u64>::new();
        for (_, e) in &entries {
            let kind = serde_json::to_value(&e.item).unwrap()["type"].clone();
            *kinds
                .entry(kind.as_str().unwrap_or("?").to_owned())
                .or_default() += 1;
        }
        out.insert(agent.to_string(), json!(kinds));
    }
    Ok(Value::Object(out))
}

/// What each project's transcripts read as when read as threads: for every agent, each thread's
/// driver, its subagent's call if it is one, its entries, whether it reads as historical, and
/// whether the entries a thread reads are the driver's own, in position order.
pub fn thread_facts(data: &Path) -> Result<Vec<ThreadFacts>, String> {
    let daemon = open_daemon_log(data, clock()).map_err(|e| format!("the daemon log: {e}"))?;
    let mut out = Vec::new();
    for (id, _) in daemon.state().projects() {
        let store = ProjectStore::open(&project_dir(data, id), clock())
            .map_err(|e| format!("project {id}'s store: {e}"))?;
        let agents: Vec<AgentId> = store.log.state().agents().map(|a| a.id).collect();
        for agent in agents {
            let whole = store
                .transcripts
                .read(agent, None, usize::MAX)
                .map_err(|e| e.to_string())?;
            let threads = store
                .transcripts
                .threads(agent)
                .map_err(|e| e.to_string())?;
            let mut read = 0;
            let mut sound = true;
            for t in &threads {
                let rows = store
                    .transcripts
                    .read_thread(agent, t.driver, t.call.as_deref(), None, usize::MAX >> 1)
                    .map_err(|e| e.to_string())?;
                read += rows.len() as u64;
                sound &= rows.len() as u64 == t.entries
                    && rows.windows(2).all(|w| w[0].0 < w[1].0)
                    && rows.iter().all(|(_, e)| {
                        e.driver == t.driver && e.parent.as_deref() == t.call.as_deref()
                    });
            }
            out.push(ThreadFacts {
                agent,
                transcript_rows: whole.len() as u64,
                thread_rows: read,
                threads: threads.len() as u64,
                historical: threads.iter().filter(|t| t.historical).count() as u64,
                sound,
            });
        }
    }
    Ok(out)
}

pub struct ThreadFacts {
    pub agent: AgentId,
    pub transcript_rows: u64,
    pub thread_rows: u64,
    pub threads: u64,
    pub historical: u64,
    /// Every thread read whole is its driver's entries, in order, as many as it was listed with.
    pub sound: bool,
}

/// Every driver's terminal, read whole: how many chunks.
fn terminal_facts(t: &Terminals, s: &ProjectState) -> x100_store::Result<Value> {
    let drivers: Vec<DriverId> = s.drivers().map(|d| d.driver.id).collect();
    let mut out = Map::new();
    for driver in drivers {
        let chunks = t.read(driver, None, usize::MAX)?;
        if !chunks.is_empty() {
            out.insert(driver.to_string(), json!(chunks.len()));
        }
    }
    Ok(Value::Object(out))
}

/// Where `found` differs from `stored`, the facts the writing build saved. Every record `stored`
/// names must be in `found` with the same values; `found` may say more, for a fact this extractor
/// learned after the fixture was saved. A record `found` has and `stored` lacks is a difference
/// too: today's build read something into the log that its writer did not.
pub fn differences(stored: &Value, found: &Value, at: &str, out: &mut Vec<String>) {
    match (stored, found) {
        (Value::Object(s), Value::Object(f)) => {
            for (k, sv) in s {
                let here = format!("{at}/{k}");
                match f.get(k) {
                    Some(fv) => differences(sv, fv, &here, out),
                    None => out.push(format!("{here}: stored {sv}, now missing")),
                }
            }
            if is_record_map(at) {
                for k in f.keys().filter(|k| !s.contains_key(*k)) {
                    out.push(format!("{at}/{k}: not stored, now present"));
                }
            }
        }
        _ if stored == found => {}
        _ => out.push(format!("{at}: stored {stored}, now {found}")),
    }
}

/// The maps keyed by record id, which must name the same records on both sides.
fn is_record_map(at: &str) -> bool {
    let last = at.rsplit('/').next().unwrap_or("");
    matches!(
        last,
        "projects"
            | "agents"
            | "drivers"
            | "tasks"
            | "messages"
            | "jobs"
            | "actions"
            | "specs"
            | "files"
            | "trials"
            | "machines"
            | "harnesses"
            | "credentials"
            | "transcripts"
            | "terminals"
    )
}

/// Reads one stored column as its type and writes it again.
type Reader = fn(&str) -> Result<Value, String>;

/// Every stored value in the fixture that today's types do not carry through: each row is read as
/// its type and written again, and what the row stored must all be in what comes out. A field the
/// types no longer have, or read as something else, is named with its row. A field they added is
/// fine, since its default stands for what its absence meant.
pub fn dropped(fixture: &Path) -> Vec<String> {
    let mut out = Vec::new();
    let mut check = |file: PathBuf, columns: &[(&str, Reader)]| {
        let Ok(text) = std::fs::read_to_string(&file) else {
            return;
        };
        let name = file.strip_prefix(fixture).unwrap().display().to_string();
        for (n, line) in text.lines().enumerate() {
            let row: Map<String, Value> = serde_json::from_str(line).expect("a fixture line");
            for (column, read) in columns {
                let stored = &row[*column];
                let at = format!("{name}:{}/{column}", n + 1);
                match read(&stored.to_string()) {
                    Err(e) => out.push(format!("{at}: unreadable: {e}")),
                    Ok(now) => kept(stored, &now, &at, &mut out),
                }
            }
        }
    };
    let events: [(&str, Reader); 2] = [("by", again::<Actor>), ("event", again::<ProjectEvent>)];
    check(
        fixture.join("daemon.jsonl"),
        &[("by", again::<Actor>), ("event", again::<DaemonEvent>)],
    );
    for project in projects(fixture) {
        let dir = fixture.join("projects").join(&project);
        check(dir.join(Table::Events.file()), &events);
        check(
            dir.join(Table::Transcript.file()),
            &[("entry", again::<Entry>)],
        );
        check(
            dir.join(Table::Terminal.file()),
            &[("chunk", again::<Chunk>)],
        );
    }
    out
}

fn again<T: Serialize + DeserializeOwned>(text: &str) -> Result<Value, String> {
    let v: T = serde_json::from_str(text).map_err(|e| e.to_string())?;
    Ok(serde_json::to_value(v).expect("serialises"))
}

/// Where `now` lacks or changes something `stored` has.
fn kept(stored: &Value, now: &Value, at: &str, out: &mut Vec<String>) {
    match (stored, now) {
        (Value::Object(s), Value::Object(n)) => {
            for (k, sv) in s {
                match n.get(k) {
                    Some(nv) => kept(sv, nv, &format!("{at}/{k}"), out),
                    None => out.push(format!("{at}/{k}: stored {sv}, dropped")),
                }
            }
        }
        (Value::Array(s), Value::Array(n)) if s.len() == n.len() => {
            for (i, (sv, nv)) in s.iter().zip(n).enumerate() {
                kept(sv, nv, &format!("{at}/{i}"), out);
            }
        }
        _ if stored == now => {}
        _ => out.push(format!("{at}: stored {stored}, read as {now}")),
    }
}
