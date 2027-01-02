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
use x100_core::id::{AgentId, ProjectId};
use x100_core::party::Actor;
use x100_core::run::Lease;
use x100_core::terminal::Chunk;
use x100_core::thread::ItemBody;
use x100_core::time::{FakeClock, Timestamp};
use x100_store::{ProjectStore, Terminals, ThreadStore, open_daemon_log, project_dir};

pub const FACTS: &str = "facts.json";

struct Row {
    key: Option<String>,
    pos: i64,
    at: Option<i64>,
    by: Option<String>,
    body: String,
    extra: Option<ThreadItemRow>,
}

#[derive(Clone, Serialize, Deserialize)]
struct ThreadItemRow {
    thread: String,
    thread_kind: String,
    position: i64,
    item_id: String,
    run_id: Option<String>,
    lease: Option<String>,
    thread_run: Option<String>,
    parent_call: Option<String>,
    agent_id: Option<String>,
    task_id: Option<String>,
    turn: Option<i64>,
    author: String,
    at: i64,
    kind: String,
    visibility: String,
    streaming: i64,
    read_state: Option<String>,
    search_text: String,
    revision: i64,
    after: i64,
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
struct ThreadItemLine<'a> {
    #[serde(flatten)]
    meta: ThreadItemRow,
    #[serde(borrow)]
    payload: &'a RawValue,
}

#[derive(Serialize, Deserialize)]
struct TerminalLine<'a> {
    lease: String,
    pos: i64,
    #[serde(borrow)]
    chunk: &'a RawValue,
}

#[derive(Clone, Copy)]
enum Table {
    Events,
    ThreadItems,
    Terminal,
}

impl Table {
    fn file(self) -> &'static str {
        match self {
            Table::Events => "events.jsonl",
            Table::ThreadItems => "thread_items.jsonl",
            Table::Terminal => "terminal.jsonl",
        }
    }

    fn read(self, conn: &Connection) -> Vec<Row> {
        match self {
            Table::Events => {
                let mut stmt = conn
                    .prepare("SELECT NULL, seq, at, by, event FROM events ORDER BY seq")
                    .expect("events table");
                stmt.query_map([], |r| {
                    Ok(Row {
                        key: r.get(0)?,
                        pos: r.get(1)?,
                        at: r.get(2)?,
                        by: r.get(3)?,
                        body: r.get(4)?,
                        extra: None,
                    })
                })
                .expect("rows")
                .map(|r| r.expect("a row"))
                .collect()
            }
            Table::ThreadItems => {
                let mut stmt = conn
                    .prepare(
                        "SELECT thread, thread_kind, position, item_id, run_id, lease, thread_run, \
                         parent_call, agent_id, task_id, turn, author, at, kind, visibility, \
                         streaming, read_state, payload, search_text, revision, after \
                         FROM thread_items ORDER BY id",
                    )
                    .expect("thread_items table");
                stmt.query_map([], |r| {
                    let meta = ThreadItemRow {
                        thread: r.get(0)?,
                        thread_kind: r.get(1)?,
                        position: r.get(2)?,
                        item_id: r.get(3)?,
                        run_id: r.get(4)?,
                        lease: r.get(5)?,
                        thread_run: r.get(6)?,
                        parent_call: r.get(7)?,
                        agent_id: r.get(8)?,
                        task_id: r.get(9)?,
                        turn: r.get(10)?,
                        author: r.get(11)?,
                        at: r.get(12)?,
                        kind: r.get(13)?,
                        visibility: r.get(14)?,
                        streaming: r.get(15)?,
                        read_state: r.get(16)?,
                        search_text: r.get(18)?,
                        revision: r.get(19)?,
                        after: r.get(20)?,
                    };
                    Ok(Row {
                        key: None,
                        pos: meta.position,
                        at: Some(meta.at),
                        by: None,
                        body: r.get(17)?,
                        extra: Some(meta),
                    })
                })
                .expect("rows")
                .map(|r| r.expect("a row"))
                .collect()
            }
            Table::Terminal => {
                let mut stmt = conn
                    .prepare(
                        "SELECT lease, pos, NULL, NULL, chunk FROM terminal ORDER BY lease, pos",
                    )
                    .expect("terminal table");
                stmt.query_map([], |r| {
                    Ok(Row {
                        key: r.get(0)?,
                        pos: r.get(1)?,
                        at: r.get(2)?,
                        by: r.get(3)?,
                        body: r.get(4)?,
                        extra: None,
                    })
                })
                .expect("rows")
                .map(|r| r.expect("a row"))
                .collect()
            }
        }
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
            Table::ThreadItems => serde_json::to_string(&ThreadItemLine {
                meta: row.extra.clone().expect("a thread item has metadata"),
                payload: &body,
            }),
            Table::Terminal => serde_json::to_string(&TerminalLine {
                lease: row.key.clone().expect("a terminal row has its lease"),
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
            Table::ThreadItems => {
                let l: ThreadItemLine = serde_json::from_str(line).expect("a thread item line");
                let m = &l.meta;
                conn.execute(
                    "INSERT INTO thread_items \
                     (thread, thread_kind, position, item_id, run_id, lease, thread_run, \
                      parent_call, agent_id, task_id, turn, author, at, kind, visibility, \
                      streaming, read_state, payload, search_text, revision, after) \
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20, ?21)",
                    params![
                        m.thread,
                        m.thread_kind,
                        m.position,
                        m.item_id,
                        m.run_id,
                        m.lease,
                        m.thread_run,
                        m.parent_call,
                        m.agent_id,
                        m.task_id,
                        m.turn,
                        m.author,
                        m.at,
                        m.kind,
                        m.visibility,
                        m.streaming,
                        m.read_state,
                        l.payload.get(),
                        m.search_text,
                        m.revision,
                        m.after,
                    ],
                )
            }
            Table::Terminal => {
                let l: TerminalLine = serde_json::from_str(line).expect("a terminal line");
                conn.execute(
                    "INSERT INTO terminal (lease, pos, chunk) VALUES (?1, ?2, ?3)",
                    params![l.lease, l.pos, l.chunk.get()],
                )
            }
        };
        done.expect("the row is inserted");
    }
}

