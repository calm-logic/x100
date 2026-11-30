#!/usr/bin/env python3
"""One-off migration: `list_planned_tasks` becomes `search_tasks` in every project's log.

The tool `list_planned_tasks` took no arguments and listed the planned tasks. It is replaced by
`search_tasks`, a filtered search over every task, and the tool is gone without a compatibility
form. A log holds each call the agents made in the request of an `action_proposed` event, as
`{"list_planned_tasks": {}}`, and a build without the tool refuses to fold that event.

A row cannot be deleted: the log's sequence numbers must run 1, 2, 3 with no gap, and the
actions, notes and comments after it cite them. So each such row is rewritten in place to the
call it always meant, `{"search_tasks": {"status": ["new_idea"]}}`: the planned tasks, which is
what the old tool listed. Its sequence number, time, actor and its action id stay as they were,
and so does the reply the action carried, which is prose in the log and is kept as it was. The
transcripts quote the old name in the start packs they stored; that prose is history, and is
kept too. Every other row is left byte for byte.

Run it with the daemon stopped, on the daemon's data directory, before a build without the tool
opens the project. It does not depend on any other migration: scripts/drop-driver-set.py, which
ran before it on the logs that had a driver pin, has been removed from main since it ran.

    python3 scripts/migrate-planned-tasks.py ~/.local/share/x100

(`$X100_DATA_DIR`, or `$XDG_DATA_HOME/x100`, if the daemon uses one of those.) It refuses while a
daemon holds the data directory or any project in it, taking the lock the daemon takes. Before it
changes a project it copies the database beside it (through a temporary file, so an interrupted
copy is never mistaken for the copy), as
`projects/<id>/store.sqlite.pre-planned-tasks`, and it changes the rows in one SQLite transaction,
so a crash leaves the old log whole. Run twice, the second run changes nothing.

If it fails, or a project will not open afterwards, put the copy back with the daemon stopped,
removing the write-ahead files it no longer goes with:

    cd ~/.local/share/x100/projects/<id>
    rm -f store.sqlite-wal store.sqlite-shm
    cp store.sqlite.pre-planned-tasks store.sqlite

Decided by the owner on 2026-11-29: a change may break the log of a project in use only with a
tested one-off migration like this one, which is deleted in the next change after it has run.
"""

import fcntl
import json
import os
import sqlite3
import sys
from pathlib import Path

DATABASE = "store.sqlite"
BACKUP = DATABASE + ".pre-planned-tasks"
OLD_CALL = "list_planned_tasks"
NEW_CALL = {"search_tasks": {"status": ["new_idea"]}}


class Refused(Exception):
    pass


def locked(path):
    """Takes the lock the daemon takes on `path` (an exclusive `flock`, as Rust's
    `File::try_lock`), and keeps it until this process ends. Refuses if the daemon holds it."""
    f = open(path, "a")
    try:
        fcntl.flock(f, fcntl.LOCK_EX | fcntl.LOCK_NB)
    except BlockingIOError:
        f.close()
        raise Refused(
            f"{path} is held: a daemon has it open. Stop the daemon, and run this again once it "
            "has ended."
        )
    return f


def planned_call(event):
    """Whether `event` is an action that proposes `list_planned_tasks`."""
    proposed = event.get("action_proposed") if isinstance(event, dict) else None
    if not isinstance(proposed, dict):
        return False
    tool = (proposed.get("request") or {}).get("tool")
    call = tool.get("call") if isinstance(tool, dict) else None
    return isinstance(call, dict) and OLD_CALL in call


def rewritten(event):
    """The event with its call replaced by the search it always meant."""
    new = json.loads(json.dumps(event))
    new["action_proposed"]["request"]["tool"]["call"] = json.loads(json.dumps(NEW_CALL))
    return new


def plan(conn):
    """The rows to rewrite, as (seq, event text), and how many rows there are in all."""
    rows = conn.execute("SELECT seq, event FROM events ORDER BY seq").fetchall()
    replace = []
    for seq, text in rows:
        event = json.loads(text)
        if planned_call(event):
            replace.append((seq, json.dumps(rewritten(event), separators=(",", ":"), ensure_ascii=False)))
    return replace, len(rows)


def project_name(conn):
    name = None
    for (text,) in conn.execute("SELECT event FROM events ORDER BY seq"):
        event = json.loads(text)
        if not isinstance(event, dict):
            continue
        for key in ("set_up", "renamed"):
            if isinstance(event.get(key), dict) and event[key].get("name"):
                name = event[key]["name"]
    return name or "not named yet"


def event_rows(conn):
    """Every row of the log's events table, in sequence order."""
    return conn.execute("SELECT seq, at, by, event FROM events ORDER BY seq").fetchall()


