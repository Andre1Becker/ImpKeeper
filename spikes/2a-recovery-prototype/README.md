# 2a — Recovery prototype

**Question (Given/When/Then).** Given a task with checkpointed progress and an external-effect journal, when the process dies before/after a checkpoint commit or around effect dispatch/confirmation, then recovery must replay events, never duplicate a confirmed effect, and stop on an unknown outcome until the owner decides.

**Scope.** F5-style synthetic fixture only: local SQLite state/events/checkpoints/journal, a separate SQLite "remote receiver" with an idempotent effect counter, deterministic fake clock strings, crash injection via `os._exit(17)` (no cleanup handlers). No live devices, tools or providers.

**Files.**

- `recover.py` — state/event/checkpoint/journal schema and crash/recovery logic. CLI: `run [--crash-at ...]`, `recover [--no-readback] [--owner-decision confirm|retry]`, `status`.
- `run_scenarios.py` — spawns fresh scenarios in temp directories, asserts observable outcomes, writes `observed-results.json`.
- `observed-results.json` — machine-readable results from the run below.

## Run

```bash
cd spikes/2a-recovery-prototype
python3 run_scenarios.py
```

## Observed results — 2026-12-16

```
PASS A_crash_before_checkpoint_commit -> {"results": ["resumed:completed"], "receiver": {"effect_rows": 1, "dispatch_attempts": 1}, "agree": true}
PASS B_crash_after_checkpoint_commit -> {"results": ["resumed:completed"], "receiver": {"effect_rows": 1, "dispatch_attempts": 1}, "agree": true}
PASS C_crash_after_prepare -> {"results": ["prepared_dispatched_once"], "receiver": {"effect_rows": 1, "dispatch_attempts": 1}, "agree": true}
PASS D_crash_before_dispatch_call -> {"results": ["absent_redispatch_idempotent"], "receiver": {"effect_rows": 1, "dispatch_attempts": 1}, "agree": true}
PASS E_crash_after_dispatch_readback_present -> {"results": ["reconciled_present_no_redispatch"], "receiver": {"effect_rows": 1, "dispatch_attempts": 1}, "agree": true}
PASS F_crash_after_dispatch_readback_unavailable -> {"results": ["waiting_owner_decision", "owner_confirmed_no_redispatch"], "receiver": {"effect_rows": 1, "dispatch_attempts": 1}, "agree": true}
PASS G_readback_unavailable_owner_retry -> {"results": ["waiting_owner_decision", "owner_retry_idempotent"], "receiver": {"effect_rows": 1, "dispatch_attempts": 2}, "agree": true}

All 7 scenarios passed. Results written to .../observed-results.json
```

What each scenario demonstrated:

| Scenario | Crash point | Observed behavior |
|---|---|---|
| A | inside the analyze checkpoint transaction, before commit | transaction rolled back; after restart `task.created` was the only persisted event, analyze ran again, one effect row, events replay contiguous, state projection equals task state |
| B | immediately after checkpoint commit | checkpoint survived; analyze was not repeated; one effect row |
| C | after journal `prepared` committed, before dispatch | recovery read back "absent" and dispatched exactly once |
| D | after journal `dispatched`, before the remote call | read-back absent; retried under the same idempotency key; receiver applied once |
| E | remote effect succeeded, process died before local confirmation; read-back available | recovery found the effect present, marked reconciled/confirmed, **zero** new dispatch attempt |
| F | same crash, read-back unavailable | task entered `reconciling` / `uncertain`, no automatic retry; owner `confirm` completed the task without redispatch; effect count stayed 1 |
| G | same crash, owner explicitly chose `retry` | exactly one idempotent redispatch; receiver deduplicated by idempotency key; effect row count stayed 1 |

## Verdict: VALIDATED (fixture scope)

### What worked
- State change + event row commit atomically; a hard kill before commit left neither, a kill after commit left both, and the event stream stayed contiguous.
- Journal-first dispatch with read-back reconciliation prevented duplicate external effects across all crash windows; receiver accepted duplicate idempotency keys without incrementing the effect count.
- Unknown outcomes stayed blocked with zero automatic retries and required an explicit owner decision.

### What didn't / limits
- The receiver is a local SQLite stand-in; real external APIs may lack read-back or idempotency, which is why the `uncertain`/owner path exists.
- The prototype records `dispatch_attempts`; a real HTTP retry could be ambiguous at the network layer, so real adapters still need receipt/idempotency evidence.
- No provider/model call happens here; recovery of model exchanges (session/handover) is covered conceptually in 1c/ADR 0004, not exercised.

### Recommendation for the real build
- Implement the journal states and recovery rules from `docs/discovery/2-prototype-contracts.md` in the Rust runtime with the same atomic transaction pattern.
- Persist `prepared` before dispatch, use a stable idempotency key, and make read-back/reconciliation mandatory for effectful tools before any retry.
- Treat `uncertain` as a first-class waiting state with visible reason `uncertainEffect`; expose owner confirm/retry with separate authorization and audit.
