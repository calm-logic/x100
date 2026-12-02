#!/usr/bin/env python3
"""One-off migration: tasks behave like issues, with forward-only statuses (2026-12-01).

Statuses are now Open, Pending, In progress, In review, Done and Cancelled. The log keeps the
events it had, with a few renamed or reshaped, and this rewrites each such row in place:

- A task event `queued` (assigned to a worker with no slot free) is `delegated`: every
  assignment is Pending now. A task opened `queued` is opened `delegated`.
- `promoted` (x100 moved a queued task In progress) is `started`: the task's start.
- `discarded` (a planned or queued task closed) is `cancelled`, which any status now allows.
- `merge_failed` carries why changes are requested, `by`: `check` when the project's check
  failed, `builder` when the builder sent the held merge back, and `conflict` otherwise.
- An agent's `discard_task` call is `cancel_task`, the tool that replaced it.
- A `search_tasks` call's statuses are the new ones: `new_idea` is `open`, `queued` is
  `pending`, `assigned` is `in_progress`, `promoting` is `in_review`, `discarded` is
  `cancelled`.

Nothing else changes, and the new fold reads the rest: a send back or a merge that failed keeps
the task In review with changes requested, where it went In progress before; a task assigned and
never worked on is Pending, its nearest new state, and one its worker recorded work on (a
progress note, a report, a hand on) is In progress, since that work is its start.

A row cannot be deleted: the log's sequence numbers must run 1, 2, 3 with no gap, and the rows
after it cite them. Each row keeps its sequence number, time and actor. Run it with the daemon
stopped, on the daemon's data directory, before this build opens the project:

    python3 scripts/migrate-issue-statuses.py ~/.local/share/x100

(`$X100_DATA_DIR`, or `$XDG_DATA_HOME/x100`, if the daemon uses one of those.) It is the only
migration not yet run, so it has no place to keep in an order. It refuses while a daemon holds
the data directory or any project in it, taking the lock the daemon takes. Before it changes a
project it copies the database beside it, through a temporary file, as
`projects/<id>/store.sqlite.pre-issue-statuses`, and it changes the rows in one SQLite
transaction, so a crash leaves the old log whole. Run twice, the second run changes nothing.

If it fails, or a project will not open afterwards, put the copy back with the daemon stopped,
removing the write-ahead files it no longer goes with:

    cd ~/.local/share/x100/projects/<id>
    rm -f store.sqlite-wal store.sqlite-shm
    cp store.sqlite.pre-issue-statuses store.sqlite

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
BACKUP = DATABASE + ".pre-issue-statuses"
STATUSES = {
    "new_idea": "open",
    "queued": "pending",
    "assigned": "in_progress",
    "promoting": "in_review",
    "discarded": "cancelled",
}


class Refused(Exception):
    pass


def locked(path):
    """Takes the lock the daemon takes on `path` (an exclusive POSIX record lock, `F_SETLK`, as
    `x100_store`'s `Lock::take`), and keeps it until this process ends. Refuses if the daemon
    holds it. A `flock` would not see the daemon's lock: on Linux the two kinds are apart."""
    f = open(path, "a")
    try:
        fcntl.lockf(f, fcntl.LOCK_EX | fcntl.LOCK_NB)
    except (BlockingIOError, PermissionError):
        f.close()
        raise Refused(
            f"{path} is held: a daemon has it open. Stop the daemon, and run this again once it "
            "has ended."
        )
    return f


def merge_cause(conflict):
    """Why changes were requested of a merge that failed, from the words the daemon wrote."""
    text = conflict.lstrip().lower()
    if text.startswith("the project's check command"):
        return "check"
    if text.startswith("the builder sent the merge back"):
        return "builder"
    return "conflict"


def task_event(event):
    """A task event in the new shape, and what changed, or None when it is unchanged."""
    if event == "promoted":
        return "started", "promoted -> started"
    if not isinstance(event, dict) or len(event) != 1:
        return None
    (kind, body), = event.items()
    if kind == "queued":
        return {"delegated": body}, "queued -> delegated"
    if kind == "discarded":
        return {"cancelled": body}, "discarded -> cancelled"
    if kind == "merge_failed" and isinstance(body, dict) and "by" not in body:
        by = merge_cause(body.get("conflict", ""))
        return {"merge_failed": dict(body, by=by)}, f"merge_failed by {by}"
    return None


def tool_call(call):
    """An agent's tool call in the new shape, and what changed, or None when it is unchanged."""
    if not isinstance(call, dict) or len(call) != 1:
        return None
    (name, args), = call.items()
    if name == "discard_task":
        return {"cancel_task": args}, "discard_task -> cancel_task"
    # The call's filter is stored flat in its arguments: `{"search_tasks": {"status": [...]}}`.
    if name == "search_tasks" and isinstance(args, dict):
        statuses = args.get("status")
        if isinstance(statuses, str):
            statuses = [statuses]
        if isinstance(statuses, list) and any(s in STATUSES for s in statuses):
            new = []
            for s in statuses:
                s = STATUSES.get(s, s)
                if s not in new:
                    new.append(s)
            return {"search_tasks": dict(args, status=new)}, "search_tasks statuses renamed"
    return None


def rewritten(event):
    """The row's event in the new shape, and what changed, or None when it is unchanged."""
    if not isinstance(event, dict) or len(event) != 1:
        return None
    (kind, body), = event.items()
    if kind == "task_opened" and isinstance(body, dict):
        opening = body.get("opening")
        if isinstance(opening, dict) and "queued" in opening:
            new = json.loads(json.dumps(event))
            new["task_opened"]["opening"] = {"delegated": opening["queued"]}
            return new, "opened queued -> opened delegated"
        return None
    if kind == "task" and isinstance(body, dict):
        changed = task_event(body.get("event"))
        if changed is None:
            return None
        new = json.loads(json.dumps(event))
        new["task"]["event"] = changed[0]
        return new, changed[1]
    if kind == "action_proposed" and isinstance(body, dict):
        tool = (body.get("request") or {}).get("tool")
        call = tool.get("call") if isinstance(tool, dict) else None
        changed = tool_call(call)
        if changed is None:
            return None
        new = json.loads(json.dumps(event))
        new["action_proposed"]["request"]["tool"]["call"] = changed[0]
        return new, changed[1]
    return None


def plan(conn):
    """The rows to rewrite, as (seq, event text, what changed), and how many rows there are."""
    rows = conn.execute("SELECT seq, event FROM events ORDER BY seq").fetchall()
    replace = []
    for seq, text in rows:
        changed = rewritten(json.loads(text))
        if changed is not None:
            replace.append(
                (seq, json.dumps(changed[0], separators=(",", ":"), ensure_ascii=False), changed[1])
            )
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
    """How the file at `path` stands as a copy of the log whose rows are `rows`: "match" if it is a
    readable SQLite file that passes SQLite's integrity check and holds exactly those rows;
    "different" if it is readable and holds other rows; "incomplete" if it is not a readable copy
    at all, such as a truncated one from an interrupted run."""
    try:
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
    it to `backup` only then, so `backup` is never a partial or wrong copy."""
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
                print(f"{label}: nothing in the old shape, {total} events kept as they were")
                return 0
            backup = os.path.join(project_dir, BACKUP)
            rows = event_rows(conn)
            state = copy_state(backup, rows) if os.path.exists(backup) else None
            if state == "match":
                print(f"{label}: keeping the copy made before, {backup}")
            elif state == "different":
                raise Refused(
                    f"{backup} holds other rows than this log. Move it aside, then run this "
                    "again. The log was not changed."
                )
            else:
                if state == "incomplete":
                    print(f"{label}: the copy made before is incomplete, copying again: {backup}")
                publish_copy(conn, backup, rows)
            conn.execute("BEGIN IMMEDIATE")
            for seq, text, _ in replace:
                conn.execute("UPDATE events SET event = ? WHERE seq = ?", (text, seq))
            conn.execute("COMMIT")
            print(
                f"{label}: rewrote {len(replace)} events, kept {total - len(replace)} as they "
                f"were; the log before is {backup}"
            )
            for seq, _, what in replace:
                print(f"  event {seq}: {what}")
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