const PROJECT_TABLES: [Table; 3] = [Table::Events, Table::ThreadItems, Table::Terminal];

fn save_schema(db: &Path, file: &Path) {
    let conn = Connection::open(db).unwrap();
    let version: i64 = conn
        .query_row("PRAGMA user_version", [], |row| row.get(0))
        .unwrap();
    let mut statement = conn
        .prepare(
            "SELECT sql FROM sqlite_schema
             WHERE sql IS NOT NULL AND name NOT GLOB 'sqlite_*'
             AND tbl_name NOT IN (SELECT name FROM pragma_table_list WHERE type = 'shadow')
             ORDER BY rowid",
        )
        .unwrap();
    let mut sql = String::new();
    for row in statement
        .query_map([], |row| row.get::<_, String>(0))
        .unwrap()
    {
        sql.push_str(&row.unwrap());
        sql.push_str(";\n");
    }
    sql.push_str(&format!("PRAGMA user_version = {version};\n"));
    if file.exists() {
        assert_eq!(std::fs::read_to_string(file).unwrap(), sql);
    } else {
        std::fs::write(file, sql).unwrap();
    }
}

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
    let build = to.parent().unwrap();
    std::fs::create_dir_all(to).unwrap();
    save_schema(&data.join("daemon.sqlite"), &build.join("daemon.sql"));
    write(
        Table::Events,
        &data.join("daemon.sqlite"),
        to.join("daemon.jsonl"),
    );
    for project in projects(data) {
        let db = data.join("projects").join(&project).join("store.sqlite");
        save_schema(&db, &build.join("project.sql"));
        for table in PROJECT_TABLES {
            write(
                table,
                &db,
                to.join("projects").join(&project).join(table.file()),
            );
        }
    }
}

fn projects(dir: &Path) -> Vec<String> {
    let mut ids: Vec<String> = std::fs::read_dir(dir.join("projects"))
        .into_iter()
        .flatten()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    ids.sort();
    ids
}

