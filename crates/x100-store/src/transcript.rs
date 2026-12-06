//! Agents' transcripts: every turn of every driver an agent has had, in x100's own format, so no
//! provider's own transcript is relied on.
//!
//! A transcript is too large and too chatty for the event log, so it has its own table and its own
//! connection. Entries are numbered from 1 per agent, which is the position a reader resumes from.
//!
//! An agent may serve several tasks at once, so a thread is not a stretch of positions: it is the
//! entries of one driver whose `parent` is the same, which the indexes on the entry's own fields
//! find. They are indexes on expressions over the stored text, so an entry written before threads
//! existed is found by them too and nothing is migrated. An entry that names a `source` is stored
//! once: the check and the insert are one step under the lock, and a follower hears only of what
//! was stored.

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard};

use rusqlite::{Connection, params};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use x100_core::event::Seq;
use x100_core::id::{AgentId, DriverId, TaskId};
use x100_core::time::Timestamp;
use x100_core::transcript::{Entry, Pos};

use crate::db::{self, Durability};
use crate::error::{Error, Result};

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS transcript (
    agent TEXT NOT NULL,
    pos   INTEGER NOT NULL,
    entry TEXT NOT NULL,
    PRIMARY KEY (agent, pos)
) STRICT, WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS transcript_thread
    ON transcript (agent, json_extract(entry, '$.driver'), json_extract(entry, '$.parent'), pos);
CREATE UNIQUE INDEX IF NOT EXISTS transcript_source
    ON transcript (agent, json_extract(entry, '$.source'))
    WHERE json_extract(entry, '$.source') IS NOT NULL;
CREATE INDEX IF NOT EXISTS transcript_kind
    ON transcript (agent, json_extract(entry, '$.item.type'), pos);";

/// The stored text's fields the indexes are on. A query must spell them as the index does.
const DRIVER: &str = "json_extract(entry, '$.driver')";
const PARENT: &str = "json_extract(entry, '$.parent')";
const KIND: &str = "json_extract(entry, '$.item.type')";
const SOURCE: &str = "json_extract(entry, '$.source')";

/// What a thread holds, without reading it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ThreadSummary {
    pub driver: DriverId,
    /// `None` for the driver's own thread.
    pub call: Option<String>,
    pub entries: u64,
    pub first: Pos,
    pub last: Pos,
    pub started: Timestamp,
    pub latest: Timestamp,
    /// The task its latest entry names, else its first.
    pub task: Option<TaskId>,
    /// None of its entries names a task or a turn: written before threads were kept.
    pub historical: bool,
}

/// What a transcript follower receives.
pub type FollowEntries = UnboundedReceiver<(Pos, Entry)>;

/// All agents' transcripts in one project. Cloning shares it. Methods block on SQLite.
#[derive(Clone)]
pub struct Transcripts {
    inner: Arc<Mutex<Inner>>,
    /// Asked for the log's last event as each entry is stored, so the entry says what it came
    /// after. Asked before this store's lock is taken: a reader of the log may hold its lock and
    /// ask for this one, and neither may wait for the other.
    anchor: Arc<std::sync::OnceLock<Anchor>>,
}

/// Where the project's log is now: its last event's number.
pub type Anchor = Box<dyn Fn() -> Option<Seq> + Send + Sync>;

struct Inner {
    conn: Connection,
    next: HashMap<AgentId, u64>,
    followers: HashMap<AgentId, Vec<UnboundedSender<(Pos, Entry)>>>,
    /// Told that an agent's transcript grew, without what it gained: a thread's reader reads
    /// from its own cursor, and only needs to know when to.
    watchers: HashMap<AgentId, Vec<UnboundedSender<()>>>,
}

impl Transcripts {
    /// Opens the transcript table in the database at `path`, which the event log also uses.
    pub fn open(path: &Path) -> Result<Self> {
        let conn = db::connect(path, Durability::Normal)?;
        db::migrate(&conn, SCHEMA)?;
        Ok(Self {
            inner: Arc::new(Mutex::new(Inner {
                conn,
                next: HashMap::new(),
                followers: HashMap::new(),
                watchers: HashMap::new(),
            })),
            anchor: Arc::default(),
        })
    }

