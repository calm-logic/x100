use std::collections::HashMap;

use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use x100_core::event::Seq;
use x100_core::id::{AgentId, RunId, TaskId};
use x100_core::run;
use x100_core::thread::{
    NewThreadItem, Pos, ReadState, ThreadItem, ThreadKey, ThreadKind, UNATTRIBUTED_PREFIX,
};
use x100_core::time::Timestamp;

use crate::error::{Error, Result};
use crate::log::{ProjectLog, Redactor, Shared};

pub(crate) struct RunThreadRow {
    pub thread: String,
    pub run_id: Option<RunId>,
    pub parent_call: Option<String>,
}

pub(crate) const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS thread_items (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    thread      TEXT NOT NULL,
    thread_kind TEXT NOT NULL,
    position    INTEGER NOT NULL,
    after       INTEGER NOT NULL,
    item_id     TEXT NOT NULL,
    run_id      TEXT,
    lease       TEXT,
    thread_run  TEXT,
    parent_call TEXT,
    agent_id    TEXT,
    task_id     TEXT,
    turn        INTEGER,
    author      TEXT NOT NULL,
    at          INTEGER NOT NULL,
    kind        TEXT NOT NULL,
    visibility  TEXT NOT NULL,
    streaming   INTEGER NOT NULL DEFAULT 0,
    read_state  TEXT,
    payload     TEXT NOT NULL,
    search_text TEXT NOT NULL DEFAULT '',
    revision    INTEGER NOT NULL,
    UNIQUE (thread, position),
    UNIQUE (thread, item_id)
) STRICT;

CREATE UNIQUE INDEX IF NOT EXISTS thread_items_agent_item
    ON thread_items (agent_id, item_id)
    WHERE thread_kind = 'run' AND agent_id IS NOT NULL;
CREATE INDEX IF NOT EXISTS thread_items_thread_revision
    ON thread_items (thread, revision);
CREATE INDEX IF NOT EXISTS thread_items_run_pos
    ON thread_items (run_id, position)
    WHERE run_id IS NOT NULL;
CREATE INDEX IF NOT EXISTS thread_items_task_at
    ON thread_items (task_id, at, id)
    WHERE task_id IS NOT NULL;
CREATE INDEX IF NOT EXISTS thread_items_agent_at
    ON thread_items (agent_id, at, id)
    WHERE agent_id IS NOT NULL;
CREATE INDEX IF NOT EXISTS thread_items_thread_turn_pos
    ON thread_items (thread, turn, position)
    WHERE turn IS NOT NULL;
CREATE INDEX IF NOT EXISTS thread_items_kind_at
    ON thread_items (kind, at, id);
CREATE INDEX IF NOT EXISTS thread_items_at
    ON thread_items (at, id);
CREATE INDEX IF NOT EXISTS thread_items_thread_kind_pos
    ON thread_items (thread_kind, thread, position);
CREATE INDEX IF NOT EXISTS thread_items_thread_run
    ON thread_items (thread_run)
    WHERE thread_run IS NOT NULL;

CREATE VIRTUAL TABLE IF NOT EXISTS thread_items_fts USING fts5(
    search_text,
    content='thread_items',
    content_rowid='id',
    tokenize='unicode61'
);

CREATE TRIGGER IF NOT EXISTS thread_items_ai AFTER INSERT ON thread_items BEGIN
    INSERT INTO thread_items_fts(rowid, search_text) VALUES (new.id, new.search_text);
END;

CREATE TRIGGER IF NOT EXISTS thread_items_ad AFTER DELETE ON thread_items BEGIN
    INSERT INTO thread_items_fts(thread_items_fts, rowid, search_text)
    VALUES ('delete', old.id, old.search_text);
END;

CREATE TRIGGER IF NOT EXISTS thread_items_au AFTER UPDATE OF search_text ON thread_items BEGIN
    INSERT INTO thread_items_fts(thread_items_fts, rowid, search_text)
    VALUES ('delete', old.id, old.search_text);
    INSERT INTO thread_items_fts(rowid, search_text) VALUES (new.id, new.search_text);
END;";

const NEXT_REVISION: &str =
    "(SELECT coalesce(max(revision), 0) + 1 FROM thread_items WHERE thread = ?1)";

const LOG_HEAD: &str = "(SELECT coalesce(max(seq), 0) FROM events)";

