#!/usr/bin/env python3
"""2d storage and replay prototype: SQLite WAL crash transactions, backup/restore, signed SSE cursor replay."""
import argparse
import base64
import hashlib
import hmac
import json
import os
import sqlite3
import sys
from pathlib import Path

CURSOR_KEY = b"fixture-cursor-signing-key-not-secret"
SCHEMA = """
CREATE TABLE IF NOT EXISTS tasks(
    id TEXT PRIMARY KEY, project_id TEXT NOT NULL, status TEXT NOT NULL, version INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS events(
    seq INTEGER PRIMARY KEY AUTOINCREMENT, project_id TEXT NOT NULL, task_id TEXT NOT NULL,
    type TEXT NOT NULL, payload TEXT NOT NULL, state_version INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS checkpoints(
    task_id TEXT PRIMARY KEY, project_id TEXT NOT NULL, event_seq INTEGER NOT NULL, state TEXT NOT NULL
);
"""


def connect(db_path, schema=SCHEMA):
    conn = sqlite3.connect(db_path, isolation_level=None)
    conn.row_factory = sqlite3.Row
    conn.execute("PRAGMA journal_mode=WAL")
    conn.execute("PRAGMA synchronous=FULL")
    if schema:
        conn.executescript(schema)
    return conn


def init_task(conn, project_id="project-a", task_id="task-1"):
    row = conn.execute("SELECT id FROM tasks WHERE id=?", (task_id,)).fetchone()
    if row:
        return
    conn.execute("BEGIN IMMEDIATE")
    conn.execute("INSERT INTO tasks(id, project_id, status, version) VALUES (?,?,?,?)", (task_id, project_id, "running", 0))
    conn.execute("INSERT INTO events(project_id, task_id, type, payload, state_version) VALUES (?,?,?,?,?)",
                 (project_id, task_id, "task.created", json.dumps({"fixture": True}), 0))
    conn.execute("INSERT INTO checkpoints(task_id, project_id, event_seq, state) VALUES (?,?,?,?)",
                 (task_id, project_id, conn.execute("SELECT MAX(seq) m FROM events").fetchone()["m"], json.dumps({"status": "running", "version": 0})))
    conn.execute("COMMIT")


def transition(conn, new_status, etype, payload, crash_at=None, project_id="project-a", task_id="task-1"):
    """Atomically write state + event + checkpoint in one transaction. Optional hard crash."""
    cur = conn.execute("SELECT version FROM tasks WHERE id=?", (task_id,)).fetchone()
    new_version = cur["version"] + 1
    conn.execute("BEGIN IMMEDIATE")
    conn.execute("UPDATE tasks SET status=?, version=? WHERE id=?", (new_status, new_version, task_id))
    conn.execute("INSERT INTO events(project_id, task_id, type, payload, state_version) VALUES (?,?,?,?,?)",
                 (project_id, task_id, etype, json.dumps(payload), new_version))
    seq = conn.execute("SELECT MAX(seq) m FROM events WHERE task_id=?", (task_id,)).fetchone()["m"]
    conn.execute("UPDATE checkpoints SET event_seq=?, state=? WHERE task_id=?",
                 (seq, json.dumps({"status": new_status, "version": new_version}), task_id))
    if crash_at == "before_commit":
        os._exit(17)
    conn.execute("COMMIT")
    if crash_at == "after_commit":
        os._exit(17)
    return new_version


def child_loop(db_path, k, crash_after_commit):
    conn = connect(db_path)
    init_task(conn)
    try:
        for i in range(1, 6):
            is_k = i == k
            transition(
                conn, "running", "step.completed", {"step": i},
                crash_at=("after_commit" if crash_after_commit else "before_commit") if is_k else None,
            )
    finally:
        if not (os.path.exists(db_path)):
            pass
    conn.close()


def child_single(db_path, crash_at):
    conn = connect(db_path)
    init_task(conn)
    transition(conn, "running", "step.completed", {"step": "analyze"}, crash_at=crash_at)
    conn.close()


def projection(conn, task_id="task-1"):
    rows = conn.execute("SELECT seq, type, state_version FROM events WHERE task_id=? ORDER BY seq", (task_id,)).fetchall()
    status = "none"
    version = None
    for r in rows:
        if r["type"] == "task.created":
            status, version = "running", r["state_version"]
        elif r["type"] == "step.completed":
            status, version = "running", r["state_version"]
        elif r["type"] == "task.completed":
            status, version = "completed", r["state_version"]
    return {"status": status, "version": version, "events": len(rows)}