    /// Has each entry stored from now on say which event of the project's log it came after,
    /// unless it says already.
    pub(crate) fn anchored_to(&self, anchor: Anchor) {
        let _ = self.anchor.set(anchor);
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().expect("transcript lock poisoned")
    }

    /// Appends one entry to an agent's transcript and returns its position. An entry whose
    /// `source` is stored already is not an entry to append: use [`Transcripts::admit`] for those.
    pub fn append(&self, agent: AgentId, entry: Entry) -> Result<Pos> {
        let source = entry.source.clone().unwrap_or_default();
        self.admit(agent, entry)?
            .ok_or(Error::AlreadyStored(source))
    }

    /// Appends one entry unless its `source` is stored already for the agent, and returns its
    /// position, or `None` when it was not stored again. A source that arrives twice, after a
    /// session file is read again or a provider session is resumed, is one entry; two entries of
    /// equal text with different sources are two. Followers are told of an entry only once it is
    /// stored.
    pub fn admit(&self, agent: AgentId, mut entry: Entry) -> Result<Option<Pos>> {
        if entry.after.is_none() {
            entry.after = self.anchor.get().and_then(|anchor| anchor());
        }
        let mut g = self.lock();
        let pos = g.next_pos(agent)?;
        let text = serde_json::to_string(&entry).expect("an entry serialises");
        // The write lock is taken before the check, not after it: a transaction that reads first
        // and then writes is refused at once, with no wait, when the project's log wrote between
        // the two, since both are in one database.
        let tx = g
            .conn
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        if let Some(source) = &entry.source {
            let seen: bool = tx.query_row(
                &format!(
                    "SELECT EXISTS (SELECT 1 FROM transcript \
                     WHERE agent = ?1 AND {SOURCE} IS NOT NULL AND {SOURCE} = ?2)"
                ),
                params![agent.to_string(), source],
                |r| r.get(0),
            )?;
            if seen {
                return Ok(None);
            }
        }
        tx.execute(
            "INSERT INTO transcript (agent, pos, entry) VALUES (?1, ?2, ?3)",
            params![agent.to_string(), pos as i64, text],
        )?;
        tx.commit()?;
        g.next.insert(agent, pos + 1);
        let pos = Pos(pos);
        if let Some(fs) = g.followers.get_mut(&agent) {
            fs.retain(|f| f.send((pos, entry.clone())).is_ok());
        }
        if let Some(ws) = g.watchers.get_mut(&agent) {
            ws.retain(|w| w.send(()).is_ok());
        }
        Ok(Some(pos))
    }

    /// A receiver that gets a message each time an entry is stored for the agent from now on. A
    /// reader that registers before it reads misses nothing: what is stored after is announced,
    /// and what was stored before is read.
    pub fn watch(&self, agent: AgentId) -> UnboundedReceiver<()> {
        let (tx, rx) = unbounded_channel();
        self.lock().watchers.entry(agent).or_default().push(tx);
        rx
    }

