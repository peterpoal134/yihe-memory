"""Exercise the Windows import wizard with generated records and a temporary data root."""

import hashlib
import importlib.util
import os
from pathlib import Path
import sqlite3
import tempfile
import unittest
from contextlib import closing

PROJECT = Path(__file__).resolve().parents[1]


def load_wizard():
    spec = importlib.util.spec_from_file_location("wizard", PROJECT / "agents" / "migrate.py")
    wizard = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(wizard)
    exe = Path(os.environ.get("YIHE_GENERAL_LAUNCH_TEST_EXE", PROJECT / "target/release/yihe.exe"))
    if not exe.is_file() or exe.name.lower() != "yihe.exe":
        raise FileNotFoundError("Build yihe.exe first or set YIHE_GENERAL_LAUNCH_TEST_EXE")
    wizard.BASE = exe.resolve().parent
    return wizard


def example(path):
    with closing(sqlite3.connect(path)) as db:
        db.executescript("""
            CREATE TABLE messages(id INTEGER PRIMARY KEY,owner,conversation_id,message_id,role,text,recorded_at,metadata);
            CREATE TABLE ingest_keys(owner,conversation_id,role,external_id,deleted,body_hash,message_db_id);
            CREATE TABLE documents(id PRIMARY KEY,owner,conversation_id,kind,role,text,recorded_at,created_at,importance,status,disclosure,pinned,metadata);
            CREATE TABLE document_sources(document_id,message_id,start,end);
            CREATE TABLE document_dependencies(document_id,message_id);
            CREATE TABLE message_dependencies(dependent_id);
        """)
        rows = [
            ("a", "red", "later", "午后取件", 3.125, 0, "{}"),
            ("a", "blue", "first", "上午寄件", 1.25, 0, "{}"),
            ("a", "red", "hidden", "受限记录", 4, 0, '{"local_only":true}'),
            ("a", "red", "deleted", "已删除项", 5, 1, "{}"),
            ("a", "green", "third", "范围之外", 2, 0, "{}"),
            ("b", "blue", "first", "其他身份", 7, 0, "{}"),
        ]
        for i, (owner, room, event, text, at, deleted, meta) in enumerate(rows, 1):
            digest = hashlib.sha256(text.encode()).hexdigest()
            db.execute("INSERT INTO messages VALUES(?,?,?,?,'user',?,?,?)",
                       (i, owner, room, event, text, at, meta))
            db.execute("INSERT INTO ingest_keys VALUES(?,?,'user',?,?,?,?)",
                       (owner, room, event, deleted, digest, i))
            db.execute("INSERT INTO documents VALUES(?,?,?,'raw','user',?,?,?,1,'active','normal',0,'{}')",
                       (str(i), owner, room, text, at, at))
            db.execute("INSERT INTO document_sources VALUES(?,?,0,?)", (str(i), i, len(text)))
        for name, ref in [("same", 1), ("cross", 2)]:
            db.execute("INSERT INTO documents VALUES(?,'a','red','summary','user',?,4,4,0.6,'active','normal',1,'{}')",
                       (name, "summary-" + name))
            db.execute("INSERT INTO document_sources VALUES(?,?,0,4)", (name, ref))
            db.execute("INSERT INTO document_dependencies VALUES(?,?)", (name, ref))
        db.commit()


@unittest.skipUnless(os.name == "nt", "The import wizard targets Windows")
class Migration(unittest.TestCase):
    def test_filtered_import_and_duplicate_rollback(self):
        wizard = load_wizard()
        with tempfile.TemporaryDirectory(prefix="yihe-test-") as directory:
            root = Path(directory)
            source = root / "brain.db"
            dest = root / "store"
            example(source)
            before = wizard.old_files(source)

            def migrate():
                with wizard.lease(dest) as lock, tempfile.TemporaryDirectory(
                    dir=root, prefix=".yihe-import-"
                ) as tmp:
                    work = Path(tmp)
                    local, hashes = wizard.snapshot(source, work)
                    with closing(sqlite3.connect(local)) as db:
                        self.assertEqual(wizard.setup(db), ["a", "b"])
                        stats = wizard.project(db, work / "filtered.sqlite", "a", {"red", "blue"})
                    self.assertEqual(stats, {
                        "originals": 2, "knowledge": 1,
                        "skipped_originals": 2, "skipped_knowledge": 1,
                    })
                    return wizard.publish(dest, work, stats, source, hashes, lock)

            backup = migrate()
            self.assertEqual((backup / ".yihe-general").read_bytes(), wizard.MARK)
            journal = (dest / "conversations.data").read_bytes()
            self.assertLess(journal.index("上午寄件".encode()), journal.index("午后取件".encode()))
            self.assertIn(b'"recorded_at_ms":3125', journal)
            for text in ["受限记录", "已删除项", "范围之外", "其他身份"]:
                self.assertNotIn(text.encode(), journal)
            knowledge = (dest / "knowledge.data").read_bytes()
            self.assertIn(b"summary-same", knowledge)
            self.assertNotIn(b"summary-cross", knowledge)
            stored = wizard.inspect_tree(dest)
            with self.assertRaisesRegex(ValueError, "已迁移"):
                migrate()
            self.assertEqual(wizard.inspect_tree(dest), stored)
            self.assertEqual(wizard.old_files(source), before)


if __name__ == "__main__":
    unittest.main()
