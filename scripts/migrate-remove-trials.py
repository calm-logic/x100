#!/usr/bin/env python3
"""Remove retired lab settings and trial records, after the issue-status migration.

With the daemon stopped, pass the data directory and the candidate x100-fold-check.
Event sequence numbers, timestamps and actors stay in place. Each project that changes is first
copied to `store.sqlite.pre-remove-trials`. Nothing is touched while such a copy of an earlier
attempt is there, since it would be overwritten: remove it or restore it by hand first. If a
project fails or the check does not fold every project, every project this run changed is put
back from its copy, and the copies are removed.
"""
import contextlib
import fcntl
import json
from pathlib import Path
import sqlite3
import subprocess
import sys


def rewrite(event):
    if not isinstance(event, dict):
        return None
    fields = ("trial_before_commit", "lab_share")
    settings = event.get("created", {}).get("settings", {})
    if any(field in settings for field in fields):
        for field in fields:
            settings.pop(field, None)
        return event
    action = event.get("action_proposed", {})
    request = action.get("request", {})
    tool = request.get("tool", {}) if isinstance(request, dict) else {}
    call = tool.get("call")
    if isinstance(call, dict) and "read_transcript" in call:
        page = call["read_transcript"]
        tool["call"] = {"thread": {
            "thread_kind": "agent", "thread": f"{action['agent']}/{tool['driver']}",
            **{k: page[k] for k in ("limit", "before") if page.get(k) is not None},
        }}
        return event
    proposal = call.get("propose_change", {}) if isinstance(call, dict) else {}
    if isinstance(proposal, dict) and "trial" in proposal:
        change = proposal.pop("trial")
        change.pop("eval", None)
        proposal["memory"] = change
        return event
    change = event.get("setting_changed")
    if any(key in event for key in ("trial", "trial_proposed")) or (
        isinstance(change, dict) and any(field in change for field in fields)
    ):
        return {"removed": {"migration": "2026-12-03", "what": json.dumps(event)}}
    for key in ("skill_committed", "memory_compacted"):
        if key in event and "trial" in event[key]:
            del event[key]["trial"]
            return event
    return None


def plan(db):
    """The rows to rewrite, and the retired lab drivers, read without changing anything."""
    with contextlib.closing(sqlite3.connect(f"file:{db}?mode=ro", uri=True)) as conn:
        drivers = {row[0] for row in conn.execute("""
            SELECT json_extract(event,'$.driver_started.id') FROM events
            WHERE json_type(event,'$.driver_started.purpose.lab') IS NOT NULL
        """)}
        actions = set()
        changes = []
        for seq, text in conn.execute("SELECT seq, event FROM events ORDER BY seq"):
            original = json.loads(text)
            if isinstance(original, dict):
                proposed = original.get("action_proposed", {})
                request = proposed.get("request", {})
                if isinstance(request, dict) and any(
                    isinstance(v, dict) and v.get("driver") in drivers for v in request.values()
                ):
                    actions.add(proposed["id"])
                retired = (
                    original.get("driver_started", {}).get("id") in drivers
                    or original.get("driver", {}).get("driver") in drivers
                    or original.get("routine_egress", {}).get("driver") in drivers
                    or original.get("credential_used", {}).get("driver") in drivers
                    or original.get("charged", {}).get("payer") == "lab"
                    or original.get("budget_reached") == "lab"
                    or "judge" in (original.get("one_off_called", {}).get("purpose") or {})
                    or proposed.get("id") in actions
                    or original.get("action", {}).get("action") in actions
                )
            else:
                retired = False
            event = ({"removed": {"migration": "2026-12-03", "what": text}}
                     if retired else rewrite(original))
            if event is not None:
                changes.append((json.dumps(event, separators=(",", ":")), seq))
    return changes, drivers


def backup_of(db):
    return db.with_suffix(".sqlite.pre-remove-trials")


def apply(db, changes, drivers):
    """Copies the project, then rewrites it in one transaction. Without the rewrite, no copy stays."""
    backup = backup_of(db)
    with backup.open("xb"):
        pass
    try:
        with contextlib.closing(sqlite3.connect(db)) as conn, conn:
            with contextlib.closing(sqlite3.connect(backup)) as previous:
                conn.backup(previous)
            conn.executemany("UPDATE events SET event = ? WHERE seq = ?", changes)
            tables = {r[0] for r in conn.execute("SELECT name FROM sqlite_master WHERE type='table'")}
            for driver in drivers:
                if "transcript" in tables:
                    conn.execute("DELETE FROM transcript WHERE json_extract(entry,'$.driver')=?", (driver,))
                if "terminal" in tables:
                    conn.execute("DELETE FROM terminal WHERE driver=?", (driver,))
    except BaseException:
        backup.unlink(missing_ok=True)
        raise


def restore(db):
    """Puts a project back as its copy had it, then removes the copy."""
    backup = backup_of(db)
    with contextlib.closing(sqlite3.connect(backup)) as previous, \
            contextlib.closing(sqlite3.connect(db)) as conn:
        previous.backup(conn)
    backup.unlink()


def migrate(db):
    changes, drivers = plan(db)
    if changes:
        if backup_of(db).exists():
            raise RuntimeError(f"{backup_of(db)} exists: remove it or restore it by hand first")
        apply(db, changes, drivers)
    return len(changes)


@contextlib.contextmanager
def locked(data):
    """The daemon's lock and every project's, taken as the daemon takes them, or a refusal."""
    with contextlib.ExitStack() as locks:
        for path in [data / "daemon.lock"] + [
            db.with_name("store.lock") for db in sorted(data.glob("projects/*/store.sqlite"))
        ]:
            handle = locks.enter_context(path.open("a"))
            try:
                fcntl.lockf(handle, fcntl.LOCK_EX | fcntl.LOCK_NB)
            except OSError as e:
                raise RuntimeError(f"{path} is held, so the daemon or a check is running: {e}")
        yield


def main(data, check):
    if not (data / "daemon.sqlite").is_file() or not check.is_file():
        raise ValueError("expected an x100 data directory and a built x100-fold-check")
    done = []
    with locked(data):
        plans = {db: plan(db) for db in sorted(data.glob("projects/*/store.sqlite"))}
        copies = [backup_of(db) for db, (changes, _) in plans.items() if changes and backup_of(db).exists()]
        if copies:
            raise RuntimeError(
                "nothing was changed. These copies of an earlier attempt are in the way, remove or "
                "restore them by hand first: " + ", ".join(map(str, copies)))
        try:
            for db, (changes, drivers) in plans.items():
                if changes:
                    apply(db, changes, drivers)
                    done.append(db)
                print(f"{db.parent.name}: {len(changes)} rows rewritten", flush=True)
        except BaseException:
            put_back(done)
            raise
    # The check takes the same locks, so they are let go for it and taken again to put the
    # projects back if it does not fold them.
    try:
        subprocess.run([check.resolve(), data, "--tasks", "--threads"], check=True)
    except BaseException:
        with locked(data):
            put_back(done)
        raise


def put_back(done):
    for db in reversed(done):
        restore(db)
        print(f"{db.parent.name}: put back as it was", flush=True)


if __name__ == "__main__":
    if len(sys.argv) != 3:
        sys.exit("usage: migrate-remove-trials.py DATA_DIRECTORY X100_FOLD_CHECK")
    try:
        main(Path(sys.argv[1]), Path(sys.argv[2]))
    except (RuntimeError, ValueError, subprocess.CalledProcessError) as e:
        sys.exit(f"migrate-remove-trials: {e}")
