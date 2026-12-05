import importlib.util
import os
import subprocess
import sys
import textwrap
from pathlib import Path
import sqlite3
import tempfile
import unittest
import json

spec = importlib.util.spec_from_file_location("migration", Path(__file__).with_name("migrate-remove-trials.py"))
migration = importlib.util.module_from_spec(spec)
spec.loader.exec_module(migration)


class MigrationTest(unittest.TestCase):
    def test_lab_session_is_removed_without_removing_work_by_the_same_agent(self):
        events = [
            {"driver_started": {"id": "lab-run", "agent": "chief", "purpose": {"lab": {"trial": "t"}}}},
            {"driver": {"driver": "lab-run", "event": {"stopped": "lab_run_ended"}}},
            {"charged": {"payer": "lab"}},
            {"one_off_called": {"purpose": {"judge": {"trial": "t"}}}},
            {"budget_reached": "lab"},
            {"action_proposed": {"id": "a", "request": {"egress": {"driver": "lab-run"}}}},
            {"action": {"action": "a", "event": "carried_out"}},
            {"driver_started": {"id": "work", "agent": "chief", "purpose": "work"}},
        ]
        with tempfile.TemporaryDirectory() as directory:
            db = Path(directory) / "store.sqlite"
            with sqlite3.connect(db) as conn:
                conn.executescript("CREATE TABLE events(seq INTEGER PRIMARY KEY,event TEXT);"
                                   "CREATE TABLE transcript(pos INTEGER,entry TEXT);"
                                   "CREATE TABLE terminal(driver TEXT,pos INTEGER);")
                conn.executemany("INSERT INTO events VALUES (?,?)", enumerate(map(json.dumps, events), 1))
                for pos, driver in enumerate(["lab-run", "work"], 1):
                    conn.execute("INSERT INTO transcript VALUES (?,?)", (pos,json.dumps({"driver":driver})))
                    conn.execute("INSERT INTO terminal VALUES (?,?)", (driver,pos))
            self.assertEqual(migration.migrate(db), 7)
            with sqlite3.connect(db) as conn:
                self.assertEqual(conn.execute("SELECT pos FROM transcript").fetchall(), [(2,)])
                self.assertEqual(conn.execute("SELECT driver FROM terminal").fetchall(), [("work",)])
                self.assertEqual(json.loads(conn.execute("SELECT event FROM events WHERE seq=8").fetchone()[0]),events[-1])
            self.assertEqual(migration.migrate(db), 0)

    def test_old_calls_stay_scoped_to_the_original_driver(self):
        def action(call):
            return {"action_proposed": {"agent": "a", "request": {"tool": {"driver": "d", "call": call}}}}
        old = action({"read_transcript": {"before": 40, "limit": 2}})
        self.assertEqual(migration.rewrite(old), action({"thread": {
            "thread_kind": "agent", "thread": "a/d", "before": 40, "limit": 2}}))
        change = {"change": {"skill": "example"}, "signals": [1]}
        old = action({"propose_change": {"trial": {**change, "eval": {}}}})
        self.assertEqual(migration.rewrite(old), action({"propose_change": {"memory": change}}))

    def test_rewrite_keeps_positions_and_unrelated_text_and_can_run_twice(self):
        events = [
            {"created": {"settings": {"lab_share": 5, "trial_before_commit": False, "budget": 42}}},
            {"setting_changed": {"trial_before_commit": True}},
            {"trial_proposed": {"id": "old"}},
            {"skill_committed": {"skill": "example", "trial": "old"}},
            {"message_sent": {"body": "trial_before_commit"}},
        ]
        with tempfile.TemporaryDirectory() as directory:
            db = Path(directory) / "store.sqlite"
            with sqlite3.connect(db) as conn:
                conn.execute("CREATE TABLE events(seq INTEGER PRIMARY KEY, event TEXT)")
                conn.executemany("INSERT INTO events VALUES (?,?)", list(enumerate(map(json.dumps, events), 1)))
            self.assertEqual(migration.migrate(db), 4)
            self.assertEqual(migration.migrate(db), 0)
            with sqlite3.connect(db) as conn:
                after = {seq: json.loads(e) for seq, e in conn.execute("SELECT * FROM events")}
            self.assertEqual(after[1], {"created": {"settings": {"budget": 42}}})
            for seq in (2, 3):
                self.assertEqual(json.loads(after[seq]["removed"]["what"]), events[seq - 1])
            self.assertEqual(after[4], {"skill_committed": {"skill": "example"}})
            self.assertEqual(after[5], events[4])


    def data_directory(self, directory):
        """A data directory of two projects with a trial each, and the events they hold."""
        data = Path(directory)
        data.mkdir()
        (data / "daemon.sqlite").write_bytes(b"")
        events = [{"created": {"settings": {"lab_share": 5, "budget": 42}}},
                  {"trial_proposed": {"id": "old"}}]
        for name in ("one", "two"):
            db = data / "projects" / name / "store.sqlite"
            db.parent.mkdir(parents=True)
            with sqlite3.connect(db) as conn:
                conn.execute("CREATE TABLE events(seq INTEGER PRIMARY KEY, event TEXT)")
                conn.executemany("INSERT INTO events VALUES (?,?)", enumerate(map(json.dumps, events), 1))
        return data, events

    def check(self, directory, code):
        path = Path(directory) / "check"
        path.write_text(f"#!/bin/sh\nexit {code}\n")
        path.chmod(0o755)
        return path

    def stored(self, data, name):
        with sqlite3.connect(data / "projects" / name / "store.sqlite") as conn:
            return [json.loads(e) for (e,) in conn.execute("SELECT event FROM events ORDER BY seq")]

    def test_a_check_that_does_not_fold_puts_every_project_back(self):
        with tempfile.TemporaryDirectory() as directory:
            data, events = self.data_directory(Path(directory) / "x100")
            before = {name: self.stored(data, name) for name in ("one", "two")}
            with self.assertRaises(subprocess.CalledProcessError):
                migration.main(data, self.check(directory, 1))
            for name in ("one", "two"):
                self.assertEqual(self.stored(data, name), before[name])
                self.assertFalse(migration.backup_of(data / "projects" / name / "store.sqlite").exists())
            # With the check passing, the same run changes both and keeps their copies.
            migration.main(data, self.check(directory, 0))
            for name in ("one", "two"):
                self.assertEqual(self.stored(data, name)[0], {"created": {"settings": {"budget": 42}}})
                self.assertTrue(migration.backup_of(data / "projects" / name / "store.sqlite").exists())
            # A second run finds nothing to change, so the copies in place are no obstacle.
            migration.main(data, self.check(directory, 0))

    def test_a_copy_of_an_earlier_attempt_stops_the_run_before_anything_changes(self):
        with tempfile.TemporaryDirectory() as directory:
            data, events = self.data_directory(Path(directory) / "x100")
            migration.backup_of(data / "projects" / "two" / "store.sqlite").write_bytes(b"earlier")
            with self.assertRaisesRegex(RuntimeError, "nothing was changed"):
                migration.main(data, self.check(directory, 0))
            for name in ("one", "two"):
                self.assertEqual(self.stored(data, name), events)
            self.assertFalse(migration.backup_of(data / "projects" / "one" / "store.sqlite").exists())
            self.assertEqual(migration.backup_of(data / "projects" / "two" / "store.sqlite").read_bytes(), b"earlier")

    def test_a_held_lock_refuses_the_run(self):
        with tempfile.TemporaryDirectory() as directory:
            data, events = self.data_directory(Path(directory) / "x100")
            holder = subprocess.Popen(
                [sys.executable, "-c", textwrap.dedent("""
                    import fcntl, sys
                    f = open(sys.argv[1], "a")
                    fcntl.lockf(f, fcntl.LOCK_EX)
                    print("held", flush=True)
                    sys.stdin.read()
                """), str(data / "projects" / "two" / "store.lock")],
                stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)
            try:
                self.assertEqual(holder.stdout.readline().strip(), "held")
                with self.assertRaisesRegex(RuntimeError, "is held"):
                    migration.main(data, self.check(directory, 0))
            finally:
                holder.communicate()
            for name in ("one", "two"):
                self.assertEqual(self.stored(data, name), events)
                self.assertFalse(migration.backup_of(data / "projects" / name / "store.sqlite").exists())


if __name__ == "__main__":
    unittest.main()
