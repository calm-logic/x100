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

The new fold reads most of the rest: a send back or a merge that failed keeps the task In review
with changes requested, where it went In progress before; a task assigned and never worked on is
Pending, its nearest new state, and one its worker recorded work on (a progress note, a report, a
hand on) is In progress, since that work is its start.

A task handed on whole is Done at its first merge now (2026-12-02), and nobody above the agent
that handed it on reviews it again. Before, it came back to that agent, which noted progress,
reported up and was accepted and merged again at each level above; some were sent back, handed on
again and merged once more. The new fold refuses every task event on a Done task but the
builder's reopening, and the merge rows of a task that is not approved, so each row about a task
after the new fold has it Done is rewritten:

- What an agent said on it is its comment on the task, where agents talk about a task now, by
  the same agent and in its words: a report's summary (a failure and the recordings written into
  the text, since a comment has no field for them), a send back's note, a discard's or a cancel's
  reason.
- Everything else becomes `removed`, which the fold passes over, with the row kept whole in its
  `what`: an accept, a merge, `merge_prepared`, `merge_approved` and `merge_remade`, a merge that
  failed, a progress note, a hand on or queueing, a start, a priority, a size, and the daemon's
  own failure reports, which no agent wrote.

The task's merges are its first only. Before work landed on main, that first merge was into the
lead's branch, so a task whose work went no further is Done though its work is not on main; one
handed on again with nothing merged since is named in the output, to be raised again as a task of
its own if it still needs doing.

A row cannot be deleted: the log's sequence numbers must run 1, 2, 3 with no gap, and the rows
after it cite them. Each row keeps its sequence number, time and actor.

How the builder runs it, with the daemon stopped, before this build opens the data directory:

    cargo build --release -p x100-store --bin x100-fold-check
    python3 scripts/migrate-issue-statuses.py ~/.local/share/x100 target/release/x100-fold-check

(`$X100_DATA_DIR`, or `$XDG_DATA_HOME/x100`, if the daemon uses one of those.) The second
argument is the fold check built from the same commit as the daemon that will start. After
rewriting, the script runs it on the data directory. Only when every project folds does it print
"done", and only then may the daemon of this build start. Otherwise it puts back the log of each
project it rewrote in this run, from the copy below, says NOT DONE, and exits 1.

It is the only migration not yet run, so it has no place to keep in an order. It refuses while a
daemon holds the data directory or any project in it, taking the lock the daemon takes. Before it
changes a project it copies the database beside it, through a temporary file, as
`projects/<id>/store.sqlite.pre-issue-statuses`, and it changes the rows in one SQLite
transaction, so a crash leaves the old log whole. Run twice, the second run changes nothing. A
copy left by an earlier run that holds other rows than the log now (as from the run of
2026-12-02, after which the old build wrote on) is refused: move it aside first.

If a project will not open afterwards, put the copy back with the daemon stopped, removing the
write-ahead files it no longer goes with:

    cd ~/.local/share/x100/projects/<id>
    rm -f store.sqlite-wal store.sqlite-shm
    cp store.sqlite.pre-issue-statuses store.sqlite

Decided by the owner on 2026-11-29: a change may break the log of a project in use only with a
tested one-off migration like this one, which is deleted in the next change after it has run.
"""

import fcntl
import hashlib
import json
import os
import sqlite3
import subprocess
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


# Crockford's base32, as a ULID is written.
CROCKFORD = "0123456789ABCDEFGHJKMNPQRSTVWXYZ"
MIGRATION = "2026-12-02"


def comment_id(at, task, seq):
    """A comment id for the comment a row becomes: a ULID whose time is the row's, as an id the
    daemon made then would have, and whose random part comes from the task and the row, so a run
    makes the same id each time and no two rows make one."""
    random = int.from_bytes(hashlib.sha256(f"{task}:{seq}".encode()).digest()[:10], "big")
    value = (at << 80) | random
    return "cmt_" + "".join(CROCKFORD[(value >> (5 * i)) & 31] for i in reversed(range(26)))


def party(by):
    """The party a row's actor is, or None for the daemon, which is never one."""
    actor = json.loads(by)
    if actor == "builder":
        return "builder"
    if isinstance(actor, dict) and "agent" in actor:
        return {"agent": actor["agent"]}
    return None


