#!/usr/bin/env python3
"""One-off PRD-23 migration for daemon-owned Objective and round events.

Run with the daemon stopped:
    python3 scripts/drop-objective.py ~/.local/share/x100

Rows keep their sequence, timestamp and actor. Removed event rows become the fold's migration
tombstone so old projects remain replayable without retaining Objective in production types.
"""

import fcntl
import json
import shutil
import sqlite3
import sys
from pathlib import Path

MIGRATION = "2026-11-29"
OLD = {"objective_set", "objective_cleared", "round_opened", "round"}


def lock(path):
    handle = open(path, "a")
    try:
        fcntl.flock(handle, fcntl.LOCK_EX | fcntl.LOCK_NB)
    except BlockingIOError as exc:
        raise SystemExit(f"refused: {path} is held; stop the daemon first") from exc
    return handle


def main(root):
    root = Path(root)
    daemon_lock = lock(root / "daemon.lock")
    del daemon_lock
    projects = root / "projects"
    if not projects.is_dir():
        raise SystemExit(f"refused: {root} is not an x100 data directory")
    for directory in sorted(projects.iterdir()):
        database = directory / "store.sqlite"
        if not database.is_file():
            continue
        project_lock = lock(directory / "store.lock")
        backup = directory / "store.sqlite.pre-objective"
        conn = sqlite3.connect(database)
        rows = conn.execute("select seq, event from events order by seq").fetchall()
        replacements = []
        for seq, text in rows:
            event = json.loads(text)
            if isinstance(event, dict) and OLD.intersection(event):
                replacements.append((seq, json.dumps({"removed": {"migration": MIGRATION, "what": "objective or round event"}}, separators=(",", ":"))))
        if replacements:
            shutil.copy2(database, backup)
            conn.executemany("update events set event=? where seq=?", [(text, seq) for seq, text in replacements])
            conn.commit()
            print(f"{directory.name}: replaced {len(replacements)} rows; backup {backup}")
        else:
            print(f"{directory.name}: nothing to replace")
        conn.close()
        del project_lock


if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit("usage: scripts/drop-objective.py DATA_DIR")
    main(sys.argv[1])