    /// Up to `limit` entries of one thread after `after`, in order: the driver's own thread for
    /// `call` of `None`, a subagent's for its spawning call.
    pub fn read_thread(
        &self,
        agent: AgentId,
        driver: DriverId,
        call: Option<&str>,
        after: Option<Pos>,
        limit: usize,
    ) -> Result<Vec<(Pos, Entry)>> {
        let g = self.lock();
        let sql = format!(
            "SELECT pos, entry FROM transcript INDEXED BY transcript_thread \
             WHERE agent = ?1 AND {DRIVER} = ?2 AND {parent} AND pos > ?4 ORDER BY pos LIMIT ?5",
            parent = if call.is_some() {
                format!("{PARENT} = ?3")
            } else {
                // `?3` is bound to nothing here, and is named only so the same parameters bind.
                format!("{PARENT} IS NULL AND ?3 IS NULL")
            }
        );
        let mut stmt = g.conn.prepare_cached(&sql)?;
        let rows = stmt.query_map(
            params![
                agent.to_string(),
                driver.to_string(),
                call,
                after.map_or(0, |p| p.0) as i64,
                limit as i64
            ],
            |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)),
        )?;
        decode(rows)
    }

    /// The entries of one kind of a driver's own thread, such as `subagent`, in order.
    pub fn read_kind(
        &self,
        agent: AgentId,
        driver: DriverId,
        kind: &str,
    ) -> Result<Vec<(Pos, Entry)>> {
        let g = self.lock();
        let sql = format!(
            "SELECT pos, entry FROM transcript INDEXED BY transcript_kind \
             WHERE agent = ?1 AND {KIND} = ?2 AND {DRIVER} = ?3 AND {PARENT} IS NULL ORDER BY pos"
        );
        let mut stmt = g.conn.prepare_cached(&sql)?;
        let rows = stmt.query_map(params![agent.to_string(), kind, driver.to_string()], |r| {
            Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?))
        })?;
        decode(rows)
    }

    /// Every thread of an agent: each driver's own, and each subagent's under it.
    pub fn threads(&self, agent: AgentId) -> Result<Vec<ThreadSummary>> {
        let g = self.lock();
        let sql = format!(
            "SELECT {DRIVER}, {PARENT}, COUNT(*), MIN(pos), MAX(pos) FROM transcript \
             WHERE agent = ?1 GROUP BY 1, 2 ORDER BY 4"
        );
        let mut stmt = g.conn.prepare_cached(&sql)?;
        let rows: Vec<(String, Option<String>, i64, i64, i64)> = stmt
            .query_map(params![agent.to_string()], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
            })?
            .collect::<std::result::Result<_, _>>()?;
        let at = |pos: i64| -> Result<Entry> {
            let text: String = g.conn.query_row(
                "SELECT entry FROM transcript WHERE agent = ?1 AND pos = ?2",
                params![agent.to_string(), pos],
                |r| r.get(0),
            )?;
            serde_json::from_str(&text).map_err(|source| Error::Undecodable {
                table: "transcript",
                row: pos as u64,
                source,
            })
        };
        let mut out = Vec::new();
        for (driver, call, entries, first, last) in rows {
            let Ok(driver) = driver.parse() else { continue };
            let (a, b) = (at(first)?, at(last)?);
            out.push(ThreadSummary {
                driver,
                call,
                entries: entries as u64,
                first: Pos(first as u64),
                last: Pos(last as u64),
                started: a.at,
                latest: b.at,
                task: b.task.or(a.task),
                historical: a.task.is_none() && b.task.is_none() && b.turn.is_none(),
            });
        }
        Ok(out)
    }

    /// The last position of an agent's transcript, or `None` if it has no entries.
    pub fn last(&self, agent: AgentId) -> Result<Option<Pos>> {
        let n = self.lock().next_pos(agent)?;
        Ok((n > 1).then_some(Pos(n - 1)))
    }

    /// Up to `limit` entries after `after` (from the start for `None`), in order.
    pub fn read(
        &self,
        agent: AgentId,
        after: Option<Pos>,
        limit: usize,
    ) -> Result<Vec<(Pos, Entry)>> {
        read(&self.lock().conn, agent, after, limit)
    }

    /// A receiver of every entry after `after`: the stored ones first, then new ones as they are
    /// appended. Registered under the same lock as appends, so none is missed or repeated.
    pub fn follow(&self, agent: AgentId, after: Option<Pos>) -> Result<FollowEntries> {
        let mut g = self.lock();
        let (tx, rx) = unbounded_channel();
        let mut from = after;
        loop {
            let page = read(&g.conn, agent, from, 1000)?;
            let Some(last) = page.last().map(|(p, _)| *p) else {
                break;
            };
            from = Some(last);
            for item in page {
                let _ = tx.send(item);
            }
        }
        g.followers.entry(agent).or_default().push(tx);
        Ok(rx)
    }
}