pub fn restore(fixture: &Path, data: &Path) {
    let lines = |file: PathBuf| std::fs::read_to_string(file).unwrap_or_default();
    let restore_db = |path: PathBuf, schema: &str| {
        let sql = std::fs::read_to_string(fixture.parent().unwrap().join(schema)).unwrap();
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let conn = Connection::open(path).unwrap();
        conn.execute_batch(&sql).unwrap();
        conn
    };
    let mut conn = restore_db(data.join("daemon.sqlite"), "daemon.sql");
    let rows = conn.transaction().unwrap();
    for line in lines(fixture.join("daemon.jsonl")).lines() {
        Table::Events.insert(&rows, line);
    }
    rows.commit().unwrap();
    for project in projects(fixture) {
        let dir = data.join("projects").join(&project);
        let mut conn = restore_db(x100_store::database_path(&dir), "project.sql");
        let rows = conn.transaction().unwrap();
        for table in PROJECT_TABLES {
            let from = fixture.join("projects").join(&project).join(table.file());
            for line in lines(from).lines() {
                table.insert(&rows, line);
            }
        }
        rows.commit().unwrap();
    }
}

fn clock() -> Arc<FakeClock> {
    Arc::new(FakeClock::new(Timestamp::from_millis(0)))
}

pub struct Replay {
    daemon: DaemonState,
    projects: Vec<(ProjectId, ProjectStore)>,
}

impl Replay {
    pub fn open(data: &Path) -> Result<Self, String> {
        let daemon = open_daemon_log(data, clock())
            .map_err(|e| format!("the daemon log: {e}"))?
            .state();
        let projects = daemon
            .projects()
            .map(|(id, _)| {
                ProjectStore::open(&project_dir(data, id), clock())
                    .map(|store| (id, store))
                    .map_err(|e| format!("project {id}'s store: {e}"))
            })
            .collect::<Result<_, _>>()?;
        Ok(Self { daemon, projects })
    }

    pub fn facts(&self) -> Result<Value, String> {
        let mut out = Map::new();
        out.insert("daemon".into(), daemon_facts(&self.daemon));
        let mut projects = Map::new();
        for (id, store) in &self.projects {
            let state = store.log.state();
            let mut facts = project_facts(&state);
            let threads = thread_item_facts(&store.threads, &state)
                .map_err(|e| format!("project {id}'s thread items: {e}"))?;
            let terminals = terminal_facts(&store.terminals, &state)
                .map_err(|e| format!("project {id}'s terminals: {e}"))?;
            facts.insert("thread_items".into(), threads);
            facts.insert("terminals".into(), terminals);
            projects.insert(id.to_string(), Value::Object(facts));
        }
        out.insert("projects".into(), Value::Object(projects));
        Ok(Value::Object(out))
    }
}

pub fn facts(data: &Path) -> Result<Value, String> {
    Replay::open(data)?.facts()
}

fn name<T: Serialize>(v: &T) -> Value {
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
        "devices": keyed(s.devices().map(|(id, d)| (id.to_string(), json!({
            "name": d.name,
            "key": serde_json::to_value(&d.key).unwrap(),
            "paired": d.paired.as_millis(),
        })))),
        "revocations": keyed(s.revocations().map(|(id, r)| (id.to_string(), json!({
            "key": serde_json::to_value(&r.key).unwrap(),
            "at": r.at.as_millis(),
        })))),
        "computers": keyed(s.computers().map(|(id, c)| (id.to_string(), json!({
            "name": c.name,
            "key": serde_json::to_value(&c.key).unwrap(),
            "gateway": c.gateway,
            "fingerprint": c.fingerprint,
            "linked": c.linked.as_millis(),
        })))),
    })
}

