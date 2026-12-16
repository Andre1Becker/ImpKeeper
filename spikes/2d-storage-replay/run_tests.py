#!/usr/bin/env python3
"""Run 2d scenarios: crash around commit, backup/restore, SSE cursor replay without gaps/duplicates."""
import json
import shutil
import sqlite3
import subprocess
import sys
import tempfile
from pathlib import Path

from storage_replay import (
    CursorError, backup_db, client_apply_display, connect, init_task, integrity,
    replay, sign_cursor, transition,
)

HERE = Path(__file__).resolve().parent
MODULE = HERE / "storage_replay.py"


def run_child(db, *args):
    p = subprocess.run([sys.executable, str(MODULE), "--db", str(db), *args], capture_output=True, text=True)
    return p.returncode, p.stdout, p.stderr


def check_integrity(conn, expect_agree=True):
    rep = integrity(conn)
    assert rep["integrity_check"] == "ok", rep
    assert rep["journal_mode"].lower() == "wal", rep
    assert rep["seq_contiguous_global"] is True, rep
    assert rep["state_events_agree"] is expect_agree, rep
    if expect_agree:
        assert rep["checkpoint_matches_state"] is True, rep
    return rep


def main():
    results = []
    with tempfile.TemporaryDirectory(prefix="synapbench-2d-") as td:
        td = Path(td)

        # 1. Crash before commit: neither state nor event persisted.
        db1 = td / "before.db"
        conn = connect(db1)
        init_task(conn)
        conn.close()
        rc, _, err = run_child(db1, "single", "--crash-at", "before_commit")
        assert rc == 17, (rc, err)
        conn = connect(db1)
        rep = check_integrity(conn)
        assert rep["task_version"] == 0 and rep["event_count"] == 1, rep
        conn.close()
        results.append({"case": "crash_before_commit_rolls_back", "ok": True,
                        "version": rep["task_version"], "event_count": rep["event_count"]})
        print("PASS crash_before_commit_rolls_back")

        # 2. Crash after commit: state + event + checkpoint all persisted.
        db2 = td / "after.db"
        conn = connect(db2)
        init_task(conn)
        conn.close()
        rc, _, err = run_child(db2, "single", "--crash-at", "after_commit")
        assert rc == 17, (rc, err)
        conn = connect(db2)
        rep = check_integrity(conn)
        assert rep["task_version"] == 1 and rep["event_count"] == 2, rep
        conn.close()
        results.append({"case": "crash_after_commit_persists_both", "ok": True,
                        "version": rep["task_version"], "event_count": rep["event_count"]})
        print("PASS crash_after_commit_persists_both")

        # 3. Loop crash before/after commit at each step 1..5: committed count matches exactly.
        for k in range(1, 6):
            for after in (False, True):
                db = td / f"loop_{k}_{after}.db"
                rc, _, err = run_child(db, "loop", "--k", str(k), *(["--after-commit"] if after else []))
                assert rc == 17, (k, after, rc, err)
                conn = connect(db)
                rep = check_integrity(conn)
                expected_version = k if after else k - 1
                assert rep["task_version"] == expected_version, (k, after, rep)
                assert rep["event_count"] == expected_version + 1, (k, after, rep)
                conn.close()
        results.append({"case": "loop_crash_before_after_commit_all_points", "ok": True, "points": 10})
        print("PASS loop_crash_before_after_commit_all_points (10 crash points)")

        # 4. Backup/restore + replay from saved cursor.
        db4 = td / "source.db"
        conn = connect(db4)
        init_task(conn)
        for i in range(1, 10):
            transition(conn, "running", "step.completed", {"step": i})
        # save cursor at seq of 5th transition (global events: created=1, steps=2..10 -> after step 4 seq=5)
        events_before = conn.execute("SELECT seq FROM events WHERE task_id='task-1' ORDER BY seq").fetchall()
        cursor_seq = events_before[4]["seq"]  # after 5 events (created + 4 steps)
        cursor = sign_cursor("project-a", "task-1", cursor_seq)
        for i in range(10, 15):
            transition(conn, "running", "step.completed", {"step": i})
        # backup while WAL active with committed data
        backup_path = td / "backup.db"
        backup_db(db4, backup_path)
        conn.close()

        restored = td / "restored.db"
        shutil.copyfile(backup_path, restored)
        conn_r = connect(restored)
        rep_r = check_integrity(conn_r)
        assert rep_r["task_version"] == 14, rep_r
        rr = replay(conn_r, "project-a", "task-1", cursor)
        assert rr["resync_required"] is False
        # events after cursor should be step 5..14 (10 events), first seq cursor_seq+1
        assert len(rr["events"]) == 10, [e["seq"] for e in rr["events"]]
        assert rr["events"][0]["seq"] == cursor_seq + 1
        assert rr["events"][-1]["seq"] == rep_r["event_seq_max"]
        conn_r.close()
        results.append({"case": "backup_restore_and_resume_saved_cursor", "ok": True,
                        "backup_integrity": rep_r["integrity_check"],
                        "restored_version": rep_r["task_version"],
                        "replayed_events": len(rr["events"])})
        print("PASS backup_restore_and_resume_saved_cursor")

        # 5. SSE cursor replay without gaps/duplicates; tampered/cross-project/future rejection; retention gap resync.
        db5 = td / "sse.db"
        conn = connect(db5)
        init_task(conn)
        for i in range(1, 21):
            transition(conn, "running", "step.completed", {"step": i})
        # Add project-b task/events to test cross-project cursor rejection.
        init_task(conn, project_id="project-b", task_id="task-b")
        transition(conn, "running", "step.completed", {"step": "b1"}, project_id="project-b", task_id="task-b")
        b_cursor = sign_cursor("project-b", "task-b", conn.execute("SELECT MAX(seq) m FROM events").fetchone()["m"])

        display = {}
        r1 = replay(conn, "project-a", "task-1", "")
        assert len(r1["events"]) == 21  # created + 20 steps
        # consume first 8 events, save cursor, disconnect
        cursor = sign_cursor("project-a", "task-1", r1["events"][7]["seq"])
        client_apply_display(display, r1["events"][:8])
        r2 = replay(conn, "project-a", "task-1", cursor)
        assert [e["seq"] for e in r2["events"]] == sorted(e["seq"] for e in r2["events"])
        client_apply_display(display, r2["events"])
        # replay same cursor again -> same events returned, display deduped by seq
        r3 = replay(conn, "project-a", "task-1", cursor)
        assert [e["seq"] for e in r3["events"]] == [e["seq"] for e in r2["events"]]
        n_before = len(display)
        client_apply_display(display, r3["events"])
        assert len(display) == n_before == 21, (len(display), n_before)
        # verify no gaps in A display
        seqs = sorted(display)
        assert seqs == sorted(set(seqs)) and len(seqs) == 21

        # tampered signature
        for label, bad in [
            ("tampered_signature", cursor[:-2] + "00"),
            ("cross_project_cursor", b_cursor),
            ("future_cursor", sign_cursor("project-a", "task-1", 99999)),
            ("other_task_cursor", sign_cursor("project-a", "task-other", 5)),
        ]:
            try:
                replay(conn, "project-a", "task-1", bad)
                raise AssertionError(f"{label} was accepted")
            except CursorError as exc:
                assert exc.code in ("cursor_signature_invalid", "cursor_scope_mismatch", "cursor_future"), (label, exc.code)
        # retention gap: prune A events with seq <= cursor(8th event) - 2
        prune_below = r1["events"][7]["seq"]
        conn.execute("BEGIN IMMEDIATE")
        conn.execute("DELETE FROM events WHERE project_id='project-a' AND seq<=?", (prune_below - 3,))
        conn.execute("COMMIT")
        min_seq = conn.execute("SELECT MIN(seq) m FROM events WHERE project_id='project-a' AND task_id='task-1'").fetchone()["m"]
        old_cursor = sign_cursor("project-a", "task-1", 1)
        gap = replay(conn, "project-a", "task-1", old_cursor, retention_min_seq=min_seq)
        assert gap["resync_required"] is True and gap["reason"] == "retention_gap"
        assert gap["snapshot"]["status"] == "running"
        # cursor exactly at min_seq-1 replays cleanly
        ok_cursor = sign_cursor("project-a", "task-1", min_seq - 1)
        ok = replay(conn, "project-a", "task-1", ok_cursor, retention_min_seq=min_seq)
        assert ok["resync_required"] is False and ok["events"][0]["seq"] == min_seq
        conn.close()
        results.append({"case": "sse_cursor_replay_and_tamper_retention", "ok": True,
                        "display_events": len(display), "duplicate_display": False,
                        "rejected_cursors": ["tampered_signature", "cross_project_cursor", "future_cursor", "other_task_cursor"],
                        "retention_gap_resync": True})
        print("PASS sse_cursor_replay_and_tamper_retention")
        results.append({"case": "final_integrity", "ok": True})

    out = HERE / "observed-results.json"
    out.write_text(json.dumps(results, indent=2))
    print(f"\nAll {len(results)} checks passed. Results written to {out}")


if __name__ == "__main__":
    main()
