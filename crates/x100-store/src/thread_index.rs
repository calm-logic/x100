//! SQLite maintains the search projection in the same transaction as its source row.
//! The daemon supplies the vault redactor before it opens a project to callers.

use std::collections::HashSet;
use std::sync::Arc;

use rusqlite::{Connection, functions::FunctionFlags};
use x100_core::event::ProjectEvent;
use x100_core::message::Route;
use x100_core::transcript::{Entry, Item, SubEvent};

use crate::{ProjectStore, Result};

pub(crate) type Clean = Arc<dyn Fn(&str) -> String + Send + Sync>;
pub(crate) type Locations = HashSet<(String, u64)>;

const HIDDEN: &str =
    "(SELECT json_group_array(json_extract(event,'$.objective_set.objective.command'))
    FROM events WHERE json_type(event,'$.objective_set') IS NOT NULL)";

pub(crate) fn task_text(event: x100_core::task::TaskEvent) -> Option<String> {
    use x100_core::task::{TaskEvent, Verdict};
    match event {
        TaskEvent::Cancelled { reason } | TaskEvent::Reviewed(Verdict::Discard { reason }) => {
            Some(reason)
        }
        TaskEvent::Reported(report) => Some(report.summary),
        TaskEvent::ProgressNoted(progress) => Some(progress.note),
        TaskEvent::Reviewed(Verdict::SendBack { note, .. }) => Some(note),
        TaskEvent::MergeFailed { conflict, .. } => Some(conflict),
        _ => None,
    }
}

fn event_text(event: ProjectEvent) -> Option<String> {
    match event {
        ProjectEvent::TaskOpened { task, .. } => Some(format!("{} {}", task.title, task.ask)),
        ProjectEvent::Task { event, .. } => task_text(event),
        ProjectEvent::Commented(c) => Some(c.body),
        ProjectEvent::MessageSent(m)
            if matches!(
                m.route,
                Route::BuilderToCeo | Route::CeoToBuilder | Route::DaemonToBuilder
            ) =>
        {
            Some(m.body)
        }
        _ => None,
    }
}

fn entry_text(entry: Entry) -> Option<String> {
    match entry.item {
        Item::Input { text, .. } | Item::Text { text } | Item::Thinking { text } => Some(text),
        Item::ToolCall { name, input, .. } => Some(format!("{name} {input}")),
        Item::Subagent {
            event: SubEvent::Started { description, .. },
            ..
        } => description,
        _ => None,
    }
}

fn json_error(e: serde_json::Error) -> rusqlite::Error {
    rusqlite::Error::UserFunctionError(Box::new(e))
}

pub(crate) fn install(conn: &Connection, clean: Clean, transcript: bool) -> Result<()> {
    // Each writer owns its temporary trigger and function. A fold-only reader never writes an index.
    conn.create_scalar_function("thread_words", 2, FunctionFlags::SQLITE_UTF8, move |cx| {
        let source = cx.get::<String>(0)?;
        let body = if transcript {
            entry_text(serde_json::from_str(&source).map_err(json_error)?)
        } else {
            event_text(serde_json::from_str(&source).map_err(json_error)?)
        };
        let Some(mut body) = body else {
            return Ok(None);
        };
        for command in
            serde_json::from_str::<Vec<String>>(&cx.get::<String>(1)?).map_err(json_error)?
        {
            if !command.is_empty() {
                body = body.replace(&command, "[redacted]");
            }
        }
        Ok(Some(clean(&body)))
    })?;
    conn.execute_batch("CREATE VIRTUAL TABLE IF NOT EXISTS thread_words_fts USING fts5(source UNINDEXED,pos UNINDEXED,body);
        CREATE INDEX IF NOT EXISTS thread_hidden_events ON events(seq) WHERE json_type(event,'$.objective_set') IS NOT NULL;")?;
    let (source, table, pos, doc, condition) = if transcript {
        (
            "agent",
            "transcript",
            "pos",
            "entry",
            "json_extract(entry,'$.item.type') IN ('input','text','thinking','tool_call','subagent')",
        )
    } else {
        (
            "'event'",
            "events",
            "seq",
            "event",
            "(json_type(event,'$.commented') IS NOT NULL OR json_type(event,'$.message_sent') IS NOT NULL OR json_type(event,'$.task_opened') IS NOT NULL OR json_type(event,'$.task.event') IS NOT NULL)",
        )
    };
    let new_source = if transcript { "NEW.agent" } else { "'event'" };
    let trigger=format!("CREATE TEMP TRIGGER IF NOT EXISTS thread_words_added AFTER INSERT ON {table}
        WHEN {} BEGIN INSERT INTO thread_words_fts(source,pos,body)
        SELECT {new_source},NEW.{pos},body FROM (SELECT thread_words(NEW.{doc},{HIDDEN}) AS body) WHERE body IS NOT NULL; END;",
        condition.replace(&format!("{doc},"),&format!("NEW.{doc},")));
    let tx = conn.unchecked_transaction()?;
    tx.execute_batch(&trigger)?;
    if !transcript {
        tx.execute_batch("CREATE TEMP TRIGGER IF NOT EXISTS thread_hidden_added AFTER INSERT ON events
            WHEN json_type(NEW.event,'$.objective_set') IS NOT NULL BEGIN UPDATE thread_words_fts
            SET body=replace(body,json_extract(NEW.event,'$.objective_set.objective.command'),'[redacted]')
            WHERE instr(body,json_extract(NEW.event,'$.objective_set.objective.command'))>0; END;")?;
    }
    let group = if transcript {
        "source != 'event'"
    } else {
        "source = 'event'"
    };
    tx.execute_batch(&format!(
        "DELETE FROM thread_words_fts WHERE {group};
        INSERT INTO thread_words_fts(source,pos,body)
        WITH projection AS MATERIALIZED (SELECT {source} AS origin, {pos} AS location,
        thread_words({doc},{HIDDEN}) AS words FROM {table} WHERE {condition})
        SELECT origin,location,words FROM projection WHERE words IS NOT NULL;"
    ))?;
    tx.commit()?;
    Ok(())
}

pub(crate) fn matches(conn: &Connection, words: &str, authorized: &Locations) -> Result<Locations> {
    let tx = conn.unchecked_transaction()?;
    tx.execute_batch("CREATE TEMP TABLE IF NOT EXISTS readable_passages(source TEXT, pos INTEGER, PRIMARY KEY(source,pos)) WITHOUT ROWID; DELETE FROM readable_passages")?;
    {
        let mut insert = tx.prepare_cached("INSERT INTO readable_passages VALUES(?1,?2)")?;
        for (source, pos) in authorized {
            insert.execute(rusqlite::params![source, pos])?;
        }
    }
    let hits = {
        let mut stmt = tx.prepare(
            "SELECT f.source,f.pos FROM thread_words_fts f JOIN readable_passages r
            ON r.source=f.source AND r.pos=f.pos WHERE thread_words_fts MATCH ?1",
        )?;
        stmt.query_map([words], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?
    };
    tx.commit()?;
    Ok(hits)
}

impl ProjectStore {
    /// Rebuilds from the stored source rows and enables indexing at admission on both writers.
    pub fn index_threads(
        &self,
        clean: impl Fn(&str) -> String + Send + Sync + 'static,
    ) -> Result<()> {
        let clean: Clean = Arc::new(clean);
        self.log.index_threads(clean.clone())?;
        self.transcripts.index_threads(clean)?;
        self.indexed
            .store(true, std::sync::atomic::Ordering::Release);
        Ok(())
    }
}