def said(kind, body):
    """What an agent said in a task event that the new design keeps as its comment on the task:
    a report's summary, a send back's note, a discard's or a cancel's reason. None for the rest.
    A comment has no place for a report's outcome or recordings, so a failure and the recordings
    are written into its text, in the words the report's own fields give."""
    if kind == "reported" and isinstance(body, dict):
        text = body.get("summary", "")
        outcome = body.get("outcome")
        if isinstance(outcome, dict) and "failed" in outcome:
            failure = outcome["failed"]
            reason = (failure.get("assignee") or {}).get("reason") if isinstance(failure, dict) else None
            why = reason if reason else json.dumps(failure, ensure_ascii=False)
            text = f"Reported as failed: {why}\n\n{text}"
        shown = body.get("shown")
        if isinstance(shown, dict) and shown.get("recorded"):
            text += "\n\nRecordings: " + ", ".join(shown["recorded"])
        elif isinstance(shown, dict) and "missing" in shown:
            missing = shown["missing"]
            pages = ", ".join(missing.get("pages", []))
            text += f"\n\nNo recording of {pages}: {missing.get('why', '')}"
        return text
    if kind == "reviewed" and isinstance(body, dict):
        if "send_back" in body:
            return body["send_back"].get("note")
        if "discard" in body:
            return body["discard"].get("reason")
    if kind in ("discarded", "cancelled") and isinstance(body, dict):
        return body.get("reason")
    return None


def after_done(seq, at, by, event, task):
    """A row about `task` once the new fold has it Done, in a shape the new fold reads, and what
    changed.

    Before 2026-12-02 a task handed on came back to the agent that handed it on when its merge
    landed: that agent worked on, reported up, and was reviewed and merged again at each level
    above. Now the first merge makes it Done, nobody above reviews it again, and the levels above
    see it at their next turn. So what an agent said on it after that (a report, a send back's
    note, a discard's reason) is its comment on the task, which is where agents talk about a task
    now, with its words as they were. Every other row (a review's accept, a merge, a progress
    note, a hand on, a size or priority, the daemon's own reports) has no place on a Done task and
    becomes `removed`, which changes nothing and keeps the row whole in `what`."""
    kind, body = next(iter(event.items()))
    if kind == "task":
        inner = body["event"]
        name = inner if isinstance(inner, str) else next(iter(inner))
        content = None if isinstance(inner, str) else inner[name]
        label = name if name != "reviewed" or not isinstance(content, (str, dict)) else (
            "reviewed " + (content if isinstance(content, str) else next(iter(content)))
        )
        text = said(name, content)
        author = party(by)
        if text is not None and author is not None:
            comment = {
                "id": comment_id(at, task, seq),
                "on": task,
                "by": author,
                "body": text,
                "in_reply_to": None,
                "at": None,
            }
            return {"commented": comment}, f"{label} on {task} after it was Done -> its comment"
    else:
        label = kind
    original = json.dumps(event, separators=(",", ":"), ensure_ascii=False)
    removed = {"migration": MIGRATION, "what": f"{label} on {task} after it was Done: {original}"}
    return {"removed": removed}, f"{label} on {task} after it was Done -> removed"


# The merge rows that name a task, which the new fold reads only while the task is approved.
MERGE_ROWS = ("merge_prepared", "merge_approved", "merge_remade")


# Task events that give a task to an agent to work on. On a Done task they gave out work that the
# new build no longer has open, unless a merge of it came after.
HANDS_ON = ("delegated", "queued", "promoted", "started")


