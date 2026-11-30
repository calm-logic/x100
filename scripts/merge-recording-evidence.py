#!/usr/bin/env python3
"""One-off migration: a browser recording is one evidence item, and its file is only its file.

Until this build, a recording was written as two events: `file_added`, whose file carried the
recording's details in an `evidence` field, and `evidence_recorded`, the evidence item. The fold
then made a second item from the file, with an id derived from the file's id, so one recording
showed twice in its task's thread and held two evidence items. From this build, a file has no
`evidence` field. A recording is one `recording_added` event, which carries its file and its
evidence item together. The thread shows the item once.

Each stored recording is rewritten in place, so no row is deleted and every sequence number, and
every reference to one, stays as it was:

- A recording whose `evidence_recorded` row is the next row (the pair the recorder wrote) keeps
  that row, which is the item reports and comments cite, and its file row loses the `evidence`
  field. The derived item of the pair was never in the log, so it simply goes.
- A recording with no item row (a file recorded before `evidence_recorded` existed) has its file
  row replaced by a `recording_added` row: its file, and one item whose id is the file's id under
  the `evi_` prefix, the id the fold gave it before. Its description is the one the fold gave it
  then, `Recording <name> of <address>`, since that build kept no frame count.

Every other row is left byte for byte. The prose of the rows kept (the summary of a recording
the recorder wrote, the replies in the transcripts) is history, and is kept as it was.

Order: this runs after the migrations that came before it in CONTRIBUTING.md, in this order:
scripts/drop-driver-set.py (run and removed), scripts/migrate-task-levels.py (run and removed),
scripts/migrate-planned-tasks.py, and the task-states migration, which is not written yet.
It refuses a log that still holds a `driver_set` or `set_driver`, or a `list_planned_tasks`, call,
since the build that runs after it cannot fold them.

Run it with the daemon stopped, on the daemon's data directory, before a build that folds this
shape opens the project. It refuses while a daemon holds the data directory or any project in it,
taking the lock the daemon takes, and it changes nothing when it refuses.

    python3 scripts/merge-recording-evidence.py ~/.local/share/x100

(`$X100_DATA_DIR`, or `$XDG_DATA_HOME/x100`, if the daemon uses one of those.) Before it changes a
project it copies the database beside it (through a temporary file, so an interrupted copy is
never mistaken for the copy), as `projects/<id>/store.sqlite.pre-recordings`, and it changes the
rows in one SQLite transaction, so a crash leaves the old log whole. Run twice, the second run
changes nothing.

If it fails, or a project will not open afterwards, put the copy back with the daemon stopped,
removing the write-ahead files it no longer goes with:

    cd ~/.local/share/x100/projects/<id>
    rm -f store.sqlite-wal store.sqlite-shm
    cp store.sqlite.pre-recordings store.sqlite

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
BACKUP = DATABASE + ".pre-recordings"
# The local environment's id, `EnvironmentId::local()` (from_u128(1)), as the log writes it.
LOCAL_ENVIRONMENT = "env_00000000000000000000000001"
# Calls and events the earlier migrations remove. A log that still holds one is not this shape's.
EARLIER = {
    "driver_set": "scripts/drop-driver-set.py",
    "set_driver": "scripts/drop-driver-set.py",
    "list_planned_tasks": "scripts/migrate-planned-tasks.py",
}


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


def keys(value):
    """Every key of a JSON value, at any depth."""
    if isinstance(value, dict):
        for k, v in value.items():
            yield k
            yield from keys(v)
    elif isinstance(value, list):
        for v in value:
            yield from keys(v)


def dump(value):
    return json.dumps(value, separators=(",", ":"), ensure_ascii=False)


def evidence_id_of(file_id):
    """The id the fold gave a recording's item before this build: the file's id, `evi_`."""
    return "evi_" + file_id.split("_", 1)[1]


def plan(conn):
    """The rows to rewrite, as (seq, event text), and how many rows there are in all."""
    rows = conn.execute("SELECT seq, event FROM events ORDER BY seq").fetchall()
    events = {}
    for seq, text in rows:
        event = json.loads(text)
        for key in keys(event):
            if key in EARLIER:
                raise Refused(
                    f"event {seq} holds `{key}`, which {EARLIER[key]} changes. Run that first, "
                    "then this again. Nothing was changed."
                )
        events[seq] = event

    # The browser recordings' item rows, by the file they name. Other evidence on a file, such as
    # a screenshot an agent attached, is not a recording's item and is left alone.
    items = {}
    for seq, event in events.items():
        item = event.get("evidence_recorded") if isinstance(event, dict) else None
        if isinstance(item, dict) and item.get("file") and "browser_recording" in (item.get("kind") or {}):
            items.setdefault(item["file"], []).append((seq, item))

    replace = []
    for seq, event in events.items():
        added = event.get("file_added") if isinstance(event, dict) else None
        if not isinstance(added, dict) or added.get("evidence") is None:
            continue
        recording = added["evidence"]
        file_id = added["id"]
        plain = {k: v for k, v in added.items() if k != "evidence"}
        partners = items.get(file_id, [])
        if not partners:
            # A file recorded before the recorder wrote its item: one `recording_added` row.
            item = {
                "id": evidence_id_of(file_id),
                "task": recording["task"],
                "captured_on": LOCAL_ENVIRONMENT,
                "by": added["added_by"],
                "kind": {
                    "browser_recording": {
                        "of": recording["of"],
                        "steps": recording["steps"],
                    }
                },
                "file": file_id,
                "summary": f"Recording {added['name']} of {recording['of']}",
            }
            replace.append((seq, dump({"recording_added": {"file": plain, "evidence": item}})))
            continue
        if len(partners) != 1 or partners[0][0] != seq + 1:
            raise Refused(
                f"the recording in file {file_id} (event {seq}) has its item in other rows "
                f"than the next one ({[p[0] for p in partners]}). Nothing was changed."
            )
        partner = partners[0][1]
        if partner.get("task") != recording["task"]:
            raise Refused(
                f"the item of file {file_id} (event {partners[0][0]}) names another task than "
                "its recording. Nothing was changed."
            )
        replace.append((seq, dump({"file_added": plain})))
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
                print(f"{label}: no recording in the old shape, {total} events kept as they were")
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
                f"{label}: rewrote {len(replace)} recordings in the old shape, kept "
                f"{total - len(replace)} events as they were; the log before is {backup}"
            )
            for seq, text in replace:
                kind = "recording_added" if "recording_added" in json.loads(text) else "file_added"
                print(f"  event {seq}: file_added with a recording -> {kind}")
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
