# WP05 · Evidence 03

[Previous](evidence-02.md) · [Index](../WP05-orchestrator-slices.md) · [Next](evidence-04.md)

## Accepted slice — agent arbitration (fixture-backed)

- **Status:** Accepted under the standing owner approval; fixture-backed only. The independent review's findings are fixed in the implementation commit with tests; the fixes were not re-reviewed.
- **Proposal:** Second sentence of Round 22 Q277 ([ADR 0180](../../../adr/0180-wp05-agent-arbitration.md)). Durable non-write result candidates, deterministic conflict detection and explicit selection (evidence, independent review, owner) in the orchestrator and storage libraries; orchestrator contract 44, schema 39.
- **Non-goals:** UI, product API routes, runner integration, semantic conflict detection, live providers.
- **Allowed files and tools:** `impkeeper-storage`, `impkeeper-orchestrator`, `impkeeper-core` version constants, `migrations/`, version literals in tests and fixtures, WP05 docs; local Rust/Git, disposable SQLite.
- **Budget:** at most 4 agent-hours, EUR 0.

| Acceptance check | Fixture evidence in `tests/result_arbitration.rs` |
|---|---|
| Two conflicting results block dependent completion until resolved | claim, completion, impact admission and fork refused; claim succeeds after selection |
| Candidate limit never drops a rival silently | a differing 17th result opens an owner-only conflict |
| A majority alone never resolves | 3:1 claims stay open under evidence selection |
| Evidence-backed selection | a single `check` candidate beats a claim majority; ties and shared receipts refused |
| Independent review | producer, reused receipt, same-slot receipt and weaker-evidence selections refused |
| Owner decision | missing or mismatched approval refused; exact approval resolves |
| Replay and stale rejection | stale version, stale candidate count and second decision refused; selection refused under emergency stop and for a terminal task |
| Restart, isolation, redaction | conflict and decision survive reopen; recovery blocks; foreign project and secret-like values refused |

