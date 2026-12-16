#!/usr/bin/env python3
"""2a recovery prototype: checkpoint, journal, crash injection, reconciliation.

Synthetic fixture only (F5-style fake journal/receiver). Not production code.
"""
import argparse
import json
import os
import sqlite3
import sys
from pathlib import Path

TASK_ID = "task-1"
PROJECT_ID = "project-a"
IDEM_KEY = "task-1:notify:v1"
EFFECT_ID = "effect-notify-1"

SCHEMA = """
CREATE TABLE IF NOT EXISTS tasks (
    id TEXT PRIMARY KEY, project_id TEXT NOT NULL, status TEXT NOT NULL,
    step TEXT NOT NULL, version INTEGER NOT NULL, wait_reason TEXT
);
CREATE TABLE IF NOT EXISTS events (
    seq INTEGER PRIMARY KEY AUTOINCREMENT, project_id TEXT NOT NULL,
    task_id TEXT NOT NULL, type TEXT NOT NULL, payload_json TEXT NOT NULL,
    state_version INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS checkpoints (
    task_id TEXT PRIMARY KEY, project_id TEXT NOT NULL, step TEXT NOT NULL,
    state_json TEXT NOT NULL, event_seq INTEGER NOT NULL, updated_at TEXT
);
CREATE TABLE IF NOT EXISTS journal (
    idem_key TEXT PRIMARY KEY, task_id TEXT NOT NULL, project_id TEXT NOT NULL,
    effect_id TEXT NOT NULL, state TEXT NOT NULL, payload_json TEXT NOT NULL,
    receipt_json TEXT, updated_at TEXT
);
CREATE TABLE IF NOT EXISTS audit (
    id INTEGER PRIMARY KEY AUTOINCREMENT, code TEXT NOT NULL, detail TEXT NOT NULL
);
"""

RECEIVER_SCHEMA = """
CREATE TABLE IF NOT EXISTS effects (
    idem_key TEXT PRIMARY KEY, effect_id TEXT NOT NULL, applied_count INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS attempts (
    id INTEGER PRIMARY KEY AUTOINCREMENT, idem_key TEXT NOT NULL, outcome TEXT NOT NULL
);
"""


def connect(db_path, schema=SCHEMA):
    conn = sqlite3.connect(db_path, isolation_level=None)
    conn.row_factory = sqlite3.Row
    conn.execute("PRAGMA journal_mode=WAL")
    conn.execute("PRAGMA synchronous=FULL")
    conn.executescript(schema)
    return conn


def emit(conn, etype, payload, state_version):
    conn.execute(
        "INSERT INTO events(project_id, task_id, type, payload_json, state_version) VALUES (?,?,?,?,?)",
        (PROJECT_ID, TASK_ID, etype, json.dumps(payload, sort_keys=True), state_version),
    )


def audit(conn, code, detail):
    conn.execute("INSERT INTO audit(code, detail) VALUES (?,?)", (code, detail))


def crash(point):
    # Hard exit: no finally blocks, no SQLite commit/rollback helpers run.
    os._exit(17)


def init_task(conn):
    row = conn.execute("SELECT id FROM tasks WHERE id=?", (TASK_ID,)).fetchone()
    if row:
        return
    conn.execute("BEGIN IMMEDIATE")
    conn.execute(
        "INSERT INTO tasks(id, project_id, status, step, version, wait_reason) VALUES (?,?,?,?,?,?)",
        (TASK_ID, PROJECT_ID, "running", "init", 0, None),
    )
    emit(conn, "task.created", {"goal": "synthetic recovery fixture"}, 0)
    conn.execute(
        "INSERT INTO checkpoints(task_id, project_id, step, state_json, event_seq, updated_at) VALUES (?,?,?,?,?,?)",
        (TASK_ID, PROJECT_ID, "init", json.dumps({"completed": []}), 1, "fake-clock-0"),
    )
    conn.execute("COMMIT")


def receiver_apply(receiver_path, idem_key):
    r = connect(receiver_path, RECEIVER_SCHEMA)
    try:
        r.execute("BEGIN IMMEDIATE")
        row = r.execute("SELECT effect_id, applied_count FROM effects WHERE idem_key=?", (idem_key,)).fetchone()
        if row is None:
            r.execute(
                "INSERT INTO effects(idem_key, effect_id, applied_count) VALUES (?,?,1)",
                (idem_key, EFFECT_ID),
            )
            applied = 1
        else:
            applied = row["applied_count"]
        r.execute("INSERT INTO attempts(idem_key, outcome) VALUES (?,?)", (idem_key, "accepted"))
        r.execute("COMMIT")
        return {"effect_id": EFFECT_ID, "applied_count": applied, "deduped": applied == 1 and row is not None}
    finally:
        r.close()