impl Inner {
    fn next_pos(&mut self, agent: AgentId) -> Result<u64> {
        if let Some(n) = self.next.get(&agent) {
            return Ok(*n);
        }
        let last: Option<i64> = self.conn.query_row(
            "SELECT MAX(pos) FROM transcript WHERE agent = ?1",
            params![agent.to_string()],
            |r| r.get(0),
        )?;
        let n = last.map_or(1, |l| l as u64 + 1);
        self.next.insert(agent, n);
        Ok(n)
    }
}

fn read(
    conn: &Connection,
    agent: AgentId,
    after: Option<Pos>,
    limit: usize,
) -> Result<Vec<(Pos, Entry)>> {
    let mut stmt = conn.prepare_cached(
        "SELECT pos, entry FROM transcript WHERE agent = ?1 AND pos > ?2 ORDER BY pos LIMIT ?3",
    )?;
    let rows = stmt.query_map(
        params![
            agent.to_string(),
            after.map_or(0, |p| p.0) as i64,
            limit as i64
        ],
        |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)),
    )?;
    decode(rows)
}

fn decode(
    rows: impl Iterator<Item = rusqlite::Result<(i64, String)>>,
) -> Result<Vec<(Pos, Entry)>> {
    let mut out = Vec::new();
    for row in rows {
        let (pos, text) = row?;
        let entry = serde_json::from_str(&text).map_err(|source| Error::Undecodable {
            table: "transcript",
            row: pos as u64,
            source,
        })?;
        out.push((Pos(pos as u64), entry));
    }
    Ok(out)
}

impl Transcripts {
    pub(crate) fn thread_sources(
        &self,
        agent: AgentId,
        run: Option<DriverId>,
        after: Option<Pos>,
        limit: usize,
    ) -> Result<Vec<(Pos, Entry)>> {
        let g = self.lock();
        let sql=format!("SELECT pos,entry FROM transcript WHERE agent=?1 AND pos>?2 AND (?3 IS NULL OR {DRIVER}=?3)
          AND {KIND} IN ('text','thinking','input','tool_call','subagent','usage') ORDER BY pos LIMIT ?4");
        let mut stmt = g.conn.prepare_cached(&sql)?;
        decode(stmt.query_map(
            params![
                agent.to_string(),
                after.map_or(0, |p| p.0),
                run.map(|d| d.to_string()),
                limit
            ],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?)
    }
    pub(crate) fn index_threads(&self, clean: crate::thread_index::Clean) -> Result<()> {
        crate::thread_index::install(&self.lock().conn, clean, true)
    }
}

#[cfg(test)]
mod lock_order_tests {
    use super::*;
    use x100_core::transcript::Item;

    #[test]
    fn admit_queries_anchor_before_taking_transcript_lock() {
        let dir = tempfile::tempdir().unwrap();
        let transcripts = Transcripts::open(&dir.path().join("project.db")).unwrap();
        let probe = transcripts.clone();
        transcripts.anchored_to(Box::new(move || {
            let guard = probe.inner.try_lock();
            assert!(
                guard.is_ok(),
                "transcript lock must not be held while querying anchor"
            );
            drop(guard);
            Some(Seq(42))
        }));
        let agent = AgentId::from_u128(1);
        let driver = DriverId::from_u128(1);
        let entry = Entry::new(
            Timestamp::from_millis(1),
            driver,
            Item::Text {
                text: "anchored".into(),
            },
        );
        let pos = transcripts.admit(agent, entry).unwrap().unwrap();
        let stored = transcripts.read(agent, None, 10).unwrap();
        assert_eq!(stored.len(), 1);
        assert_eq!(stored[0].0, pos);
        assert_eq!(stored[0].1.after, Some(Seq(42)));
    }
}
