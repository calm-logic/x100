"""Tests for the one-off project creation migration."""
import importlib.util
import io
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
            {"driver": {"driver": "d", "event": {"retired": "project_set_up"}}},
        ]
        db = sqlite3.connect(":memory:")
        db.execute("create table events (seq integer primary key, event text)")
        db.executemany("insert into events values (?,?)", enumerate(map(json.dumps, events), 1))
        changes = list(creation.replacements(db))
        self.assertEqual([seq for seq, _, _ in changes], [1, 2, 3, 4, 5, 7])
        self.assertEqual(json.loads(changes[1][2]), {"renamed": events[1]["set_up"]})
        self.assertEqual(json.loads(changes[0][2])["created"]["name"], "Shop")
        for _, old, new in changes[2:5]:
            self.assertEqual(json.loads(new)["removed"]["what"], old)
        self.assertEqual(json.loads(changes[-1][2]),
                         {"driver": {"driver": "d", "event": {"retired": "sandbox_changed"}}})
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
                    if name == "two":
                        db.execute("insert into events values (2, ?)", ('{"code_dir_set":{"dir":"/repo"}}',))
                paths.append(path)

            def first(path):
                with contextlib.closing(sqlite3.connect(path)) as db:
                    return json.loads(db.execute("select event from events").fetchone()[0])

            warnings = io.StringIO()
            with contextlib.redirect_stderr(warnings), self.assertRaises(subprocess.CalledProcessError):
                creation.migrate(root, "/bin/false")
            self.assertIn(f"{paths[0]} has no CodeDirSet", warnings.getvalue())
            self.assertNotIn(str(paths[1]), warnings.getvalue())
            for path in paths:
                self.assertEqual(first(path), {"created": {}})
                self.assertFalse(path.with_suffix(".sqlite.pre-project-creation").exists())
            with contextlib.redirect_stderr(io.StringIO()):
                creation.migrate(root, "/bin/true")
                creation.migrate(root, "/bin/true")
            for path in paths:
                self.assertEqual(first(path), {"created": {"name": path.parent.name}})
                self.assertEqual(first(path.with_suffix(".sqlite.pre-project-creation")), {"created": {}})


    def test_interrupted_migration_reuses_only_a_matching_backup(self):
        with tempfile.TemporaryDirectory() as scratch:
            root = Path(scratch)
            path = root / "projects" / "old" / "store.sqlite"
            path.parent.mkdir(parents=True)
            backup = path.with_suffix(".sqlite.pre-project-creation")
            with contextlib.closing(sqlite3.connect(path)) as db:
                self.assertEqual(db.execute("PRAGMA journal_mode=WAL").fetchone(), ("wal",))
                with db:
                    db.execute("create table events (seq integer primary key, event text)")
                    db.execute("insert into events values (1, ?)", ('{"created":{}}',))
                    db.execute("insert into events values (2, ?)", ('{"code_dir_set":{"dir":"/repo"}}',))
                creation.backup(db, backup)

            with self.assertRaises(subprocess.CalledProcessError):
                creation.migrate(root, "/bin/false")
            self.assertFalse(backup.exists())

            # Leave a backup again as if the previous run stopped before changing any events.
            with contextlib.closing(sqlite3.connect(path)) as db:
                creation.backup(db, backup)
                original = db.execute("select event from events where seq=1").fetchone()[0]
                self.assertEqual(original, '{"created":{}}')
            before = backup.read_bytes()
            creation.migrate(root, "/bin/true")
            self.assertEqual(backup.read_bytes(), before)
            with contextlib.closing(sqlite3.connect(path)) as db:
                event = db.execute("select event from events where seq=1").fetchone()[0]
                self.assertEqual(json.loads(event), {"created": {"name": "old"}})

            # An older backup cannot stand in for the current database.
            with contextlib.closing(sqlite3.connect(path)) as db, db:
                db.execute("insert into events values (3, ?)", ('"project_initialized"',))
            with self.assertRaisesRegex(RuntimeError, "differs from the current store"):
                creation.migrate(root, "/bin/true")
            self.assertEqual(backup.read_bytes(), before)
            with contextlib.closing(sqlite3.connect(path)) as db:
                event = db.execute("select event from events where seq=3").fetchone()[0]
                self.assertEqual(event, '"project_initialized"')


if __name__ == "__main__":
    unittest.main()