def copy_state(path, rows):
    """How the file at `path` stands as a copy of the log whose rows are `rows`:
    "match" if it is a readable SQLite file, passes SQLite's integrity check, and holds exactly
    those rows; "different" if it is readable and holds other rows (a copy of another log, or of
    this one from before a change); "incomplete" if it is not a readable copy at all, such as a
    zero-byte file or a truncated one from an interrupted run."""
    try:
        # The URI is built from the path, so a directory name with '#', '?' or '%' is taken as
        # the path it is, not cut at the first one.
        uri = Path(os.path.abspath(path)).as_uri() + "?mode=ro"
        copy = sqlite3.connect(uri, uri=True)
        try:
            if copy.execute("PRAGMA integrity_check").fetchone()[0] != "ok":
                return "incomplete"
            held = copy.execute("SELECT seq, at, by, event FROM events ORDER BY seq").fetchall()
        finally:
            copy.close()
    except sqlite3.Error:
        return "incomplete"
    return "match" if held == rows else "different"


def publish_copy(conn, backup, rows):
    """Copies the log to a temporary sibling, checks that the copy holds the same rows, and renames
    it to `backup` only then, so `backup` is never a partial or wrong copy. A failed copy removes
    the temporary file and changes nothing."""
    tmp = backup + ".tmp"
    if os.path.exists(tmp):
        os.remove(tmp)
    try:
        copy = sqlite3.connect(tmp)
        try:
            conn.backup(copy)
        finally:
            copy.close()
        if copy_state(tmp, rows) != "match":
            raise Refused(f"the copy of the log to {tmp} did not check out; nothing was changed")
        os.replace(tmp, backup)
    except BaseException:
        if os.path.exists(tmp):
            os.remove(tmp)
        raise


def migrate(project_dir):
    db = os.path.join(project_dir, DATABASE)
    held = locked(os.path.join(project_dir, "store.lock"))
    try:
        conn = sqlite3.connect(db, isolation_level=None)
        try:
            tables = {r[0] for r in conn.execute("SELECT name FROM sqlite_master")}
            if "events" not in tables:
                raise Refused(f"{db} has no events table: it is not an x100 project's store")
            replace, total = plan(conn)
            label = f"{os.path.basename(project_dir)} ({project_name(conn)})"
            if not replace:
                print(f"{label}: no list_planned_tasks call, {total} events kept as they were")
                return 0
            backup = os.path.join(project_dir, BACKUP)
            rows = event_rows(conn)
            state = copy_state(backup, rows) if os.path.exists(backup) else None
            if state == "match":
                print(f"{label}: keeping the copy made before, {backup}")
            elif state == "different":
                # Not ours to replace: it holds other rows, and the log has not been changed.
                raise Refused(
                    f"{backup} holds other rows than this log. Move it aside, then run this "
                    "again. The log was not changed."
                )
            else:
                if state == "incomplete":
                    # Left by an interrupted run. The log has not been rewritten, because a
                    # rewrite only follows a complete copy, so the log is still the one to copy.
                    print(f"{label}: the copy made before is incomplete, copying again: {backup}")
                publish_copy(conn, backup, rows)
            conn.execute("BEGIN IMMEDIATE")
            for seq, text in replace:
                conn.execute("UPDATE events SET event = ? WHERE seq = ?", (text, seq))
            conn.execute("COMMIT")
            print(
                f"{label}: rewrote {len(replace)} list_planned_tasks calls as search_tasks, kept "
                f"{total - len(replace)} events as they were; the log before is {backup}"
            )
            for seq, _ in replace:
                print(f"  event {seq}: list_planned_tasks -> search_tasks (new_idea)")
            return len(replace)
        finally:
            conn.close()
    finally:
        held.close()


def main(argv):
    if len(argv) != 2:
        print(__doc__.split("\n\n")[0], file=sys.stderr)
        print(f"usage: {argv[0]} <the daemon's data directory>", file=sys.stderr)
        return 2
    data = os.path.abspath(os.path.expanduser(argv[1]))
    projects = os.path.join(data, "projects")
    if not os.path.isfile(os.path.join(data, "daemon.sqlite")) or not os.path.isdir(projects):
        print(
            f"refused: {data} is not an x100 data directory (no daemon.sqlite and projects/)",
            file=sys.stderr,
        )
        return 2
    try:
        daemon = locked(os.path.join(data, "daemon.lock"))
    except Refused as e:
        print(f"refused: {e}", file=sys.stderr)
        return 1
    try:
        failed = False
        for entry in sorted(os.listdir(projects)):
            project = os.path.join(projects, entry)
            if not os.path.isfile(os.path.join(project, DATABASE)):
                continue
            try:
                migrate(project)
            except Refused as e:
                failed = True
                print(f"refused: {entry}: {e}", file=sys.stderr)
        return 1 if failed else 0
    finally:
        daemon.close()


if __name__ == "__main__":
    sys.exit(main(sys.argv))