def plan(conn):
    """The rows to rewrite, as (seq, event text, what changed); how many rows there are; and the
    tasks handed on again after they were Done with no merge since, as (task number, task id).

    It follows which tasks the new fold has Done as it goes: a merge or a close makes a task
    Done, and only the builder's reopening takes it back."""
    rows = conn.execute("SELECT seq, at, by, event FROM events ORDER BY seq").fetchall()
    done = set()
    numbers = {}
    handed_again = {}
    replace = []
    for seq, at, by, text in rows:
        event = json.loads(text)
        changed = None
        kind, body = next(iter(event.items())) if isinstance(event, dict) and len(event) == 1 else (None, None)
        task = body.get("task") if isinstance(body, dict) else None
        if kind == "task_opened" and isinstance(task, dict):
            # Tasks are numbered in the order the log opened them, from 1, as the boards show them.
            numbers[task.get("id")] = len(numbers) + 1
        if kind == "task":
            inner = body.get("event")
            name = inner if isinstance(inner, str) else next(iter(inner))
            if task in done and name != "reopened":
                changed = after_done(seq, at, by, event, task)
                if name in HANDS_ON:
                    handed_again[task] = numbers.get(task)
                elif name == "merged":
                    handed_again.pop(task, None)
            else:
                if name in ("merged", "closed"):
                    done.add(task)
                elif name == "reopened":
                    done.discard(task)
                changed = rewritten(event)
        elif kind in MERGE_ROWS and task in done:
            changed = after_done(seq, at, by, event, task)
        else:
            changed = rewritten(event)
        if changed is not None:
            replace.append(
                (seq, json.dumps(changed[0], separators=(",", ":"), ensure_ascii=False), changed[1])
            )
    return replace, len(rows), sorted((n or 0, t) for t, n in handed_again.items())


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
            replace, total, handed_again = plan(conn)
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
            if handed_again:
                print(
                    f"{label}: these tasks were handed on again after their first merge, and "
                    "nothing of theirs was merged since. This build has them Done, so the work "
                    "given out then is no longer open: raise it again as a task of its own if it "
                    "still needs doing."
                )
                for number, task in handed_again:
                    print(f"  T-{number:03} {task}")
            return len(replace)
        finally:
            conn.close()
    finally:
        held.close()


def restore(project_dir):
    """Puts the copy made before back as the project's log, through SQLite, and checks that the
    log then holds the copy's rows."""
    db = os.path.join(project_dir, DATABASE)
    backup = os.path.join(project_dir, BACKUP)
    held = locked(os.path.join(project_dir, "store.lock"))
    try:
        source = sqlite3.connect(Path(backup).as_uri() + "?mode=ro", uri=True)
        target = sqlite3.connect(db)
        try:
            source.backup(target)
            if event_rows(target) != event_rows(source):
                raise Refused(f"{db} does not hold the rows of {backup} after putting it back")
        finally:
            target.close()
            source.close()
    finally:
        held.close()


def main(argv):
    if len(argv) != 3:
        print(__doc__.split("\n\n")[0], file=sys.stderr)
        print(
            f"usage: {argv[0]} <the daemon's data directory> <x100-fold-check of this build>",
            file=sys.stderr,
        )
        return 2
    data = os.path.abspath(os.path.expanduser(argv[1]))
    check = os.path.abspath(os.path.expanduser(argv[2]))
    projects = os.path.join(data, "projects")
    if not os.path.isfile(os.path.join(data, "daemon.sqlite")) or not os.path.isdir(projects):
        print(
            f"refused: {data} is not an x100 data directory (no daemon.sqlite and projects/)",
            file=sys.stderr,
        )
        return 2
    if not (os.path.isfile(check) and os.access(check, os.X_OK)):
        print(
            f"refused: {check} is not a program. Build it from this commit with "
            "`cargo build --release -p x100-store --bin x100-fold-check`.",
            file=sys.stderr,
        )
        return 2
    try:
        daemon = locked(os.path.join(data, "daemon.lock"))
    except Refused as e:
        print(f"refused: {e}", file=sys.stderr)
        return 1
    changed = []
    try:
        failed = False
        for entry in sorted(os.listdir(projects)):
            project = os.path.join(projects, entry)
            if not os.path.isfile(os.path.join(project, DATABASE)):
                continue
            try:
                if migrate(project):
                    changed.append(project)
            except Refused as e:
                failed = True
                print(f"refused: {entry}: {e}", file=sys.stderr)
    finally:
        # The check takes the daemon's lock itself, and a POSIX record lock is the process's, so
        # this one is let go first.
        daemon.close()
    if failed:
        return 1
    # Done only when this build folds every project: the rewrite is judged by the fold that will
    # read it, not by this script's own idea of it.
    print(f"folding every project with {check}:", flush=True)
    folded = subprocess.run([check, data])
    if folded.returncode == 0:
        print("done: this build folds every project, so the daemon of this build may start")
        return 0
    print(
        "NOT DONE: this build does not fold every project. Do not start it on this data.",
        file=sys.stderr,
    )
    try:
        daemon = locked(os.path.join(data, "daemon.lock"))
    except Refused as e:
        print(f"refused to put the logs back: {e}", file=sys.stderr)
        return 1
    try:
        for project in changed:
            restore(project)
            print(f"put back the log as it was before this run: {project}", file=sys.stderr)
    finally:
        daemon.close()
    return 1


if __name__ == "__main__":
    sys.exit(main(sys.argv))
