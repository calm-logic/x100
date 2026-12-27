CREATE TABLE events (
    seq   INTEGER PRIMARY KEY,
    at    INTEGER NOT NULL,
    by    TEXT NOT NULL,
    event TEXT NOT NULL
) STRICT;
CREATE TABLE thread_items (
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
CREATE UNIQUE INDEX thread_items_agent_item
    ON thread_items (agent_id, item_id)
    WHERE thread_kind = 'run' AND agent_id IS NOT NULL;
CREATE INDEX thread_items_thread_revision
    ON thread_items (thread, revision);
CREATE INDEX thread_items_run_pos
    ON thread_items (run_id, position)
    WHERE run_id IS NOT NULL;
CREATE INDEX thread_items_task_at
    ON thread_items (task_id, at, id)
    WHERE task_id IS NOT NULL;
CREATE INDEX thread_items_agent_at
    ON thread_items (agent_id, at, id)
    WHERE agent_id IS NOT NULL;
CREATE INDEX thread_items_thread_turn_pos
    ON thread_items (thread, turn, position)
    WHERE turn IS NOT NULL;
CREATE INDEX thread_items_kind_at
    ON thread_items (kind, at, id);
CREATE INDEX thread_items_at
    ON thread_items (at, id);
CREATE INDEX thread_items_thread_kind_pos
    ON thread_items (thread_kind, thread, position);
CREATE INDEX thread_items_thread_run
    ON thread_items (thread_run)
    WHERE thread_run IS NOT NULL;
CREATE VIRTUAL TABLE thread_items_fts USING fts5(
    search_text,
    content='thread_items',
    content_rowid='id',
    tokenize='unicode61'
);
CREATE TRIGGER thread_items_ai AFTER INSERT ON thread_items BEGIN
    INSERT INTO thread_items_fts(rowid, search_text) VALUES (new.id, new.search_text);
END;
CREATE TRIGGER thread_items_ad AFTER DELETE ON thread_items BEGIN
    INSERT INTO thread_items_fts(thread_items_fts, rowid, search_text)
    VALUES ('delete', old.id, old.search_text);
END;
CREATE TRIGGER thread_items_au AFTER UPDATE OF search_text ON thread_items BEGIN
    INSERT INTO thread_items_fts(thread_items_fts, rowid, search_text)
    VALUES ('delete', old.id, old.search_text);
    INSERT INTO thread_items_fts(rowid, search_text) VALUES (new.id, new.search_text);
END;
CREATE TABLE terminal (
    lease TEXT NOT NULL,
    pos   INTEGER NOT NULL,
    chunk TEXT NOT NULL,
    PRIMARY KEY (lease, pos)
) STRICT, WITHOUT ROWID;
PRAGMA user_version = 2;
