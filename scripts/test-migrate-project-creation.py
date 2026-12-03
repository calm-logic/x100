"""Tests for the one-off project creation migration."""
import importlib.util
import json
from pathlib import Path
import sqlite3
import unittest
import tempfile
import subprocess
import contextlib

spec = importlib.util.spec_from_file_location("creation", Path(__file__).with_name("migrate-project-creation.py"))
creation = importlib.util.module_from_spec(spec)
spec.loader.exec_module(creation)


class Migration(unittest.TestCase):
    def test_retains_identity_and_sequence_numbers_and_leaves_unrelated_actions(self):
        events = [
            {"created": {"ceo": "chief"}},
            {"set_up": {"name": "Shop", "intent": "A shop"}},
            {"action_proposed": {"id": "a", "request": {"tool": {"call": {"initialize_project": {}}}}}},
            {"action": {"action": "a", "event": "finished"}},
            "project_initialized",
            {"action": {"action": "b", "event": "finished"}},
        ]
        db = sqlite3.connect(":memory:")
        db.execute("create table events (seq integer primary key, event text)")
        db.executemany("insert into events values (?,?)", enumerate(map(json.dumps, events), 1))
        changes = list(creation.replacements(db))
        self.assertEqual([seq for seq, _, _ in changes], [1, 2, 3, 4, 5])
        self.assertEqual(json.loads(changes[1][2]), {"renamed": events[1]["set_up"]})
        self.assertEqual(json.loads(changes[0][2])["created"]["name"], "Shop")
        for _, old, new in changes[2:]:
            self.assertEqual(json.loads(new)["removed"]["what"], old)
        db.executemany("update events set event=? where seq=?", ((new,seq) for seq,_,new in changes))
        self.assertEqual(list(creation.replacements(db)), [])
        db.close()


    def test_failed_fold_restores_all_projects_and_success_keeps_backups(self):
        with tempfile.TemporaryDirectory() as scratch:
            root = Path(scratch)
            paths = []
            for name in ("one", "two"):
                path = root / "projects" / name / "store.sqlite"
                path.parent.mkdir(parents=True)
                with contextlib.closing(sqlite3.connect(path)) as db, db:
                    db.execute("create table events (seq integer primary key, event text)")
                    db.execute("insert into events values (1, ?)", ('{"created":{}}',))
                paths.append(path)

            def first(path):
                with contextlib.closing(sqlite3.connect(path)) as db:
                    return json.loads(db.execute("select event from events").fetchone()[0])

            with self.assertRaises(subprocess.CalledProcessError):
                creation.migrate(root, "/bin/false")
            for path in paths:
                self.assertEqual(first(path), {"created": {}})
                self.assertFalse(path.with_suffix(".sqlite.pre-project-creation").exists())
            creation.migrate(root, "/bin/true")
            creation.migrate(root, "/bin/true")
            for path in paths:
                self.assertEqual(first(path), {"created": {"name": path.parent.name}})
                self.assertEqual(first(path.with_suffix(".sqlite.pre-project-creation")), {"created": {}})


if __name__ == "__main__":
    unittest.main()
