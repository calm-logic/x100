#!/usr/bin/env python3
"""One-off migration: every stored wait becomes a wait on the inbox, in every project's log.

An agent's `wait` named what it waited for (a job, a report, a reply, a decision or a merge), and
a wait ended satisfied, expired, or because what it waited for could no longer happen. Decided by
the owner on 2026-12-01, a wait names nothing now: anything that reaches the agent's inbox ends it,
and it ends `arrived` or `expired`. The old forms are gone without a compatibility form, and a log
written before holds them in three places:

- `wait_opened` events carry the wait with its `on`;
- `wait_ended` events, and the `wait_ended` inbox items delivered to an agent, carry an `end` of
  `satisfied` or `cannot_happen`;
- each `wait` call an agent made is held in the request of an `action_proposed` event, with its
  `on`.

A row cannot be deleted: the log's sequence numbers must run 1, 2, 3 with no gap, and the actions,
notes and comments after it cite them. So each such row is rewritten in place: `on` is taken out,
and `satisfied` and `cannot_happen` become `arrived`, since what ended such a wait (what it waited
for, or the word that it could no longer come) reached the agent's inbox. Its sequence number, time
and actor stay as they were, and so does every other field. Every other row is left byte for byte.
The transcripts keep each call's arguments as the model gave them, which is history, and are not
changed.

Run it with the daemon stopped, on the daemon's data directory, before a build with inbox waits
opens the project. It does not depend on any other migration not yet run:
scripts/migrate-short-worktrees.sh, if it has not run, renames worktree folders and touches no
row of a log, so the two may run in either order.

    python3 scripts/migrate-inbox-waits.py ~/.local/share/x100

(`$X100_DATA_DIR`, or `$XDG_DATA_HOME/x100`, if the daemon uses one of those.) It refuses while a
daemon holds the data directory or any project in it, taking the lock the daemon takes. Before it
changes a project it copies the database beside it (through a temporary file, so an interrupted
copy is never mistaken for the copy), as `projects/<id>/store.sqlite.pre-inbox-waits`, and it
changes the rows in one SQLite transaction, so a crash leaves the old log whole. Run twice, the
second run changes nothing.

If it fails, or a project will not open afterwards, put the copy back with the daemon stopped,
removing the write-ahead files it no longer goes with:

    cd ~/.local/share/x100/projects/<id>
    rm -f store.sqlite-wal store.sqlite-shm
    cp store.sqlite.pre-inbox-waits store.sqlite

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
BACKUP = DATABASE + ".pre-inbox-waits"
OLD_ENDS = {"satisfied": "arrived", "cannot_happen": "arrived"}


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


def reshaped(value, changes):
    """`value` with every wait in the new shape, and what was changed appended to `changes`.
    The walk goes through the whole event, so a wait inside another event is found too."""
    if isinstance(value, list):
        return [reshaped(v, changes) for v in value]
    if not isinstance(value, dict):
        return value
    out = {}
    for key, v in value.items():
        v = reshaped(v, changes)
        if key == "wait_opened" and isinstance(v, dict) and "on" in v:
            v = {k: x for k, x in v.items() if k != "on"}
            changes.append("wait_opened: on taken out")
        elif key == "wait_ended" and isinstance(v, dict) and v.get("end") in OLD_ENDS:
            changes.append(f"wait_ended: {v['end']} -> {OLD_ENDS[v['end']]}")
            v = {k: (OLD_ENDS[x] if k == "end" else x) for k, x in v.items()}
        elif (
            key == "call"
            and isinstance(v, dict)
            and isinstance(v.get("wait"), dict)
            and "on" in v["wait"]
        ):
            v = {"wait": {k: x for k, x in v["wait"].items() if k != "on"}}
            changes.append("wait call: on taken out")
        out[key] = v
    return out


def plan(conn):
    """The rows to rewrite, as (seq, event text, what changed), and how many rows there are."""
    rows = conn.execute("SELECT seq, event FROM events ORDER BY seq").fetchall()
    replace = []
    for seq, text in rows:
        changes = []
        event = reshaped(json.loads(text), changes)
        if changes:
            new = json.dumps(event, separators=(",", ":"), ensure_ascii=False)
            replace.append((seq, new, changes))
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
        # Built from the path, so a directory name with '#', '?' or '%' is taken as it is.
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
                print(f"{label}: no wait in the old shape, {total} events kept as they were")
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
                    # Left by an interrupted run. A rewrite only follows a complete copy, so the
                    # log has not been rewritten and is still the one to copy.
                    print(f"{label}: the copy made before is incomplete, copying again: {backup}")
                publish_copy(conn, backup, rows)
            conn.execute("BEGIN IMMEDIATE")
            for seq, text, _ in replace:
                conn.execute("UPDATE events SET event = ? WHERE seq = ?", (text, seq))
            conn.execute("COMMIT")
            print(
                f"{label}: rewrote {len(replace)} events that carry a wait, kept "
                f"{total - len(replace)} events as they were; the log before is {backup}"
            )
            for seq, _, changes in replace:
                print(f"  event {seq}: {'; '.join(changes)}")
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
