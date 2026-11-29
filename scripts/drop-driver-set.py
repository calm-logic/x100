#!/usr/bin/env python3
"""One-off migration, first in order: takes PRD-83's removed driver pin out of every project's log.

PRD-83 (d918b63b) removed the driver pin with no compatibility form, so a build from it refuses
to open a project whose log holds what the pin wrote:

- an agent's `driver_set` event (`{"agent":{"agent":…,"event":{"driver_set":…}}}`);
- a `set_driver` tool call, in the request of an `action_proposed` event, and the events of
  that action after it (`{"action":{"action":<its id>,…}}`), whether it went through, was held
  and decided, or is still held. Other events that name such an action (an inbox item with its
  decision, a `wait` on it, a call in flight) are kept: the fold does not look the action up for
  them, and the daemon ends a wait on a decision that can no longer come.

A row cannot simply be deleted: the log's sequence numbers must run 1, 2, 3 with no gap, and
events, notes and comments cite them. So each such row is replaced in place by
`{"removed":{"migration":"2026-11-29","what":…}}`, which the build reads and folds as nothing,
and the Log shows as "Removed by the migration of 2026-11-29: …", keeping its sequence
number, time and actor. Every other row is left byte for byte. The `driver` field PRD-83 removed
from agents, leads and new workers needs nothing: the build ignores a field it does not know.

Run it with the daemon stopped, on the daemon's data directory, before restarting on a build
with PRD-83:

    python3 scripts/drop-driver-set.py ~/.local/share/x100

(`$X100_DATA_DIR`, or `$XDG_DATA_HOME/x100`, if the daemon uses one of those.) It refuses while
a daemon holds the data directory or any project in it, taking the same locks the daemon takes.
Before it changes a project it copies its database beside it, as
`projects/<id>/store.sqlite.pre-driver-set`, and it changes it in one SQLite transaction, so a
crash leaves the old log whole. Run twice, the second run replaces nothing.

If it fails, or the daemon will not open a project afterwards, put the copy back with the daemon
stopped, removing the write-ahead files it no longer goes with:

    cd ~/.local/share/x100/projects/<id>
    rm -f store.sqlite-wal store.sqlite-shm
    cp store.sqlite.pre-driver-set store.sqlite

Decided by the owner on 2026-11-29: a change may break the log of a project in use only with a
tested one-off migration like this one, which is deleted in the next change after it has run.
Later migrations each say their own place in the order; this one runs first.
"""

import fcntl
import json
import os
import sqlite3
import sys

DATABASE = "store.sqlite"
BACKUP = DATABASE + ".pre-driver-set"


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


def is_driver_set(event):
    agent = event.get("agent") if isinstance(event, dict) else None
    inner = agent.get("event") if isinstance(agent, dict) else None
    return isinstance(inner, dict) and "driver_set" in inner


def set_driver_action(event):
    """The action's id, if `event` proposes a `set_driver` tool call."""
    proposed = event.get("action_proposed") if isinstance(event, dict) else None
    if not isinstance(proposed, dict):
        return None
    tool = (proposed.get("request") or {}).get("tool")
    call = tool.get("call") if isinstance(tool, dict) else None
    if isinstance(call, dict) and "set_driver" in call:
        return proposed.get("id")
    return None


def action_of(event):
    action = event.get("action") if isinstance(event, dict) else None
    return action.get("action") if isinstance(action, dict) else None


# The migration's name in the log, by the day the owner decided it.
MIGRATION = "2026-11-29"


def tombstone(what):
    return json.dumps(
        {"removed": {"migration": MIGRATION, "what": what}}, separators=(",", ":")
    )


# Typed ActionId fields in the project event schema. ActionProposed.id and Action.action
# are handled separately. Prose and the textual results of tool calls can quote any id.
# The remaining links below are kept only where the fold can read them without the action.
SAFE_ACTION_LINKS = (
    "agent.event.delivered.what.decision.action",
    "agent.event.delivered.what.finished.action",
    "agent.event.wait_opened.on.decision",
    "driver_started.why.handoff.in_flight.tool_call.action",
    "one_off_called.purpose.classify.action",
)
REFUSED_ACTION_LINKS = (
    "access_granted.given.request.action",
    "team_changed.action",
    "routine_egress.action",
)


def action_link(event, path):
    for key in path.split("."):
        if not isinstance(event, dict):
            return None
        event = event.get(key)
    return event if isinstance(event, str) else None


def plan(conn):
    """The rows to replace, as (seq, what); the rows kept that name a removed action, as
    (seq, kind); and the number of rows kept."""
    rows = conn.execute("SELECT seq, event FROM events ORDER BY seq").fetchall()
    parsed = [(seq, json.loads(text)) for seq, text in rows]
    actions = {action for _, event in parsed if (action := set_driver_action(event))}
    replace = []
    naming = []
    for seq, event in parsed:
        if is_driver_set(event):
            replace.append((seq, "driver_set"))
        elif set_driver_action(event) or action_of(event) in actions:
            act = set_driver_action(event) or action_of(event)
            kind = next(iter(event))
            replace.append((seq, f"set_driver action {act}: {kind}"))
        else:
            for path in REFUSED_ACTION_LINKS:
                if (mention := action_link(event, path)) in actions:
                    raise Refused(
                        f"event {seq} ({path}) links to the set_driver action {mention}, so "
                        "nothing was changed in this project"
                    )
            for path in SAFE_ACTION_LINKS:
                if (mention := action_link(event, path)) in actions:
                    naming.append((seq, f"{path}, naming {mention}"))
    return replace, naming, len(rows) - len(replace)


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


def migrate(project_dir):
    db = os.path.join(project_dir, DATABASE)
    held = locked(os.path.join(project_dir, "store.lock"))
    try:
        conn = sqlite3.connect(db, isolation_level=None)
        try:
            tables = {r[0] for r in conn.execute("SELECT name FROM sqlite_master")}
            if "events" not in tables:
                raise Refused(f"{db} has no events table: it is not an x100 project's store")
            replace, naming, kept = plan(conn)
            name = project_name(conn)
            label = f"{os.path.basename(project_dir)} ({name})"
            if not replace:
                print(f"{label}: nothing to replace, {kept} events kept as they were")
                return 0
            backup = os.path.join(project_dir, BACKUP)
            if os.path.exists(backup):
                print(f"{label}: keeping the copy made before, {backup}")
            else:
                copy = sqlite3.connect(backup)
                conn.backup(copy)
                copy.close()
            conn.execute("BEGIN IMMEDIATE")
            for seq, what in replace:
                conn.execute("UPDATE events SET event = ? WHERE seq = ?", (tombstone(what), seq))
            conn.execute("COMMIT")
            pins = sum(1 for _, what in replace if what == "driver_set")
            print(
                f"{label}: replaced {len(replace)} events ({pins} driver_set, "
                f"{len(replace) - pins} of set_driver actions), kept {kept} as they were; "
                f"the log before is {backup}"
            )
            for seq, what in replace:
                print(f"  event {seq}: {what}")
            for seq, what in naming:
                print(f"  event {seq} kept as it was: {what}")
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