def integrity(conn, task_id="task-1"):
    ic = conn.execute("PRAGMA integrity_check").fetchone()[0]
    journal_mode = conn.execute("PRAGMA journal_mode").fetchone()[0]
    seqs = [r["seq"] for r in conn.execute("SELECT seq FROM events ORDER BY seq").fetchall()]
    contiguous = seqs == list(range(seqs[0], seqs[-1] + 1)) if seqs else True
    task = conn.execute("SELECT status, version FROM tasks WHERE id=?", (task_id,)).fetchone()
    proj = projection(conn, task_id)
    cp = conn.execute("SELECT event_seq, state FROM checkpoints WHERE task_id=?", (task_id,)).fetchone()
    cp_state = json.loads(cp["state"]) if cp else None
    return {
        "integrity_check": ic,
        "journal_mode": journal_mode,
        "seq_contiguous_global": contiguous,
        "event_count": len(seqs),
        "event_seq_min": seqs[0] if seqs else None,
        "event_seq_max": seqs[-1] if seqs else None,
        "task_status": task["status"] if task else None,
        "task_version": task["version"] if task else None,
        "projection": proj,
        "state_events_agree": bool(task) and proj["status"] == task["status"] and proj["version"] == task["version"],
        "checkpoint_matches_state": bool(cp) and cp_state == {"status": task["status"], "version": task["version"]},
    }


def sign_cursor(project_id, task_id, seq):
    payload = json.dumps({"p": project_id, "t": task_id, "s": int(seq)}, separators=(",", ":"), sort_keys=True).encode()
    sig = hmac.new(CURSOR_KEY, payload, hashlib.sha256).hexdigest()[:24]
    return base64.urlsafe_b64encode(payload).decode() + "." + sig


class CursorError(Exception):
    def __init__(self, code):
        super().__init__(code)
        self.code = code


def verify_cursor(token, project_id, task_id, max_seq):
    try:
        b64, sig = token.split(".", 1)
        payload = base64.urlsafe_b64decode(b64.encode())
        expected = hmac.new(CURSOR_KEY, payload, hashlib.sha256).hexdigest()[:24]
        if not hmac.compare_digest(sig, expected):
            raise CursorError("cursor_signature_invalid")
        obj = json.loads(payload)
    except CursorError:
        raise
    except Exception:
        raise CursorError("cursor_malformed") from None
    if obj.get("p") != project_id or obj.get("t") != task_id:
        raise CursorError("cursor_scope_mismatch")
    seq = obj.get("s")
    if not isinstance(seq, int) or seq < 0:
        raise CursorError("cursor_malformed")
    if seq > max_seq:
        raise CursorError("cursor_future")
    return seq


def replay(conn, project_id, task_id, cursor_token="", retention_min_seq=1):
    """SSE-style replay. Returns events with seq > cursor; explicit resync on retention gap."""
    state = conn.execute("SELECT status, version FROM tasks WHERE id=?", (task_id,)).fetchone()
    if state is None:
        raise CursorError("unknown_task")
    max_seq = conn.execute("SELECT COALESCE(MAX(seq),0) m FROM events WHERE project_id=? AND task_id=?", (project_id, task_id)).fetchone()["m"]
    if cursor_token == "":
        cursor_seq = 0
    else:
        cursor_seq = verify_cursor(cursor_token, project_id, task_id, max_seq)
    # Retention gap: events between cursor and retention_min_seq-1 were pruned.
    if cursor_seq < retention_min_seq - 1 and max_seq >= retention_min_seq:
        return {
            "resync_required": True,
            "reason": "retention_gap",
            "snapshot": {"status": state["status"], "version": state["version"], "min_seq": retention_min_seq},
            "events": [],
        }
    rows = conn.execute(
        "SELECT seq, type, payload, state_version FROM events WHERE project_id=? AND task_id=? AND seq>? ORDER BY seq",
        (project_id, task_id, cursor_seq),
    ).fetchall()
    events = [{"seq": r["seq"], "type": r["type"], "payload": json.loads(r["payload"]), "state_version": r["state_version"]} for r in rows]
    last_seq = events[-1]["seq"] if events else cursor_seq
    return {"resync_required": False, "events": events, "next_cursor": sign_cursor(project_id, task_id, last_seq)}


def client_apply_display(display_by_seq, events):
    """Client dedupe by seq: replaying the same cursor must not duplicate displayed events."""
    for ev in events:
        display_by_seq[ev["seq"]] = ev
    return len(display_by_seq)


def backup_db(src_path, dst_path):
    src = sqlite3.connect(src_path)
    dst = sqlite3.connect(dst_path)
    try:
        src.backup(dst)
    finally:
        dst.close()
        src.close()


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--db", required=True)
    sub = ap.add_subparsers(dest="cmd", required=True)
    p1 = sub.add_parser("single")
    p1.add_argument("--crash-at", choices=["before_commit", "after_commit"], required=True)
    p2 = sub.add_parser("loop")
    p2.add_argument("--k", type=int, required=True)
    p2.add_argument("--after-commit", action="store_true")
    args = ap.parse_args()
    if args.cmd == "single":
        child_single(args.db, args.crash_at)
    else:
        child_loop(args.db, args.k, args.after_commit)
    print(json.dumps({"child": "completed"}))


if __name__ == "__main__":
    main()
