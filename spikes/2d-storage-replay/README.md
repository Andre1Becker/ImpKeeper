# 2d — Storage and replay prototype

**Question (Given/When/Then).** Given SQLite in WAL mode with state changes and events committed in one transaction, when a process dies before or after commit, then state and events must agree; a backup must restore; and an SSE client reconnecting with a saved signed cursor must resume without gaps or duplicate display while rejecting tampered/cross-project/future cursors and signalling retention gaps.

**Scope.** Synthetic local SQLite fixtures only; deterministic state transitions; crash via `os._exit(17)`; signed HMAC cursors with a fixture key (not a production secret scheme); no network/SSE server process (the replay function models the stream cursor contract).

**Files.**

- `storage_replay.py` — schema, atomic transition, crash child modes, integrity/projection checks, backup helper, signed cursor creation/verification, replay with resync, client display dedupe.
- `run_tests.py` — drives subprocess crash points, backup/restore and replay tests; writes `observed-results.json`.

## Run

```bash
cd spikes/2d-storage-replay
python3 run_tests.py
```

## Observed results — 2026-12-16

```
PASS crash_before_commit_rolls_back
PASS crash_after_commit_persists_both
PASS loop_crash_before_after_commit_all_points (10 crash points)
PASS backup_restore_and_resume_saved_cursor
PASS sse_cursor_replay_and_tamper_retention

All 6 checks passed. Results written to .../observed-results.json
```

Details:

- Crash before commit: `PRAGMA integrity_check` = `ok`, WAL mode confirmed, task version stayed 0, only the `task.created` event existed, state projection equals task state, checkpoint matched.
- Crash after commit: version 1 and 2 events persisted, state/events/checkpoint agreed.
- Loop crash at steps k=1..5 before commit (`k-1` transitions committed) and after commit (`k` transitions committed): all 10 points matched exactly; global event seq stayed contiguous.
- Backup taken with the online backup API while WAL had committed data; restored copy passed integrity, had version 14, and replaying from the saved cursor returned exactly the 10 events after it (first seq = cursor+1, last = max seq).
- SSE replay: 21 events for project A; consuming 8 events, saving cursor, disconnecting and replaying returned the remaining 13 in order; replaying the same cursor again returned the same events but client display stayed at 21 unique events (no duplicate display). Tampered signature, cross-project cursor, future seq and other-task cursor were all rejected. After pruning earlier events, an old cursor returned explicit `resync_required` with snapshot; a cursor exactly at retention boundary replayed cleanly.

## Verdict: VALIDATED (fixture scope)

### What worked
- Atomic state+event+checkpoint transactions in SQLite WAL held at 12 crash points; SQLite recovered uncommitted transactions.
- Backup/restore preserved state and event history and replayed from a saved cursor without loss or duplication.
- Signed, project/task-bound cursors rejected tampering/scope/future errors; retention gaps were explicit rather than silent.

### What didn't / limits
- No real SSE HTTP transport or browser client was exercised here (covered by fixture 2f/2e concerns); the replay function models the server contract.
- Cursor HMAC uses a fixture key; production needs an appropriate signing/opaque server-side cursor design and key management.
- Backups were not encrypted or tamper-checked in this spike (threat DAT-03/WP15 work); WAL crash tests ran on one local filesystem, not power-loss hardware.

### Recommendation for the real build
- Keep the single-transaction invariant for state + event + checkpoint in the Rust runtime; test with fault injection in CI.
- Use opaque, server-resolvable or signed cursors bound to project/stream identity; return explicit resync snapshots after retention gaps; dedupe by sequence on the client.
- Use SQLite's online backup API with encryption/checksums at rest and verify integrity/projection after restore.