const SELECT_COLS: &str = "id, thread, thread_kind, position, item_id, run_id, lease, parent_call, agent_id, task_id, turn, author, at, visibility, streaming, read_state, payload, after";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UpsertOutcome {
    Inserted(Pos),
    Updated(Pos),
    Duplicate(Pos),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ThreadSummary {
    pub thread: String,
    pub key: ThreadKey,
    pub run: Option<RunId>,
    pub call: Option<String>,
    pub entries: u64,
    pub first: Pos,
    pub last: Pos,
    pub started: Timestamp,
    pub latest: Timestamp,
    pub task: Option<TaskId>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ItemFilter {
    pub query: Option<String>,
    pub thread_kind: Option<ThreadKind>,
    pub thread: Option<String>,
    pub run_id: Option<RunId>,
    pub task_id: Option<TaskId>,
    pub agent_id: Option<AgentId>,
    pub turn: Option<u32>,
    pub kinds: Vec<&'static str>,
    pub unattributed_children: bool,
    pub since: Option<Timestamp>,
    pub until: Option<Timestamp>,
    pub after_pos: Option<Pos>,
    pub before_pos: Option<Pos>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Order {
    Rank,
    PositionAsc,
    PositionDesc,
    TimeAsc,
    TimeDesc,
}

impl Order {
    pub fn of(filter: &ItemFilter) -> Self {
        if filter
            .query
            .as_deref()
            .is_some_and(|q| !q.trim().is_empty())
        {
            Self::Rank
        } else if filter.thread.is_some() {
            Self::PositionAsc
        } else {
            Self::TimeAsc
        }
    }

    fn sql(self, ranked: bool) -> &'static str {
        match self {
            Self::Rank if ranked => " ORDER BY rank, t.id",
            Self::Rank | Self::TimeAsc => " ORDER BY t.at ASC, t.id ASC",
            Self::TimeDesc => " ORDER BY t.at DESC, t.id DESC",
            Self::PositionAsc => " ORDER BY t.position ASC, t.id ASC",
            Self::PositionDesc => " ORDER BY t.position DESC, t.id DESC",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Page {
    pub order: Order,
    pub offset: usize,
    pub limit: usize,
}

pub type FollowThreadItems = UnboundedReceiver<ThreadItem>;

#[derive(Clone)]
pub struct ThreadStore {
    log: ProjectLog,
}

impl ThreadStore {
    pub(crate) fn from_log(log: ProjectLog) -> Self {
        Self { log }
    }

    pub fn upsert(&self, item: NewThreadItem) -> Result<(UpsertOutcome, ThreadItem)> {
        self.write(item, false)
    }

    fn write(&self, item: NewThreadItem, fenced: bool) -> Result<(UpsertOutcome, ThreadItem)> {
        let mut sh = self.log.shared();
        if let Some(lease) = item.lease.filter(|_| fenced) {
            run::admit(sh.state.live_lease_of(lease.run), lease).map_err(Error::Fenced)?;
        }
        let redactor = sh.redactor.clone();
        let mut local_next = HashMap::new();
        let (outcome, stored) = {
            let Shared { conn, next_pos, .. } = &mut *sh;
            let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let out = upsert_in_tx(&tx, next_pos, &mut local_next, item, redactor.as_ref())?;
            tx.commit()?;
            out
        };
        for (thread, next) in local_next {
            sh.next_pos.insert(thread, next);
        }
        if !matches!(outcome, UpsertOutcome::Duplicate(_)) {
            sh.notify_item(&stored);
        }
        Ok((outcome, stored))
    }

    pub fn upsert_from_live(&self, item: NewThreadItem) -> Result<(UpsertOutcome, ThreadItem)> {
        self.write(item, true)
    }

    pub fn unread_steers(&self, thread: &str) -> Result<Vec<ThreadItem>> {
        let conn = self.log.reader();
        let sql = format!(
            "SELECT {SELECT_COLS} FROM thread_items \
             WHERE thread = ?1 AND read_state = 'unread' ORDER BY position ASC"
        );
        let mut stmt = conn.prepare_cached(&sql)?;
        let rows = stmt.query_map(params![thread], decode_row)?;
        collect_items(rows)
    }

    pub fn read_thread(
        &self,
        thread: &str,
        after: Option<Pos>,
        limit: usize,
    ) -> Result<Vec<ThreadItem>> {
        let conn = self.log.reader();
        read_thread_conn(&conn, thread, after, limit)
    }

    pub fn read_turn(&self, thread: &str, turn: u32) -> Result<Vec<ThreadItem>> {
        let conn = self.log.reader();
        let sql = format!(
            "SELECT {SELECT_COLS} FROM thread_items \
             WHERE thread = ?1 AND turn = ?2 ORDER BY position ASC"
        );
        let mut stmt = conn.prepare_cached(&sql)?;
        let rows = stmt.query_map(params![thread, i64::from(turn)], decode_row)?;
        collect_items(rows)
    }

    pub fn read_thread_kind(&self, thread: &str, kind: &str) -> Result<Vec<ThreadItem>> {
        read_kind(&self.log.reader(), thread, kind)
    }

    pub fn open_needs(&self) -> Result<Vec<ThreadItem>> {
        let mut rows = self.read_thread_kind("lead", crate::needs::KIND)?;
        rows.retain(
            |row| matches!(&row.body, x100_core::thread::ItemBody::Need { need } if need.is_open()),
        );
        Ok(rows)
    }

    pub fn read_agent(
        &self,
        agent: AgentId,
        after: Option<Pos>,
        limit: usize,
    ) -> Result<Vec<(Pos, ThreadItem)>> {
        let conn = self.log.reader();
        read_agent_conn(&conn, agent, after, limit)
    }

    pub fn read_agent_tail(&self, agent: AgentId, limit: usize) -> Result<Vec<ThreadItem>> {
        let conn = self.log.reader();
        let sql = format!(
            "SELECT {SELECT_COLS} FROM thread_items \
             WHERE agent_id = ?1 AND thread_kind = 'run' AND parent_call IS NULL \
             ORDER BY id DESC LIMIT ?2"
        );
        let mut stmt = conn.prepare_cached(&sql)?;
        let rows = stmt.query_map(params![agent.to_string(), limit as i64], decode_row)?;
        let mut out = collect_items(rows)?;
        out.reverse();
        Ok(out)
    }

    pub fn list_threads(&self, agent: AgentId) -> Result<Vec<ThreadSummary>> {
        let conn = self.log.reader();
        let mut stmt = conn.prepare_cached(
            "SELECT thread, parent_call, COUNT(*), MIN(position), MAX(position) \
             FROM thread_items WHERE agent_id = ?1 AND thread_kind = 'run' \
             GROUP BY thread, parent_call ORDER BY MIN(at), MIN(id)",
        )?;
        let rows: Vec<(String, Option<String>, i64, i64, i64)> = stmt
            .query_map(params![agent.to_string()], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
            })?
            .collect::<std::result::Result<_, _>>()?;
        let mut out = Vec::new();
        for (thread, call, entries, first, last) in rows {
            let a = read_position(&conn, &thread, Pos(first as u64))?;
            let b = read_position(&conn, &thread, Pos(last as u64))?;
            let Ok(key) = thread.parse::<ThreadKey>() else {
                continue;
            };
            out.push(ThreadSummary {
                thread,
                key,
                run: b.run_id.or(a.run_id),
                call,
                entries: entries as u64,
                first: Pos(first as u64),
                last: Pos(last as u64),
                started: a.at,
                latest: b.at,
                task: b.task_id.or(a.task_id),
            });
        }
        Ok(out)
    }

    pub fn follow_thread(
        &self,
        thread: &str,
        after: Option<Pos>,
        refresh: &[Pos],
    ) -> Result<(Vec<ThreadItem>, FollowThreadItems)> {
        let (tx, rx) = unbounded_channel();
        let (seen, refreshed) = {
            let conn = self.log.reader();
            let snapshot = conn.unchecked_transaction()?;
            let refreshed = refresh
                .iter()
                .filter(|&&pos| after.is_some_and(|after| pos <= after))
                .filter_map(|&pos| match read_position(&snapshot, thread, pos) {
                    Err(crate::Error::Db(rusqlite::Error::QueryReturnedNoRows)) => None,
                    other => Some(other),
                })
                .collect::<Result<Vec<_>>>()?;
            (send_backlog(&snapshot, thread, after, &tx)?, refreshed)
        };
        let mut sh = self.log.shared();
        for item in read_revised(&sh.conn, thread, seen)? {
            let _ = tx.send(item);
        }
        sh.thread_followers
            .entry(thread.to_owned())
            .or_default()
            .push(tx);
        Ok((refreshed, rx))
    }

    pub fn search_items(
        &self,
        filter: &ItemFilter,
        limit: usize,
    ) -> Result<Vec<(ThreadItem, Option<String>)>> {
        let page = Page {
            order: Order::of(filter),
            offset: 0,
            limit,
        };
        self.search_items_scoped(filter, None, page)
    }

    pub(crate) fn search_items_scoped(
        &self,
        filter: &ItemFilter,
        scope: Option<&AuthScope>,
        page: Page,
    ) -> Result<Vec<(ThreadItem, Option<String>)>> {
        let conn = self.log.reader();
        let (sql, bound) = build_search_query(filter, scope, page);
        let has_snippet = filter
            .query
            .as_deref()
            .is_some_and(|q| !q.trim().is_empty());
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt.query_map(rusqlite::params_from_iter(bound), |r| {
            let (_, decoded) = decode_row(r)?;
            let snippet = if has_snippet {
                Some(r.get::<_, String>(18)?)
            } else {
                None
            };
            Ok((decoded, snippet))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (item, snippet) = row?;
            out.push((item?, snippet));
        }
        Ok(out)
    }

    pub(crate) fn thread_for_run(&self, run: RunId) -> Result<Option<String>> {
        let conn = self.log.reader();
        let found: Option<String> = conn
            .query_row(
                "SELECT thread FROM thread_items WHERE run_id = ?1 AND thread_kind = 'run' LIMIT 1",
                params![run.to_string()],
                |r| r.get(0),
            )
            .optional()?;
        Ok(found)
    }

    pub(crate) fn run_threads_of(&self, run: RunId) -> Result<Vec<RunThreadRow>> {
        let conn = self.log.reader();
        let mut stmt = conn.prepare_cached(
            "SELECT DISTINCT thread, run_id, parent_call FROM thread_items \
             WHERE thread_run = ?1 AND thread_kind = 'run'",
        )?;
        let rows = stmt.query_map(params![run.to_string()], |r| {
            let thread: String = r.get(0)?;
            let run: Option<String> = r.get(1)?;
            let parent_call: Option<String> = r.get(2)?;
            Ok(RunThreadRow {
                thread,
                run_id: run.and_then(|s| s.parse().ok()),
                parent_call,
            })
        })?;
        rows.collect::<std::result::Result<Vec<_>, _>>()
            .map_err(Into::into)
    }

    pub fn explain_search_plan(&self, filter: &ItemFilter, limit: usize) -> Result<Vec<String>> {
        let conn = self.log.reader();
        let page = Page {
            order: Order::of(filter),
            offset: 0,
            limit,
        };
        let (sql, bound) = build_search_query(filter, None, page);
        let explain = format!("EXPLAIN QUERY PLAN {sql}");
        let mut stmt = conn.prepare(&explain)?;
        let rows = stmt.query_map(rusqlite::params_from_iter(bound), |r| r.get::<_, String>(3))?;
        rows.collect::<std::result::Result<Vec<_>, _>>()
            .map_err(Into::into)
    }
}

pub(crate) fn fts_expression(query: &str) -> String {
    query
        .split_whitespace()
        .take(32)
        .map(|word| format!("\"{}\"", word.replace('"', "\"\"")))
        .collect::<Vec<_>>()
        .join(" AND ")
}

pub(crate) struct AuthScope {
    pub allow_lead: bool,
    pub allowed_tasks: Vec<TaskId>,
    pub allowed_runs: Vec<RunId>,
    pub allowed_run_threads: Vec<String>,
    pub own_agent_task: Option<(AgentId, TaskId)>,
    pub excluded_runs: Vec<RunId>,
}

fn push_auth_cond(
    scope: &AuthScope,
    conds: &mut Vec<String>,
    push: &mut impl FnMut(rusqlite::types::Value) -> usize,
) {
    let mut branches: Vec<String> = Vec::new();
    if scope.allow_lead {
        branches.push("t.thread_kind = 'lead'".into());
    }
    if !scope.allowed_tasks.is_empty() {
        let placeholders: Vec<String> = scope
            .allowed_tasks
            .iter()
            .map(|id| format!("?{}", push(id.to_string().into())))
            .collect();
        branches.push(format!(
            "(t.thread_kind = 'task' AND t.task_id IN ({}))",
            placeholders.join(", ")
        ));
    }
    if !scope.allowed_runs.is_empty() {
        let placeholders: Vec<String> = scope
            .allowed_runs
            .iter()
            .map(|id| format!("?{}", push(id.to_string().into())))
            .collect();
        branches.push(format!(
            "(t.thread_kind = 'run' AND t.run_id IN ({}))",
            placeholders.join(", ")
        ));
    }
    if !scope.allowed_run_threads.is_empty() {
        let placeholders: Vec<String> = scope
            .allowed_run_threads
            .iter()
            .map(|s| format!("?{}", push(s.clone().into())))
            .collect();
        branches.push(format!(
            "(t.thread_kind = 'run' AND t.thread IN ({}))",
            placeholders.join(", ")
        ));
    }
    if let Some((agent, task)) = scope.own_agent_task {
        let a = push(agent.to_string().into());
        let t = push(task.to_string().into());
        branches.push(format!(
            "(t.thread_kind = 'run' AND t.agent_id = ?{a} AND t.task_id = ?{t} AND t.parent_call IS NULL)"
        ));
    }
    if branches.is_empty() {
        conds.push("0".into());
    } else {
        conds.push(format!("({})", branches.join(" OR ")));
    }
    if !scope.excluded_runs.is_empty() {
        let placeholders: Vec<String> = scope
            .excluded_runs
            .iter()
            .map(|id| format!("?{}", push(id.to_string().into())))
            .collect();
        conds.push(format!(
            "(t.thread_kind != 'run' OR t.run_id IS NULL OR t.run_id NOT IN ({}))",
            placeholders.join(", ")
        ));
    }
}

fn push_filter_conds(
    filter: &ItemFilter,
    scope: Option<&AuthScope>,
    conds: &mut Vec<String>,
    push: &mut impl FnMut(rusqlite::types::Value) -> usize,
) {
    if let Some(tk) = filter.thread_kind {
        let idx = push(tk.as_str().to_owned().into());
        conds.push(format!("t.thread_kind = ?{idx}"));
    }
    if let Some(thread) = &filter.thread {
        let idx = push(thread.clone().into());
        conds.push(format!("t.thread = ?{idx}"));
    }
    if let Some(run_id) = filter.run_id {
        let idx = push(run_id.to_string().into());
        conds.push(format!("t.run_id = ?{idx}"));
    }
    if let Some(task_id) = filter.task_id {
        let idx = push(task_id.to_string().into());
        conds.push(format!("t.task_id = ?{idx}"));
    }
    if let Some(agent_id) = filter.agent_id {
        let idx = push(agent_id.to_string().into());
        conds.push(format!("t.agent_id = ?{idx}"));
    }
    if let Some(turn) = filter.turn {
        let idx = push((turn as i64).into());
        conds.push(format!("t.turn = ?{idx}"));
    }
    if !filter.kinds.is_empty() {
        let placeholders: Vec<String> = filter
            .kinds
            .iter()
            .map(|k| format!("?{}", push((*k).to_owned().into())))
            .collect();
        conds.push(format!("t.kind IN ({})", placeholders.join(", ")));
    }
    if filter.unattributed_children {
        let idx = push(format!("{UNATTRIBUTED_PREFIX}%").into());
        conds.push(format!("t.parent_call LIKE ?{idx}"));
    }
    if let Some(since) = filter.since {
        let idx = push((since.as_millis() as i64).into());
        conds.push(format!("t.at >= ?{idx}"));
    }
    if let Some(until) = filter.until {
        let idx = push((until.as_millis() as i64).into());
        conds.push(format!("t.at <= ?{idx}"));
    }
    if let Some(after) = filter.after_pos {
        let idx = push((after.0 as i64).into());
        conds.push(format!("t.position > ?{idx}"));
    }
    if let Some(before) = filter.before_pos {
        let idx = push((before.0 as i64).into());
        conds.push(format!("t.position < ?{idx}"));
    }
    if let Some(scope) = scope {
        push_auth_cond(scope, conds, push);
    }
}

fn build_search_query(
    filter: &ItemFilter,
    scope: Option<&AuthScope>,
    page: Page,
) -> (String, Vec<rusqlite::types::Value>) {
    let query = filter
        .query
        .as_deref()
        .map(str::trim)
        .filter(|q| !q.is_empty());
    let mut sql = String::new();
    let mut conds: Vec<String> = Vec::new();
    let mut bound: Vec<rusqlite::types::Value> = Vec::new();
    let mut push = |val: rusqlite::types::Value| -> usize {
        bound.push(val);
        bound.len()
    };
    if let Some(q) = query {
        sql.push_str(
            "SELECT t.id, t.thread, t.thread_kind, t.position, t.item_id, t.run_id, t.lease, \
             t.parent_call, t.agent_id, t.task_id, t.turn, t.author, t.at, t.visibility, \
             t.streaming, t.read_state, t.payload, t.after, \
             snippet(thread_items_fts, 0, '', '', ' … ', 40) \
             FROM thread_items_fts JOIN thread_items t ON t.id = thread_items_fts.rowid",
        );
        let idx = push(fts_expression(q).into());
        conds.push(format!("thread_items_fts MATCH ?{idx}"));
    } else {
        sql.push_str(
            "SELECT t.id, t.thread, t.thread_kind, t.position, t.item_id, t.run_id, t.lease, \
             t.parent_call, t.agent_id, t.task_id, t.turn, t.author, t.at, t.visibility, \
             t.streaming, t.read_state, t.payload, t.after FROM thread_items t",
        );
    }
    push_filter_conds(filter, scope, &mut conds, &mut push);
    if !conds.is_empty() {
        sql.push_str(" WHERE ");
        sql.push_str(&conds.join(" AND "));
    }
    sql.push_str(page.order.sql(query.is_some()));
    let lim = push((page.limit as i64).into());
    let off = push((page.offset as i64).into());
    sql.push_str(&format!(" LIMIT ?{lim} OFFSET ?{off}"));
    (sql, bound)
}

fn clean_search_text(raw: &str, redactor: Option<&Redactor>) -> String {
    if raw.is_empty() {
        return String::new();
    }
    match redactor {
        Some(f) => f(raw),
        None => raw.to_owned(),
    }
}

pub(crate) fn read_kind(conn: &Connection, thread: &str, kind: &str) -> Result<Vec<ThreadItem>> {
    let sql = format!(
        "SELECT {SELECT_COLS} FROM thread_items \
         WHERE thread = ?1 AND kind = ?2 ORDER BY position ASC"
    );
    let mut stmt = conn.prepare_cached(&sql)?;
    let rows = stmt.query_map(params![thread, kind], decode_row)?;
    collect_items(rows)
}

pub(crate) fn mark_read_in_tx(
    tx: &Connection,
    thread: &str,
    item_id: &str,
) -> Result<Option<(UpsertOutcome, ThreadItem)>> {
    let changed = tx.execute(
        &format!(
            "UPDATE thread_items SET read_state = 'read', revision = {NEXT_REVISION} \
             WHERE thread = ?1 AND item_id = ?2 AND read_state = 'unread'"
        ),
        params![thread, item_id],
    )?;
    if changed == 0 {
        return Ok(None);
    }
    let sql = format!("SELECT {SELECT_COLS} FROM thread_items WHERE thread = ?1 AND item_id = ?2");
    let (_, item) = tx.query_row(&sql, params![thread, item_id], decode_row)?;
    let item = item?;
    Ok(Some((UpsertOutcome::Updated(item.position), item)))
}

pub(crate) fn upsert_in_tx(
    tx: &Connection,
    cached_next: &HashMap<String, u64>,
    local_next: &mut HashMap<String, u64>,
    item: NewThreadItem,
    redactor: Option<&Redactor>,
) -> Result<(UpsertOutcome, ThreadItem)> {
    let existing = stored_twin(tx, &item)?;
    let payload = serde_json::to_string(&item.body).expect("thread item body serialises");
    let kind = item.body.kind_name();
    let search_text = clean_search_text(&item.body.search_text(), redactor);
    if let Some((rowid, pos, was_streaming)) = existing {
        let pos = Pos(pos as u64);
        if was_streaming == 0 {
            let sql = format!("SELECT {SELECT_COLS} FROM thread_items WHERE id = ?1");
            let (_, stored) = tx.query_row(&sql, params![rowid], decode_row)?;
            return Ok((UpsertOutcome::Duplicate(pos), stored?));
        }
        let updated_item = item;
        tx.execute(
            &format!(
                "UPDATE thread_items \
                 SET kind = ?2, visibility = ?3, streaming = ?4, read_state = COALESCE(?5, read_state), \
                     payload = ?6, search_text = ?7, task_id = COALESCE(?8, task_id), \
                     turn = COALESCE(?9, turn), revision = {NEXT_REVISION} \
                 WHERE id = ?10"
            ),
            params![
                &updated_item.thread,
                kind,
                updated_item.visibility.as_str(),
                i64::from(updated_item.streaming),
                updated_item.read_state.map(ReadState::as_str),
                payload,
                search_text,
                updated_item.task_id.map(|t| t.to_string()),
                updated_item.turn.map(i64::from),
                rowid,
            ],
        )?;
        let sql = format!("SELECT {SELECT_COLS} FROM thread_items WHERE id = ?1");
        let (_, stored) = tx.query_row(&sql, params![rowid], decode_row)?;
        return Ok((UpsertOutcome::Updated(pos), stored?));
    }
    let pos = next_position(tx, cached_next, local_next, &item.thread)?;
    let after: i64 = tx.query_row(
        &format!(
            "INSERT INTO thread_items \
             (thread, thread_kind, position, item_id, run_id, lease, thread_run, parent_call, \
              agent_id, task_id, turn, author, at, kind, visibility, streaming, read_state, \
              payload, search_text, revision, after) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, \
              ?18, ?19, {NEXT_REVISION}, {LOG_HEAD}) RETURNING after"
        ),
        params![
            &item.thread,
            item.thread_kind.as_str(),
            pos as i64,
            &item.item_id,
            item.run_id.map(|r| r.to_string()),
            item.lease.map(|l| l.to_string()),
            item.lease.map(|l| l.run.to_string()),
            item.parent_call.as_deref(),
            item.agent_id.map(|a| a.to_string()),
            item.task_id.map(|t| t.to_string()),
            item.turn.map(i64::from),
            &item.author,
            item.at.as_millis() as i64,
            kind,
            item.visibility.as_str(),
            i64::from(item.streaming),
            item.read_state.map(ReadState::as_str),
            payload,
            search_text,
        ],
        |r| r.get(0),
    )?;
    local_next.insert(item.thread.clone(), pos + 1);
    let pos = Pos(pos);
    let stored = item.into_stored(pos, Seq(after as u64));
    Ok((UpsertOutcome::Inserted(pos), stored))
}

fn stored_twin(tx: &Connection, item: &NewThreadItem) -> Result<Option<(i64, i64, i64)>> {
    let row = |r: &rusqlite::Row<'_>| Ok((r.get(0)?, r.get(1)?, r.get(2)?));
    let found = match (item.thread_kind, item.agent_id) {
        (ThreadKind::Run, Some(agent)) => tx
            .query_row(
                "SELECT id, position, streaming FROM thread_items \
                 WHERE agent_id = ?1 AND item_id = ?2 AND thread_kind = 'run'",
                params![agent.to_string(), &item.item_id],
                row,
            )
            .optional()?,
        _ => tx
            .query_row(
                "SELECT id, position, streaming FROM thread_items \
                 WHERE thread = ?1 AND item_id = ?2",
                params![&item.thread, &item.item_id],
                row,
            )
            .optional()?,
    };
    Ok(found)
}

fn next_position(
    tx: &Connection,
    cached_next: &HashMap<String, u64>,
    local_next: &HashMap<String, u64>,
    thread: &str,
) -> Result<u64> {
    if let Some(&n) = local_next.get(thread) {
        return Ok(n);
    }
    if let Some(&n) = cached_next.get(thread) {
        return Ok(n);
    }
    let last: Option<i64> = tx.query_row(
        "SELECT MAX(position) FROM thread_items WHERE thread = ?1",
        params![thread],
        |r| r.get(0),
    )?;
    Ok(last.map_or(1, |l| l as u64 + 1))
}

fn read_thread_conn(
    conn: &Connection,
    thread: &str,
    after: Option<Pos>,
    limit: usize,
) -> Result<Vec<ThreadItem>> {
    let sql = format!(
        "SELECT {SELECT_COLS} FROM thread_items \
         WHERE thread = ?1 AND position > ?2 ORDER BY position ASC LIMIT ?3"
    );
    let mut stmt = conn.prepare_cached(&sql)?;
    let rows = stmt.query_map(
        params![thread, after.map_or(0, |p| p.0) as i64, limit as i64],
        decode_row,
    )?;
    collect_items(rows)
}

fn send_backlog(
    conn: &Connection,
    thread: &str,
    after: Option<Pos>,
    tx: &UnboundedSender<ThreadItem>,
) -> Result<i64> {
    let seen: i64 = conn.query_row(
        "SELECT coalesce(max(revision), 0) FROM thread_items WHERE thread = ?1",
        params![thread],
        |r| r.get(0),
    )?;
    let mut from = after;
    loop {
        let page = read_thread_conn(conn, thread, from, 1000)?;
        let Some(last) = page.last().map(|i| i.position) else {
            return Ok(seen);
        };
        from = Some(last);
        for item in page {
            let _ = tx.send(item);
        }
    }
}

fn read_revised(conn: &Connection, thread: &str, seen: i64) -> Result<Vec<ThreadItem>> {
    let sql = format!(
        "SELECT {SELECT_COLS} FROM thread_items WHERE thread = ?1 AND revision > ?2 ORDER BY position"
    );
    let mut stmt = conn.prepare_cached(&sql)?;
    let rows = stmt.query_map(params![thread, seen], decode_row)?;
    rows.map(|row| row?.1).collect()
}

fn read_position(conn: &Connection, thread: &str, position: Pos) -> Result<ThreadItem> {
    let sql = format!("SELECT {SELECT_COLS} FROM thread_items WHERE thread = ?1 AND position = ?2");
    let (_, item) = conn.query_row(&sql, params![thread, position.0 as i64], decode_row)?;
    item
}

fn read_agent_conn(
    conn: &Connection,
    agent: AgentId,
    after: Option<Pos>,
    limit: usize,
) -> Result<Vec<(Pos, ThreadItem)>> {
    let sql = format!(
        "SELECT {SELECT_COLS} FROM thread_items \
         WHERE agent_id = ?1 AND thread_kind = 'run' AND id > ?2 ORDER BY id ASC LIMIT ?3"
    );
    let mut stmt = conn.prepare_cached(&sql)?;
    let rows = stmt.query_map(
        params![
            agent.to_string(),
            after.map_or(0, |p| p.0) as i64,
            limit as i64
        ],
        decode_row,
    )?;
    let mut out = Vec::new();
    for row in rows {
        let (rowid, item) = row?;
        out.push((Pos(rowid), item?));
    }
    Ok(out)
}

fn collect_items(
    rows: impl Iterator<Item = rusqlite::Result<(u64, Result<ThreadItem>)>>,
) -> Result<Vec<ThreadItem>> {
    let mut out = Vec::new();
    for row in rows {
        let (_, item) = row?;
        out.push(item?);
    }
    Ok(out)
}

fn decode_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<(u64, Result<ThreadItem>)> {
    let rowid = r.get::<_, i64>(0)? as u64;
    let thread: String = r.get(1)?;
    let thread_kind: String = r.get(2)?;
    let position = r.get::<_, i64>(3)? as u64;
    let item_id: String = r.get(4)?;
    let run_id: Option<String> = r.get(5)?;
    let lease: Option<String> = r.get(6)?;
    let parent_call: Option<String> = r.get(7)?;
    let agent_id: Option<String> = r.get(8)?;
    let task_id: Option<String> = r.get(9)?;
    let turn: Option<i64> = r.get(10)?;
    let author: String = r.get(11)?;
    let at = r.get::<_, i64>(12)? as u64;
    let visibility: String = r.get(13)?;
    let streaming: i64 = r.get(14)?;
    let read_state: Option<String> = r.get(15)?;
    let payload: String = r.get(16)?;
    let after = r.get::<_, i64>(17)? as u64;
    let item = (|| {
        let parse = |column: &'static str, value: Option<String>| Cell {
            rowid,
            column,
            value,
        };
        Ok(ThreadItem {
            thread,
            thread_kind: parse("thread_kind", Some(thread_kind)).required()?,
            position: Pos(position),
            after: Seq(after),
            item_id,
            run_id: parse("run_id", run_id).optional()?,
            lease: parse("lease", lease).optional()?,
            parent_call,
            agent_id: parse("agent_id", agent_id).optional()?,
            task_id: parse("task_id", task_id).optional()?,
            turn: parse("turn", turn.map(|t| t.to_string())).optional()?,
            author,
            at: Timestamp::from_millis(at),
            visibility: parse("visibility", Some(visibility)).required()?,
            streaming: streaming != 0,
            read_state: parse("read_state", read_state).optional()?,
            body: serde_json::from_str(&payload).map_err(|source| Error::Undecodable {
                table: "thread_items",
                row: rowid,
                source,
            })?,
        })
    })();
    Ok((rowid, item))
}

struct Cell {
    rowid: u64,
    column: &'static str,
    value: Option<String>,
}

impl Cell {
    fn optional<T: std::str::FromStr>(self) -> Result<Option<T>> {
        let Some(value) = self.value else {
            return Ok(None);
        };
        match value.parse() {
            Ok(parsed) => Ok(Some(parsed)),
            Err(_) => Err(Error::BadValue {
                table: "thread_items",
                row: self.rowid,
                column: self.column,
                value,
            }),
        }
    }

    fn required<T: std::str::FromStr>(self) -> Result<T> {
        let (rowid, column) = (self.rowid, self.column);
        self.optional()?.ok_or(Error::BadValue {
            table: "thread_items",
            row: rowid,
            column,
            value: String::new(),
        })
    }
}
