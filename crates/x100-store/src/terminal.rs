use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard};

use rusqlite::{Connection, params};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use x100_core::id::DriverId;
use x100_core::terminal::{Chunk, TermPos};

use crate::db::{self, Durability};
use crate::error::{Error, Result};

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS terminal (
    connection TEXT NOT NULL,
    pos   INTEGER NOT NULL,
    chunk TEXT NOT NULL,
    PRIMARY KEY (connection, pos)
) STRICT, WITHOUT ROWID;";

pub type FollowChunks = UnboundedReceiver<(TermPos, Chunk)>;

#[derive(Clone)]
pub struct Terminals {
    inner: Arc<Mutex<Inner>>,
}

struct Inner {
    conn: Connection,
    next: HashMap<DriverId, u64>,
    followers: HashMap<DriverId, Vec<UnboundedSender<(TermPos, Chunk)>>>,
}

impl Terminals {
    pub fn open(path: &Path) -> Result<Self> {
        let conn = db::connect(path, Durability::Normal)?;
        db::migrate(&conn, "terminal", SCHEMA)?;
        Ok(Self {
            inner: Arc::new(Mutex::new(Inner {
                conn,
                next: HashMap::new(),
                followers: HashMap::new(),
            })),
        })
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().expect("terminal lock poisoned")
    }

    pub fn append(&self, lease: DriverId, chunk: Chunk) -> Result<TermPos> {
        let mut g = self.lock();
        let pos = g.next_pos(lease)?;
        let text = serde_json::to_string(&chunk).expect("a chunk serialises");
        let tx = g.conn.transaction()?;
        tx.execute(
            "INSERT INTO terminal (connection, pos, chunk) VALUES (?1, ?2, ?3)",
            params![lease.to_string(), pos as i64, text],
        )?;
        tx.commit()?;
        g.next.insert(lease, pos + 1);
        let pos = TermPos(pos);
        if let Some(fs) = g.followers.get_mut(&lease) {
            fs.retain(|f| f.send((pos, chunk.clone())).is_ok());
        }
        Ok(pos)
    }

    pub fn last(&self, lease: DriverId) -> Result<Option<TermPos>> {
        let n = self.lock().next_pos(lease)?;
        Ok((n > 1).then_some(TermPos(n - 1)))
    }

    pub fn read(
        &self,
        lease: DriverId,
        after: Option<TermPos>,
        limit: usize,
    ) -> Result<Vec<(TermPos, Chunk)>> {
        read(&self.lock().conn, lease, after, limit)
    }

    pub fn follow(&self, lease: DriverId, after: Option<TermPos>) -> Result<FollowChunks> {
        let mut g = self.lock();
        let (tx, rx) = unbounded_channel();
        let mut from = after;
        loop {
            let page = read(&g.conn, lease, from, 1000)?;
            let Some(last) = page.last().map(|(p, _)| *p) else {
                break;
            };
            from = Some(last);
            for item in page {
                let _ = tx.send(item);
            }
        }
        g.followers.entry(lease).or_default().push(tx);
        Ok(rx)
    }
}

impl Inner {
    fn next_pos(&mut self, lease: DriverId) -> Result<u64> {
        if let Some(n) = self.next.get(&lease) {
            return Ok(*n);
        }
        let last: Option<i64> = self.conn.query_row(
            "SELECT MAX(pos) FROM terminal WHERE connection = ?1",
            params![lease.to_string()],
            |r| r.get(0),
        )?;
        let n = last.map_or(1, |l| l as u64 + 1);
        self.next.insert(lease, n);
        Ok(n)
    }
}

fn read(
    conn: &Connection,
    lease: DriverId,
    after: Option<TermPos>,
    limit: usize,
) -> Result<Vec<(TermPos, Chunk)>> {
    let mut stmt = conn.prepare_cached(
        "SELECT pos, chunk FROM terminal WHERE connection = ?1 AND pos > ?2 ORDER BY pos LIMIT ?3",
    )?;
    let rows = stmt.query_map(
        params![
            lease.to_string(),
            after.map_or(0, |p| p.0) as i64,
            limit as i64
        ],
        |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)),
    )?;
    let mut out = Vec::new();
    for row in rows {
        let (pos, text) = row?;
        let chunk = serde_json::from_str(&text).map_err(|source| Error::Undecodable {
            table: "terminal",
            row: pos as u64,
            source,
        })?;
        out.push((TermPos(pos as u64), chunk));
    }
    Ok(out)
}
