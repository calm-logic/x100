#!/usr/bin/env python3
"""Rewrites a project's stored log, written before tasks stored their own level, so this build
reads it. Run once on each project, with the daemon stopped, then delete this script. The daemon
never calls it.

Before this change a task's level was its depth in the tree: an epic at the top, a story under
it, a task below that. Now every `task_opened` event names its `level` and what it `produces`,
and the daemon refuses an event without them. This script gives each old `task_opened` event the
level the old depth rule gave it, its depth worked out from the parents in the log, and an empty
`produces`. Every other event, and every event already in the new shape, is left byte for byte.

Usage: scripts/migrate-task-levels.py DIR...
  DIR  a project's store directory (holding store.sqlite), or x100's data directory, whose
       projects/* are all done in turn.

It refuses while anything holds the project's lock, or the daemon's: a running daemon does. It
backs the database up beside itself before it writes, it changes nothing on a second run, and it
prints what it changed. Only the standard library: it runs where python3 does.
"""

import fcntl
import json
import os
import sqlite3
import sys
import time

DATABASE = "store.sqlite"


class Refused(Exception):
    pass


def lock(path):
    """Takes `path` the way a daemon would hold it, or refuses because something already does.

    The store has used a whole-file `flock`; a POSIX record lock may replace it. On Linux the
    two do not see each other, so both are taken: whichever kind a daemon holds, this refuses.
    """
    fd = os.open(path, os.O_RDWR | os.O_CREAT, 0o644)
    try:
        fcntl.flock(fd, fcntl.LOCK_EX | fcntl.LOCK_NB)
        fcntl.lockf(fd, fcntl.LOCK_EX | fcntl.LOCK_NB)
    except OSError:
        os.close(fd)
        raise Refused(f"{path} is held: stop the daemon first, then run this again")
    return fd


def old_level(depth):
    """The level the old rule, `Level::at(depth)`, gave a task at `depth`, the top being 0."""
    return {0: "epic", 1: "story"}.get(depth, "task")


def give_task_levels(rows):
    """Step 1. The `task_opened` rows that need rewriting, as (seq, new event text, level)."""
    opened = {}
    for seq, text in rows:
        event = json.loads(text)
        if isinstance(event, dict) and "task_opened" in event:
            task = event["task_opened"]["task"]
            opened[task["id"]] = (seq, text, event, task)
    parents = {tid: entry[3].get("parent") for tid, entry in opened.items()}

    def depth(tid):
        # As the old fold walked it: up through the parents this log opened, stopping at one it
        # did not. A parent is opened before its children, so the walk ends; the guard is for a
        # log that breaks that.
        d, seen = 0, {tid}
        while parents.get(tid) in parents and parents[tid] not in seen:
            tid = parents[tid]
            seen.add(tid)
            d += 1
        return d

    changes = []
    for tid, (seq, text, event, task) in opened.items():
        if "level" in task and "produces" in task:
            continue
        level = task.get("level", old_level(depth(tid)))
        task.setdefault("level", level)
        task.setdefault("produces", [])
        new = json.dumps(event, ensure_ascii=False, separators=(",", ":"))
        check = json.loads(new)
        added = check["task_opened"]["task"]
        added.pop("level")
        added.pop("produces")
        before = json.loads(text)
        before["task_opened"]["task"].pop("level", None)
        before["task_opened"]["task"].pop("produces", None)
        if check != before:
            raise Refused(f"event {seq} would change beyond its level and produces")
        changes.append((seq, new, level))
    return sorted(changes)


# Step 2, not written: dropping the `driver_set` events. It waits on the owner's answer on how a
# running project's log moves to a new shape (msg_01M8JPJ06F0NX61BT77WA3FQM4). Write it as a
# function like `give_task_levels`, taking the rows and returning (seq, new text or None to drop,
# what it was), and add it to STEPS.
STEPS = [give_task_levels]


def migrate(project):
    db = os.path.join(project, DATABASE)
    if not os.path.isfile(db):
        raise Refused(f"{project} holds no {DATABASE}")
    held = [lock(os.path.join(project, "store.lock"))]
    data = os.path.dirname(os.path.dirname(os.path.abspath(project)))
    if os.path.exists(os.path.join(data, "daemon.sqlite")):
        held.append(lock(os.path.join(data, "daemon.lock")))
    try:
        conn = sqlite3.connect(f"file:{db}?mode=rw", uri=True, isolation_level=None)
        try:
            rows = conn.execute("SELECT seq, event FROM events ORDER BY seq").fetchall()
            changes = [c for step in STEPS for c in step(rows)]
            if not changes:
                print(f"{project}: nothing to change in {len(rows)} events")
                return
            backup = f"{db}.before-task-levels-{time.strftime('%Y%m%dT%H%M%S')}"
            if os.path.exists(backup):
                raise Refused(f"{backup} exists already")
            with sqlite3.connect(backup) as copy:
                conn.backup(copy)
            copy.close()
            conn.execute("BEGIN IMMEDIATE")
            for seq, new, _ in changes:
                conn.execute("UPDATE events SET event = ?1 WHERE seq = ?2", (new, seq))
            conn.execute("COMMIT")
            counts = {}
            for _, _, level in changes:
                counts[level] = counts.get(level, 0) + 1
            per = ", ".join(f"{counts.get(l, 0)} {l}" for l in ("epic", "story", "task"))
            print(f"{project}: gave {len(changes)} of {len(rows)} events a level ({per}); "
                  f"backup in {backup}")
        finally:
            conn.close()
    finally:
        for fd in held:
            os.close(fd)


def projects(path):
    if os.path.isfile(os.path.join(path, DATABASE)):
        return [path]
    under = os.path.join(path, "projects")
    if os.path.isdir(under):
        return sorted(
            os.path.join(under, p)
            for p in os.listdir(under)
            if os.path.isfile(os.path.join(under, p, DATABASE))
        )
    raise Refused(f"{path} is neither a project's store nor x100's data directory")


def main(args):
    if not args or any(a.startswith("-") for a in args):
        print(__doc__.split("\n\n")[2], file=sys.stderr)
        return 2
    try:
        for project in [p for a in args for p in projects(a)]:
            migrate(project)
    except Refused as e:
        print(f"refused: {e}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