def receiver_readback(receiver_path, idem_key):
    r = connect(receiver_path, RECEIVER_SCHEMA)
    try:
        row = r.execute("SELECT effect_id, applied_count FROM effects WHERE idem_key=?", (idem_key,)).fetchone()
        return {"state": "present", "effect_id": row["effect_id"], "applied_count": row["applied_count"]} if row else {"state": "absent"}
    finally:
        r.close()


def receiver_metrics(receiver_path):
    r = connect(receiver_path, RECEIVER_SCHEMA)
    try:
        effects = r.execute("SELECT COUNT(*) c FROM effects").fetchone()["c"]
        attempts = r.execute("SELECT COUNT(*) c FROM attempts").fetchone()["c"]
        return {"effect_rows": effects, "dispatch_attempts": attempts}
    finally:
        r.close()


def one_checkpoint(conn, step, completed, etype, payload, crash_at=None):
    """Atomically persist checkpoint + event + task progress."""
    row = conn.execute("SELECT version FROM tasks WHERE id=?", (TASK_ID,)).fetchone()
    version = row["version"] + 1
    conn.execute("BEGIN IMMEDIATE")
    conn.execute(
        "UPDATE tasks SET step=?, version=?, status='running', wait_reason=NULL WHERE id=?",
        (step, version, TASK_ID),
    )
    emit(conn, etype, payload, version)
    seq = conn.execute("SELECT MAX(seq) m FROM events WHERE task_id=?", (TASK_ID,)).fetchone()["m"]
    conn.execute(
        "UPDATE checkpoints SET step=?, state_json=?, event_seq=?, updated_at=? WHERE task_id=?",
        (step, json.dumps({"completed": completed}), seq, "fake-clock", TASK_ID),
    )
    if crash_at == "before_checkpoint_commit":
        # Transaction is open; hard exit forces a rollback on next open.
        crash(crash_at)
    conn.execute("COMMIT")
    if crash_at == "after_checkpoint_commit":
        crash(crash_at)


def dispatch_effect(conn, receiver_path, crash_at=None, readback_enabled=True):
    """Journal-first dispatch with crash points around prepared/dispatched/confirm."""
    j = conn.execute("SELECT state FROM journal WHERE idem_key=?", (IDEM_KEY,)).fetchone()
    if j is None:
        conn.execute("BEGIN IMMEDIATE")
        conn.execute(
            "INSERT INTO journal(idem_key, task_id, project_id, effect_id, state, payload_json, updated_at) VALUES (?,?,?,?,?,?,?)",
            (IDEM_KEY, TASK_ID, PROJECT_ID, EFFECT_ID, "prepared", json.dumps({"effect": "notify", "target": "synthetic://receiver"}), "fake-clock"),
        )
        emit(conn, "effect.prepared", {"idem_key": IDEM_KEY, "effect_id": EFFECT_ID}, conn.execute("SELECT version FROM tasks WHERE id=?", (TASK_ID,)).fetchone()["version"] + 1)
        conn.execute("COMMIT")
        if crash_at == "after_prepare":
            crash(crash_at)
    j = conn.execute("SELECT state FROM journal WHERE idem_key=?", (IDEM_KEY,)).fetchone()
    if j["state"] == "prepared":
        conn.execute("BEGIN IMMEDIATE")
        conn.execute("UPDATE journal SET state='dispatched', updated_at='fake-clock' WHERE idem_key=?", (IDEM_KEY,))
        emit(conn, "effect.dispatched", {"idem_key": IDEM_KEY}, conn.execute("SELECT version FROM tasks WHERE id=?", (TASK_ID,)).fetchone()["version"] + 1)
        conn.execute("COMMIT")
        if crash_at == "before_dispatch_call":
            crash(crash_at)
    # Remote call (idempotent at receiver by idem_key).
    receipt = receiver_apply(receiver_path, IDEM_KEY)
    if crash_at == "after_dispatch_before_confirm":
        crash(crash_at)
    confirm_effect(conn, receipt)


def confirm_effect(conn, receipt):
    with_tx(conn, lambda c: _confirm_writes(c, receipt))


def _confirm_writes(conn, receipt):
    version = conn.execute("SELECT version FROM tasks WHERE id=?", (TASK_ID,)).fetchone()["version"] + 1
    conn.execute(
        "UPDATE journal SET state='confirmed', receipt_json=?, updated_at='fake-clock' WHERE idem_key=?",
        (json.dumps(receipt, sort_keys=True), IDEM_KEY),
    )
    conn.execute(
        "UPDATE tasks SET status='completed', step='done', version=?, wait_reason=NULL WHERE id=?",
        (version, TASK_ID),
    )
    emit(conn, "effect.confirmed", {"idem_key": IDEM_KEY, "receipt": receipt}, version)
    emit(conn, "task.completed", {"effect": "notify", "evidence": "receiver-receipt"}, version)
    conn.execute(
        "UPDATE checkpoints SET step='done', state_json=?, event_seq=?, updated_at='fake-clock' WHERE task_id=?",
        (json.dumps({"completed": ["analyze", "notify"]}), conn.execute("SELECT MAX(seq) m FROM events").fetchone()["m"], TASK_ID),
    )


