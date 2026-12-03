import importlib.util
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


if __name__ == "__main__":
    unittest.main()
