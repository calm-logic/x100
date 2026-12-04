#!/usr/bin/env python3
"""Migrate project creation with the daemon stopped.

Run python3 scripts/migrate-project-creation.py DATA_DIR CANDIDATE_FOLD_CHECK.
The migration preserves event sequence numbers and keeps pre-migration databases.
It reports project stores that lack a code directory.
"""
import argparse
import contextlib
import fcntl
import filecmp
import json
import os
from pathlib import Path
import sqlite3
import subprocess
import sys
import tempfile

MIGRATION = "project-creation"
TOOLS = {"set_up_project", "initialize_project"}


@contextlib.contextmanager
def lock(path):
    with path.open("a") as handle:
        fcntl.lockf(handle, fcntl.LOCK_EX | fcntl.LOCK_NB)
        yield


def replacements(db, fallback_name="Project"):
    row = db.execute("SELECT json_extract(event,'$.set_up.name') FROM events "
                     "WHERE json_type(event,'$.set_up.name')='text' ORDER BY seq LIMIT 1").fetchone()
    name = row[0] if row else fallback_name
    obsolete = set()
    for seq, raw in db.execute("SELECT seq,event FROM events ORDER BY seq"):
        event = json.loads(raw)
        updated = None
        if isinstance(event, dict) and "created" in event and "name" not in event["created"]:
            updated = {"created": dict(event["created"], name=name)}
        elif isinstance(event, dict) and "set_up" in event:
            updated = {"renamed": event["set_up"]}
        elif isinstance(event, dict) and event.get("driver", {}).get("event") == {"retired": "project_set_up"}:
            body = dict(event["driver"], event={"retired": "sandbox_changed"})
            updated = {"driver": body}
        else:
            remove = event == "project_initialized"
            if isinstance(event, dict):
                proposal = event.get("action_proposed", {})
                call = proposal.get("request", {}).get("tool", {}).get("call")
                if isinstance(call, dict) and TOOLS.intersection(call):
                    obsolete.add(proposal["id"])
                    remove = True
                if event.get("action", {}).get("action") in obsolete:
                    remove = True
            if remove:
                updated = {"removed": {"migration": MIGRATION, "what": raw}}
        if updated is not None:
            yield seq, raw, json.dumps(updated, separators=(",", ":"))


def backup(db, path):
    with tempfile.NamedTemporaryFile(dir=path.parent) as scratch:
        with contextlib.closing(sqlite3.connect(scratch.name)) as copy:
            db.backup(copy)
        try:
            os.link(scratch.name, path)
        except FileExistsError:
            if not filecmp.cmp(scratch.name, path, shallow=False):
                raise RuntimeError(f"Existing backup {path} differs from the current store") from None


def migrate(data, check):
    changed = []
    with lock(data / "daemon.lock"):
        try:
            for path in sorted((data / "projects").glob("*/store.sqlite")):
                with lock(path.with_name("store.lock")), contextlib.closing(sqlite3.connect(path)) as db:
                    has_code = db.execute(
                        "SELECT 1 FROM events WHERE json_type(event,'$.code_dir_set')='object' LIMIT 1"
                    ).fetchone()
                    if not has_code:
                        print(
                            f"Warning: {path} has no CodeDirSet. Its agents cannot start without a code directory.",
                            file=sys.stderr,
                            flush=True,
                        )
                    changes = list(replacements(db, path.parent.name))
                    if not changes:
                        continue
                    backup(db, path.with_suffix(".sqlite.pre-project-creation"))
                    with db:
                        db.executemany("UPDATE events SET event=? WHERE seq=?",
                                       ((new, seq) for seq, _, new in changes))
                    changed.append((path, changes))
        except BaseException:
            restore(changed)
            raise
    try:
        subprocess.run([check, data], check=True)
    except BaseException:
        with lock(data / "daemon.lock"):
            restore(changed)
        raise


def restore(changed):
    for path, changes in reversed(changed):
        with lock(path.with_name("store.lock")), contextlib.closing(sqlite3.connect(path)) as db, db:
            for seq, old, new in changes:
                if db.execute("UPDATE events SET event=? WHERE seq=? AND event=?",
                              (old, seq, new)).rowcount != 1:
                    raise RuntimeError(f"Event {seq} changed after migration in {path}")
        path.with_suffix(".sqlite.pre-project-creation").unlink()


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("data", type=Path)
    parser.add_argument("check", type=Path)
    args = parser.parse_args()
    if not (args.data / "daemon.sqlite").is_file() or not os.access(args.check, os.X_OK):
        parser.error("Supply a daemon data directory and the candidate x100-fold-check executable")
    migrate(args.data.resolve(), args.check.resolve())