fn project_facts(s: &ProjectState) -> Map<String, Value> {
    let Some(p) = s.project() else {
        return Map::new();
    };
    let facts = json!({
        "events": s.seq().map_or(0, |s| s.0),
        "name": p.name(),
        "intent": p.identity.intent,
        "code_dir": p.code_dir,
        "lead": p.lead.to_string(),
        "settings": serde_json::to_value(&p.settings).unwrap(),
        "preview": p.preview,
        "homebox": p.homebox.is_some(),
        "repository": p.repository,
        "agents": keyed(s.agents().map(|a| (a.id.to_string(), json!({
            "name": a.name,
            "parent": s.parent_of(a.id).map(|p| p.to_string()),
            "state": a.state.name(),
            "connections": a.leases.len(),
            "open_tasks": a.open_tasks.len(),
            "waits": a.waits.len(),
            "skills": a.skills.len(),
            "processes": a.processes.keys().map(|n| n.0.clone()).collect::<Vec<_>>(),
            "cost": a.spent.cost,
        })))),
        "connections": keyed(s.leases().map(|d| (d.lease.to_string(), json!({
            "agent": d.run.agent.to_string(),
            "harness": d.grant.harness.to_string(),
            "model": d.grant.model.0,
            "purpose": name(&d.run.purpose),
            "why": name(&d.grant.why),
            "state": d.state.name(),
            "launched": d.receipts.launched,
            "accepted": d.receipts.accepted,
            "session": d.session.is_some(),
            "ended": d.ended.is_some(),
            "turns": d.turns,
            "cost": d.spent.cost,
        })))),
        "tasks": keyed(s.tasks().map(|t| {
            let assignment = t.state.assignment();
            let report = t.state.report();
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
                "specs": t.task.specs.iter().map(|l| l.to_string()).collect::<Vec<_>>(),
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
        "files": keyed(s.files().map(|f| (f.file.id.to_string(), json!({
            "name": f.file.name,
            "size": f.file.size,
        })))),
        "skills": s.skills().iter().map(|k| serde_json::to_value(&k.skill).unwrap()).collect::<Vec<_>>(),
        "signals": signal_counts(s),
        "reflections": s.reflections().iter().map(|r| json!({
            "trigger": name(&r.reflection.trigger),
            "signals": r.signals,
            "proposals": r.proposals.len(),
        })).collect::<Vec<_>>(),
    });
    match facts {
        Value::Object(m) => m,
        _ => unreachable!("built as an object"),
    }
}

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

fn thread_item_facts(t: &ThreadStore, s: &ProjectState) -> x100_store::Result<Value> {
    let agents: Vec<AgentId> = s.agents().map(|a| a.id).collect();
    let mut out = Map::new();
    for agent in agents {
        let entries = t.read_agent(agent, None, usize::MAX)?;
        if entries.is_empty() {
            continue;
        }
        let mut kinds = BTreeMap::<String, u64>::new();
        for (_, item) in &entries {
            *kinds.entry(item.body.kind_name().to_owned()).or_default() += 1;
        }
        out.insert(agent.to_string(), json!(kinds));
    }
    Ok(Value::Object(out))
}

fn terminal_facts(t: &Terminals, s: &ProjectState) -> x100_store::Result<Value> {
    let leases: Vec<Lease> = s.leases().map(|d| d.lease).collect();
    let mut out = Map::new();
    for lease in leases {
        let chunks = t.read(lease, None, usize::MAX)?;
        if !chunks.is_empty() {
            out.insert(lease.to_string(), json!(chunks.len()));
        }
    }
    Ok(Value::Object(out))
}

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

fn is_record_map(at: &str) -> bool {
    let last = at.rsplit('/').next().unwrap_or("");
    matches!(
        last,
        "projects"
            | "agents"
            | "connections"
            | "tasks"
            | "messages"
            | "jobs"
            | "devices"
            | "computers"
            | "revocations"
            | "actions"
            | "specs"
            | "files"
            | "machines"
            | "harnesses"
            | "credentials"
            | "thread_items"
            | "terminals"
    )
}

#[derive(Default, Clone, Copy)]
pub struct Rows {
    pub daemon: usize,
    pub events: usize,
    pub thread_items: usize,
    pub terminal: usize,
}

pub fn rows(fixture: &Path) -> Rows {
    let count = |file: PathBuf| {
        std::fs::read_to_string(file)
            .map(|t| t.lines().count())
            .unwrap_or(0)
    };
    let mut out = Rows {
        daemon: count(fixture.join("daemon.jsonl")),
        ..Rows::default()
    };
    for project in projects(fixture) {
        let dir = fixture.join("projects").join(&project);
        out.events += count(dir.join(Table::Events.file()));
        out.thread_items += count(dir.join(Table::ThreadItems.file()));
        out.terminal += count(dir.join(Table::Terminal.file()));
    }
    out
}

type Reader = fn(&str) -> Result<Value, String>;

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
            dir.join(Table::ThreadItems.file()),
            &[("payload", again::<ItemBody>)],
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