def run_task(conn, receiver_path, crash_at=None, max_steps=10):
    init_task(conn)
    for _ in range(max_steps):
        row = conn.execute("SELECT status, step FROM tasks WHERE id=?", (TASK_ID,)).fetchone()
        if row["status"] in ("completed", "reconciling", "failed", "cancelled"):
            return row["status"]
        cp = conn.execute("SELECT step, state_json FROM checkpoints WHERE task_id=?", (TASK_ID,)).fetchone()
        completed = json.loads(cp["state_json"])["completed"]
        if "analyze" not in completed:
            one_checkpoint(
                conn, "analyze", ["analyze"], "step.completed",
                {"step": "analyze", "summary": "fixture analysis"}, crash_at,
            )
            continue
        j = conn.execute("SELECT state FROM journal WHERE idem_key=?", (IDEM_KEY,)).fetchone()
        if j is None or j["state"] in ("prepared", "dispatched"):
            # Re-entering dispatch from a fresh state (no crash) or a prepared/dispatched journal
            # is handled by recovery reconciliation, not by blind re-dispatch.
            if j is not None:
                return "needs_recovery"
            dispatch_effect(conn, receiver_path, crash_at)
            continue
        return row["status"]
    return "max_steps_exceeded"


def mark_reconciling(conn, code):
    version = conn.execute("SELECT version FROM tasks WHERE id=?", (TASK_ID,)).fetchone()["version"] + 1
    conn.execute("BEGIN IMMEDIATE")
    conn.execute("UPDATE journal SET state='uncertain', updated_at='fake-clock' WHERE idem_key=?", (IDEM_KEY,))
    conn.execute(
        "UPDATE tasks SET status='reconciling', wait_reason='uncertainEffect', version=? WHERE id=?",
        (version, TASK_ID),
    )
    emit(conn, "effect.uncertain", {"idem_key": IDEM_KEY, "reason": "readback_unavailable"}, version)
    audit(conn, "EFFECT_UNCERTAIN", "no automatic retry; owner decision required")
    conn.execute("COMMIT")


def recover(conn, receiver_path, readback_enabled=True, owner_decision=None):
    init_task(conn)
    row = conn.execute("SELECT status, step FROM tasks WHERE id=?", (TASK_ID,)).fetchone()
    if row["status"] == "completed":
        return {"result": "already_completed"}

    cp = conn.execute("SELECT step, state_json FROM checkpoints WHERE task_id=?", (TASK_ID,)).fetchone()
    completed = json.loads(cp["state_json"])["completed"]
    j = conn.execute("SELECT state FROM journal WHERE idem_key=?", (IDEM_KEY,)).fetchone()
    out = {"result": "resumed"}

    if j is not None and j["state"] in ("prepared", "dispatched", "uncertain"):
        rb = receiver_readback(receiver_path, IDEM_KEY) if readback_enabled else {"state": "unavailable"}
        if rb["state"] == "present":
            confirm_effect(conn, {"effect_id": rb["effect_id"], "applied_count": rb["applied_count"], "source": "readback"})
            out["result"] = "reconciled_present_no_redispatch"
            return out
        if rb["state"] == "unavailable":
            if j["state"] != "uncertain":
                mark_reconciling(conn, "READBACK_UNAVAILABLE")
            if owner_decision == "confirm":
                confirm_effect(conn, {"effect_id": EFFECT_ID, "applied_count": 1, "source": "owner-decision"})
                audit(conn, "OWNER_DECISION_CONFIRM", "owner confirmed effect without redispatch")
                out["result"] = "owner_confirmed_no_redispatch"
            elif owner_decision == "retry":
                # Explicit owner authorization permits one idempotent retry under the same key.
                audit(conn, "OWNER_DECISION_RETRY", "explicit owner retry under idempotency key")
                with_tx(conn, lambda c: c.execute("UPDATE journal SET state='dispatched' WHERE idem_key=?", (IDEM_KEY,)))
                receipt = receiver_apply(receiver_path, IDEM_KEY)
                confirm_effect(conn, receipt)
                out["result"] = "owner_retry_idempotent"
            else:
                out["result"] = "waiting_owner_decision"
            return out
        # Authoritative read-back says absent.
        if j["state"] == "prepared":
            # Nothing was dispatched: continue normal path.
            with_tx(conn, lambda c: c.execute("UPDATE journal SET state='dispatched' WHERE idem_key=?", (IDEM_KEY,)))
            receipt = receiver_apply(receiver_path, IDEM_KEY)
            confirm_effect(conn, receipt)
            out["result"] = "prepared_dispatched_once"
            return out
        # dispatched + readback absent: safe idempotent retry under the same key.
        receipt = receiver_apply(receiver_path, IDEM_KEY)
        confirm_effect(conn, receipt)
        out["result"] = "absent_redispatch_idempotent"
        return out

    if row["status"] == "reconciling" and owner_decision == "confirm":
        confirm_effect(conn, {"effect_id": EFFECT_ID, "applied_count": 1, "source": "owner-decision"})
        audit(conn, "OWNER_DECISION_CONFIRM", "owner confirmed effect without redispatch")
        out["result"] = "owner_confirmed_no_redispatch"
        return out
    if row["status"] == "reconciling" and owner_decision == "retry":
        audit(conn, "OWNER_DECISION_RETRY", "explicit owner retry under idempotency key")
        with_tx(conn, lambda c: c.execute("UPDATE journal SET state='dispatched' WHERE idem_key=?", (IDEM_KEY,)))
        receipt = receiver_apply(receiver_path, IDEM_KEY)
        confirm_effect(conn, receipt)
        out["result"] = "owner_retry_idempotent"
        return out

    status = run_task(conn, receiver_path)
    out["result"] = f"resumed:{status}"
    return out


