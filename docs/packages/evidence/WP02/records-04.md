# WP02 · Records 04

[Previous](records-03.md) · [Index](../../WP02-security-vault.md)

## Slice — bind the emergency stop to the grant store in use (beta B2)

Status: accepted on 2026-12-29 under the standing owner approval (implementation `316d8df`, CI run [52520581569](https://github.com/Andre1Becker/ImpKeeper/actions/runs/52520581569): commit-policy, checks, ui and desktop passed). Fixture evidence only; live evidence stays B5.

Recorded under the standing owner approval for beta B2. Design: [ADR 0197](../../../adr/0197-wp02-stop-gate-at-grant-use.md). Orchestrator side: [WP05](../../WP05-orchestrator.md) (no orchestrator code change).

### Gap analysis (master `e6c9358`)

Stop and release callers outside tests:

| Path | Reaches the grant store in use? |
|---|---|
| Product API of `serve --provider-route --api-write` (`crates/impkeeper-security/src/product_api.rs:2317-2381`, broker attached at `crates/impkeeper-cli/src/serve.rs:941`) | Yes (ADR 0162, 0166) |
| Product API of `serve --api-write` without `--provider-route` (`serve.rs:941`, no broker) | No |
| Product API of an instance on the same state database with another route file | No, another store |
| `Orchestrator::{activate,release}_emergency_stop` with `Some(broker)` (`crates/impkeeper-orchestrator/src/emergency_stop.rs:42-95`) | Yes |
| The same with `None`, or `Database::{activate,release}_emergency_stop` (`crates/impkeeper-storage/src/emergency_stop.rs:407,515`) | No |
| CLI command | None exists; only `orchestrator-fixture` calls the host API (`orchestrator_fixture.rs:5701`) |

| Item of the row | State before | Evidence | Gap |
|---|---|---|---|
| Stop binds the actual grant store | Partial | The broker checks only the grant row (`crates/impkeeper-security/src/broker.rs:654-670`, `:778-798`), never the stop | After a stop and release on a path marked "No", a temporary grant from before the stop still sends provider requests |
| Revoke during dispatch | Partial | Every use reloads the store (`broker.rs:780-783`); the runner cancels an in-flight call (`crates/impkeeper-orchestrator/src/runner.rs:1316-1343`) and rechecks before each turn (`:2342`, `:2463`, `:2723`); chat does the same (`chat.rs:1030-1037`). The cancel fixtures use no grant (`crates/impkeeper-cli/tests/service_product_api.rs:7425-7431`) | Fixture evidence with a brokered call holding a temporary grant; no dispatch code gap found |
| Restart | Partial | The stop and halt set are durable (`crates/impkeeper-orchestrator/src/lib.rs:905-911`, `:1180-1199`, `service.rs:311-314`) | Brokered restart fixture with request counts |
| No new effect until authorized release | Partial | Release selection, owner resume and the approval watermark exist; grant revocation on release exists only with a broker (`product_api.rs:2366`, `emergency_stop.rs:69`) | The rule at grant use above, plus a non-vacuous brokered refusal fixture |

A request that passed its grant check before the stop committed can still reach the provider; the runner abandons its response (ADR 0168).

### Objective

No provider request uses a temporary grant issued before the latest stop activation, whichever path activated or released the stop, and fixtures show revocation during dispatch, the halt across restart and the authorized release.

### Non-goals

Stop UI, routes or schema changes, a stop command, revoking persistent grants, live provider calls, worker execution and closing WP05 or Gate C.

### Contracts

[Security](../../../contracts/security-contracts.md) (grant store rule) and [orchestrator](../../../contracts/orchestrator-contracts.md) (emergency stop). No version constant, route, response key or label changes.

### Allowed files

`crates/impkeeper-security/src/broker.rs`, `crates/impkeeper-cli/src/{provider_route.rs,serve.rs,run.rs}`, `crates/impkeeper-cli/tests/provider_route.rs`, the documents above, the [WP02 brief](../../WP02-security-vault.md), the [B2 row](../../../work-plan/beta-dispatch.md) and the ADR index.

### Acceptance checks

- Loopback TLS provider with the turns a resumed run needs: a stop during a held call revokes the temporary grant; no further request and no completion, also after restart; after release and owner resume the old grant stays refused and a grant issued after the stop completes the task.
- A stop and release without a broker: the next `run` over the route sends nothing and marks the old temporary grant revoked; a later grant works.
- A failed revocation at use sends nothing.

### Budget

One implementation session (cap 4 agent-hours); fixtures only, no live provider calls, no paid services.

### Result

- The broker applies the release rule to its own store before each grant selection; `run` and `serve` with `--provider-route` give it the activation time of the state database. No orchestrator code change.
- Fixtures: stop during a held call, halt across restart, release and resume (`serve`); brokerless stop and release followed by `run`; failed state read and failed revocation at use (broker unit test).
- Accepted limits:
  - A request past its grant check when the stop commits can still reach the provider (the runner drops the response).
  - A temporary grant added after a stop needs a `created_at` later than the activation and not in the future.
  - Rows of a store that no broker has used since the stop still read as not revoked.
  - The watermark is per state database: `run --db <other>` on the same grant store does not see the stop.
  - `serve` is covered only through the shared `prepare_provider_auth` wiring: no test shows a running `serve` picking up another process's stop, and the `serve` test would pass without the new rule.
  - `now` is read before the stop state and the grant list: a grant created in that window in a later second is permanently revoked as future-dated (only once a stop has been activated; fails closed).
  - The expiry check can use a `now` up to about 5 s old when the state read waits on a busy database.
  - Live evidence stays B5.

### Review and gates

- Independent review: `VERDICT: approve` with five minor findings, all fixed in `316d8df`: fresh clock for the stop watermark (`broker.rs`), per-state-database limit (ADR 0197), the audit reason also covering a failed state read (security contracts), the `--provider-route` qualifier (orchestrator contracts) and the `serve` coverage limit (this record).
- Focused re-review of `2349832..316d8df`: approved; its two non-blocking observations are the last two `now` limits above.
- Local gates: `impkeeper-security --lib broker::` 18 passed; `provider_route` 13; `provider_route_failover` 25; `provider_tool_loop` 9; `conversations` 13; `live_evidence_remote` 5; `live_evidence_controls` 5; `setup_activation` 1; `--bins provider_route` 1; `docs_links` 1. Clippy (security and CLI, all targets, `-D warnings`), format, diff and commit checks clean; `scripts/pre-push.sh --base origin/master` passed (614 s).
