# WP05 · Records 02

[Previous](records-01.md) · [Index](../../WP05-orchestrator.md) · [Next](records-03.md)

## Implemented slice — historical ETA from completed work

- **Status:** accepted under the standing owner approval; fixture evidence only. Independent review found no blocker; its important finding (value shown for a delayed retry) is fixed with a test and was not re-reviewed. [CI 52150465233](https://github.com/Andre1Becker/ImpKeeper/actions/runs/52150465233) on `962178d` passed. [ADR 0184](../../../adr/0184-wp05-historical-eta.md), ETA contract 2, orchestrator contract 48, schema 41 unchanged.
- **Objective:** Round 18 Q252 at task scope.
- **Non-goals:** attempt or slot history, Goal ETA (Q253), activity-office inspector, UI behaviour, live calls.
- **Allowed files:** storage ETA code, contract constants and literals, ETA tests and golden fixture, ETA and orchestrator contracts, ADR 0184, this brief, its evidence and the roadmap row.
- **Budget:** at most 2 agent-hours, €0; temporary databases only.
- **Acceptance tests:** five samples against four; waits excluded; failed, cancelled and paused excluded; project and template isolation; bound priority; exhausted estimate unknown; skewed or pruned timeline dropped; Rust payload accepted by the UI rules.
- [Evidence](evidence-38.md#implemented-slice--historical-eta-from-completed-work-fixture-backed)

## Accepted slice — ETA in the Activity office inspector

- **Status:** accepted under the standing owner approval; fixture evidence only; no independent review (read-only presentation).
- **Objective:** Round 18 Q248, the office inspector as the remaining desktop/web ETA surface.
- **Non-goals:** Goal ETA, attempt or slot history, ETA on desk cards or speech bubbles, live binding, schema or contract version change.
- **Allowed files:** design-system ETA, Office view and shell, their tests, ETA contract, this brief and the roadmap row.
- **Budget:** at most 1 agent-hour, €0.
- **Evidence:** format, lint and typecheck passed; vitest 523 passed; Playwright 112 passed. `d30874d` also picked up unfinished settings-dialog work of a parallel session (a directory-wide `git add`), so its [CI run 52153798834](https://github.com/Andre1Becker/ImpKeeper/actions/runs/52153798834) failed; `714b815` completes that work and [CI run 52154611557](https://github.com/Andre1Becker/ImpKeeper/actions/runs/52154611557), which contains both, passed all four jobs. The fixtures record no slot-scope value, so the slot line with a value is covered by a unit test only.

## Investigation slice — failover target quota wait

- **Status:** Fixture coverage accepted under the standing owner approval. Production change not justified; the historical finding remains open. Independent review fixes applied. [Implementation CI 51904773231](https://github.com/Andre1Becker/ImpKeeper/actions/runs/51904773231) on `d5064ad` passed checks, UI, commit policy and desktop.
- **Proposal:** Reproduce [WP15 finding 2](../WP15/evidence-02.md#mvp-live-evidence-preparation-result-fixture-backed-2026-12-25) first. If a target quota response creates an invalid third attempt, prefer a fenced manual wait with the existing handover, checkpoint and confirmed effect intact. Keep [ADR 0159](../../../adr/0159-wp05-quota-wake-retry.md), the [runner's one-switch contract](../../../contracts/runner-failover-contracts.md#runner-quota-failure-failover), and current dispatch-time authorization. Do not change general retry/restart or rate-limit semantics.
- **Scope and budget:** Runner used by `impkeeper run`/`serve`, CLI loopback fixtures, this brief and any directly affected runner contract. Local Rust/Git, disposable SQLite and loopback TLS only; 20 minutes, zero provider spend. No credential changes, WP15 edits, remote writes or merge.
- **Result:** The initial fixture was already green on `b573803`: the adapter ignores `Retry-After` for quota exhaustion, so the existing wait is manual. An authoritative `X-RateLimit-Reset-At` creates an automatic wait instead; the extended fixture verifies idle before the deadline, then forces the persisted time due and verifies `waiting_due`. Both the explicit and automatic resume preserve attempt 2 and its handover. The initial execution makes two A requests and one B request and keeps a single confirmed read, its checkpoint and no active lease while waiting. After restart, continued billing authorization allows exactly one B continuation request; withdrawn authorization blocks it with zero dispatches. Neither path adds an attempt, handover, decision or confirmed effect.
- **Local gates:** `cargo fmt --all --check` and `git diff --check` exited 0. `cargo test --locked -p impkeeper-cli --test provider_route_failover` passed 25, `cargo test --locked -p impkeeper-orchestrator --test runner_failover` passed 33, and `cargo test --locked -p impkeeper-core --test docs_links` passed 1; each exited 0.
- **Independent review fixes:** After wake, the fixture reopens the store and checks the same single handover, attempt 2's binding to it, and persisted `completed` or `blocked` status according to billing authorization. Each matrix case stops and joins both TLS fixtures without consuming the unused reply on revocation. After these fixes, the focused CLI target passed 25 tests (exit 0); format and diff checks also exited 0.
- **Disposition:** Keep the fixture as regression coverage. No runner behavior or contract change. The wait/requeue paths keep the current attempt and the existing one-switch guard prevents another failover once a handover exists; the reported third attempt and `resume_binding_mismatch` did not occur. Leave the live-path finding open for review or a concrete reproduction; no live evidence or package/gate closure claimed.