def with_tx(conn, fn):
    conn.execute("BEGIN IMMEDIATE")
    try:
        fn(conn)
        conn.execute("COMMIT")
    except BaseException:
        conn.execute("ROLLBACK")
        raise


def replay_events(conn, cursor=0):
    rows = conn.execute(
        "SELECT seq, type, payload_json, state_version FROM events WHERE task_id=? AND seq>? ORDER BY seq",
        (TASK_ID, cursor),
    ).fetchall()
    return [
        {"seq": r["seq"], "type": r["type"], "state_version": r["state_version"],
         "payload": json.loads(r["payload_json"])}
        for r in rows
    ]


def projection_status(events):
    status = "none"
    for e in events:
        if e["type"] == "task.created":
            status = "running"
        elif e["type"] == "effect.uncertain":
            status = "reconciling"
        elif e["type"] == "task.completed":
            status = "completed"
    return status


def integrity_report(conn):
    rows = conn.execute("SELECT seq, type, state_version FROM events ORDER BY seq").fetchall()
    seqs = [r["seq"] for r in rows]
    contiguous = seqs == list(range(1, len(seqs) + 1)) if seqs else True
    cp = conn.execute("SELECT step, event_seq, state_json FROM checkpoints WHERE task_id=?", (TASK_ID,)).fetchone()
    task = conn.execute("SELECT status, step, version FROM tasks WHERE id=?", (TASK_ID,)).fetchone()
    cp_seq_exists = cp is None or cp["event_seq"] in seqs
    events = replay_events(conn)
    return {
        "event_count": len(seqs),
        "seq_contiguous": contiguous,
        "checkpoint_event_exists": cp_seq_exists,
        "state_projection": projection_status(events),
        "task_status": task["status"] if task else None,
        "state_events_agree": (projection_status(events) == task["status"]) if task else False,
        "task_version": task["version"] if task else None,
        "checkpoint_step": cp["step"] if cp else None,
    }


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--db", default="state.db")
    ap.add_argument("--receiver", default="receiver.db")
    sub = ap.add_subparsers(dest="cmd", required=True)
    p_run = sub.add_parser("run")
    p_run.add_argument("--crash-at", default=None)
    p_rec = sub.add_parser("recover")
    p_rec.add_argument("--no-readback", action="store_true")
    p_rec.add_argument("--owner-decision", choices=["confirm", "retry"], default=None)
    sub.add_parser("status")
    args = ap.parse_args()

    conn = connect(args.db)
    try:
        if args.cmd == "run":
            status = run_task(conn, args.receiver, args.crash_at)
            print(json.dumps({"status": status}))
        elif args.cmd == "recover":
            res = recover(conn, args.receiver, readback_enabled=not args.no_readback, owner_decision=args.owner_decision)
            res["integrity"] = integrity_report(conn)
            res["events"] = replay_events(conn)
            res["receiver"] = receiver_metrics(args.receiver)
            print(json.dumps(res, indent=2))
        elif args.cmd == "status":
            print(json.dumps(integrity_report(conn), indent=2))
    finally:
        conn.close()


if __name__ == "__main__":
    main()
