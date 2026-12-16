#!/usr/bin/env python3
"""Drive 2a scenarios in fresh temp directories and assert observable outcomes."""
import json
import subprocess
import sys
import tempfile
from pathlib import Path

HERE = Path(__file__).resolve().parent
RECOVER = HERE / "recover.py"


def call(db, receiver, *args):
    p = subprocess.run(
        [sys.executable, str(RECOVER), "--db", str(db), "--receiver", str(receiver), *args],
        capture_output=True, text=True,
    )
    return p.returncode, p.stdout, p.stderr


def scenario(name, crash_at=None, readback=True, decisions=(None,), expect=None):
    with tempfile.TemporaryDirectory(prefix="synapbench-2a-") as td:
        td = Path(td)
        db, rec = td / "state.db", td / "receiver.db"
        code, out, err = call(db, rec, "run", *(["--crash-at", crash_at] if crash_at else []))
        crashed = code == 17
        results = []
        for dec in decisions:
            args = ["recover"]
            if not readback:
                args.append("--no-readback")
            if dec:
                args += ["--owner-decision", dec]
            c, o, e = call(db, rec, *args)
            assert c == 0, f"{name}: recovery failed rc={c}: {e}"
            results.append(json.loads(o))
        last = results[-1] if results else None
        final_code, final_out, _ = call(db, rec, "status")
        integrity = json.loads(final_out)
        record = {
            "scenario": name,
            "crash_at": crash_at,
            "crashed_rc": code,
            "crashed": crashed,
            "recovery_results": [r["result"] for r in results],
            "events": [e["type"] for e in last["events"]] if last else [],
            "integrity": integrity,
            "receiver": last["receiver"] if last else None,
        }
        for key, val in (expect or {}).items():
            got = record
            for part in key.split("."):
                if isinstance(got, list):
                    got = got[int(part)]
                else:
                    got = got[part] if isinstance(got, dict) else None
            assert got == val, f"{name}: expected {key}={val!r}, got {got!r}; record={json.dumps(record, indent=2)}"
        print("PASS", name, "->", json.dumps({
            "results": record["recovery_results"], "receiver": record["receiver"],
            "agree": record["integrity"]["state_events_agree"],
        }))
        return record


def main():
    records = []
    # A: crash inside the analyze checkpoint transaction -> rollback, rerun analyze once.
    records.append(scenario(
        "A_crash_before_checkpoint_commit", crash_at="before_checkpoint_commit",
        expect={
            "crashed": True,
            "recovery_results.0": "resumed:completed",
            "integrity.state_events_agree": True,
            "receiver.effect_rows": 1,
            "receiver.dispatch_attempts": 1,
        },
    ))
    # B: crash after analyze checkpoint commit -> analyze not repeated after restart.
    records.append(scenario(
        "B_crash_after_checkpoint_commit", crash_at="after_checkpoint_commit",
        expect={
            "recovery_results.0": "resumed:completed",
            "integrity.state_events_agree": True,
            "receiver.effect_rows": 1,
            "receiver.dispatch_attempts": 1,
        },
    ))
    # C: crash after journal prepared, before dispatch -> read-back absent -> one dispatch.
    records.append(scenario(
        "C_crash_after_prepare", crash_at="after_prepare",
        expect={
            "recovery_results.0": "prepared_dispatched_once",
            "integrity.state_events_agree": True,
            "receiver.effect_rows": 1,
            "receiver.dispatch_attempts": 1,
        },
    ))
    # D: crash after dispatched journal, before remote call -> absent -> idempotent retry.
    records.append(scenario(
        "D_crash_before_dispatch_call", crash_at="before_dispatch_call",
        expect={
            "recovery_results.0": "absent_redispatch_idempotent",
            "integrity.state_events_agree": True,
            "receiver.effect_rows": 1,
            "receiver.dispatch_attempts": 1,
        },
    ))
    # E: remote effect succeeded, crash before local confirmation, read-back present.
    records.append(scenario(
        "E_crash_after_dispatch_readback_present", crash_at="after_dispatch_before_confirm",
        expect={
            "recovery_results.0": "reconciled_present_no_redispatch",
            "integrity.state_events_agree": True,
            "receiver.effect_rows": 1,
            "receiver.dispatch_attempts": 1,
        },
    ))
    # F: same crash with read-back unavailable -> uncertain, no retry, owner decision needed.
    f = scenario(
        "F_crash_after_dispatch_readback_unavailable", crash_at="after_dispatch_before_confirm",
        readback=False, decisions=(None, "confirm"),
        expect={
            "recovery_results.0": "waiting_owner_decision",
            "recovery_results.1": "owner_confirmed_no_redispatch",
            "receiver.effect_rows": 1,
            "receiver.dispatch_attempts": 1,
        },
    )
    # Explicitly check no automatic dispatch happened while waiting for the owner.
    assert f["events"].count("effect.dispatched") == 1
    assert f["integrity"]["state_events_agree"] is True
    records.append(f)
    # G: read-back unavailable, owner explicitly authorizes idempotent retry -> still one effect.
    records.append(scenario(
        "G_readback_unavailable_owner_retry", crash_at="after_dispatch_before_confirm",
        readback=False, decisions=(None, "retry"),
        expect={
            "recovery_results.0": "waiting_owner_decision",
            "recovery_results.1": "owner_retry_idempotent",
            "receiver.effect_rows": 1,
            "receiver.dispatch_attempts": 2,
        },
    ))
    out = HERE / "observed-results.json"
    out.write_text(json.dumps(records, indent=2))
    print(f"\nAll {len(records)} scenarios passed. Results written to {out}")


if __name__ == "__main__":
    main()
