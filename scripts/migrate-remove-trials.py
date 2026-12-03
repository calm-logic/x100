#!/usr/bin/env python3
"""Remove retired lab settings and trial records, after the issue-status migration.

With the daemon stopped, pass the data directory and the candidate x100-fold-check.
Event sequence numbers, timestamps and actors stay in place.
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


def migrate(db):
    with contextlib.closing(sqlite3.connect(db)) as conn, conn:
        changes = []
        for seq, text in conn.execute("SELECT seq, event FROM events ORDER BY seq"):
            event = rewrite(json.loads(text))
            if event is not None:
                changes.append((json.dumps(event, separators=(",", ":")), seq))
        if changes:
            backup = db.with_suffix(".sqlite.pre-remove-trials")
            with backup.open("xb"):
                pass
            try:
                with contextlib.closing(sqlite3.connect(backup)) as previous:
                    conn.backup(previous)
            except BaseException:
                backup.unlink()
                raise
            conn.executemany("UPDATE events SET event = ? WHERE seq = ?", changes)
        return len(changes)


def main(data, check):
    if not (data / "daemon.sqlite").is_file() or not check.is_file():
        raise ValueError("expected an x100 data directory and a built x100-fold-check")
    with (data / "daemon.lock").open("a") as lock:
        fcntl.lockf(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        for db in sorted(data.glob("projects/*/store.sqlite")):
            with db.with_name("store.lock").open("a") as project_lock:
                fcntl.lockf(project_lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
                print(f"{db.parent.name}: {migrate(db)} rows rewritten", flush=True)
    subprocess.run([check.resolve(), data, "--tasks", "--threads"], check=True)


if __name__ == "__main__":
    if len(sys.argv) != 3:
        sys.exit("usage: migrate-remove-trials.py DATA_DIRECTORY X100_FOLD_CHECK")
    main(Path(sys.argv[1]), Path(sys.argv[2]))