- **Result:** Implemented in `5564471` ([ADR 0180](../../../adr/0180-wp05-agent-arbitration.md); orchestrator contract 44, schema 39). Review fixes: a differing result beyond the 16-candidate limit opens an owner-only conflict; independence is judged on delegation slots; candidate receipts must belong to the current attempt; the owner approval binds the result digest and its approver is recorded; a task with an open conflict cannot be forked.
- **Local gates:** `cargo test --locked --workspace --no-fail-fast` passed 1679, failed 0. Clippy with `-D warnings`, the format check and `git diff --check` exited 0.
- **Remote CI:** [run 52105920733](https://github.com/Andre1Becker/ImpKeeper/actions/runs/52105920733) on `5564471` passed checks, commit policy, UI and desktop.
- **Open:** no runner integration, product API or UI; a conflict opened mid-run does not stop runner dispatches that bypass impact admission; subjects, IDs, evidence classes, digest-to-receipt match and real worker independence are trusted-host facts; WP05 closure and Gate C.

## Accepted slice — recorded execution replay view (fixture-backed)

- **Status:** Accepted under the standing owner approval; fixture-backed only. Read-only addition, no independent review.
- **Proposal:** a read-only view of one task's recorded run (Q275) as `impkeeper replay-view` ([contract](../../../contracts/orchestrator-contracts.md#recorded-execution-replay-view)). Non-goals: product API, UI, undo, re-execution. No schema or contract-version change.
- **Scope and budget:** `impkeeper-storage`, `impkeeper-cli`, contract and this brief; at most 2 agent-hours, EUR 0.
- **Acceptance:** `replay_view` storage tests (read-only connection, a dispatched effect stays unresolved, identical repeated reads, foreign project refused, event paging and retention floor) and the CLI test (no database is created for a missing path) passed 2 and 1; clippy with `-D warnings` and format clean.
- **Remote CI:** [run 52125096445](https://github.com/Andre1Becker/ImpKeeper/actions/runs/52125096445) on `ac29f52` passed all four jobs.
- **Open:** Q275 reversible operations; WP05 closure and Gate C.

## Accepted slice — checkpoint fork (fixture-backed)

- **Status:** Accepted under the standing owner approval; fixture-backed only, no live provider call. The independent review's blocking finding (a conflict promotion could be repeated inside a fork family) is fixed in the implementation commit with a regression test; the fix was not re-reviewed.
- **Proposal:** Fork a task from a recorded checkpoint into a new task with a new ID, its own worktree reference and a link to the origin (Q275, [ADR 0179](../../../adr/0179-wp05-checkpoint-fork.md)): an orchestrator operation and a headless `fork-task` command. Non-goals: Git worktree allocation, product API or UI, replay view, undo.
- **Scope and budget:** migration `0038`, `impkeeper-core` versions, `impkeeper-storage`, `impkeeper-orchestrator`, `impkeeper-cli`, contracts and this brief. Fixture and loopback only; at most 4 agent-hours, EUR 0.

| Acceptance | Check (fixtures) |
|---|---|
| Happy path | queued fork with origin link and checkpoint copy; origin unchanged |
| Confirmed effect | runner completes the fork without a second dispatch, also after reopening |
| Uncertain effect | refused `fork_effect_uncertain`; allowed after reconciliation |
| Foreign project, unknown checkpoint, emergency stop | refused without writes |
| Duplicate request | same request returns the fork; changed request refused |
| Atomicity and migration | late failure leaves no task; schema 37 upgrades to 38 |

- **Result:** Implemented in `aec694a` ([ADR 0179](../../../adr/0179-wp05-checkpoint-fork.md); orchestrator contract 43, runner contract 38, schema 38).
- **Local gates:** `cargo test --locked --workspace --no-fail-fast` passed 1669 and failed 1 (`live_remote_client_fails_closed_when_the_enrollment_token_is_refused` in `impkeeper-cli` `live_evidence_remote`, untouched by this slice); that target alone then passed 5 of 5. Clippy with `-D warnings` and the format check exited 0.
- **Remote CI:** [run 52095510565](https://github.com/Andre1Becker/ImpKeeper/actions/runs/52095510565) on `aec694a` passed checks, UI and desktop. Commit policy failed because the commit subject is not a Conventional Commit; the pushed history was not rewritten.
- **Open:** no Git worktree is created; a fork run through `impkeeper serve` is untested; the recorded-execution replay view and reversible operations of Q275 are not part of this slice; WP05 closure and Gate C.

## Accepted slice — automatic impact-budget admission (fixture-backed)

- **Status:** Accepted under the standing owner approval; fixture-backed only, no live provider call. Independent review verdict: approve. [Implementation CI 52086182641](https://github.com/Andre1Becker/ImpKeeper/actions/runs/52086182641) on `06a805d` passed desktop, commit policy, UI and checks.
- **Proposal:** When the host policy configures an impact budget, the runner and service tool path admits `read_test_report` before dispatch ([ADR 0178](../../../adr/0178-wp05-automatic-impact-admission.md)). Non-goals: budget UI or product API, other dispatch paths, fork.
- **Scope and budget:** `impkeeper-orchestrator`, one read method in `impkeeper-storage`, the runner and orchestrator contracts and this brief. Fixture and loopback only; at most 4 agent-hours, EUR 0.

| Acceptance | Check (runner and service fixtures) |
|---|---|
| Within budget | admitted and completed, one ledger target |
| Over budget | `waiting` / `budget`, zero dispatch and provider turns |
| Approval and resume | exactly one dispatch, also after reopening the store |
| No budget | unchanged outcome, empty ledger |

- **Result:** Implemented in `62a60d4` as designed in [ADR 0178](../../../adr/0178-wp05-automatic-impact-admission.md) (orchestrator contract 42, runner contract 37, schema 37 unchanged). [CI 52084490339](https://github.com/Andre1Becker/ImpKeeper/actions/runs/52084490339) on it failed on stale contract-version literals in tests; `06a805d` corrected them and the local workspace tests then exited 0.
- **Carried forward:** budget configuration and state in CLI, API or UI; changed-file and external-effect declarations by a dispatching tool; the same-second emergency-stop edge ([runner execution contract](../../../contracts/runner-execution-contracts.md#impact-budget-admission)); WP05 closure and Gate C.
