# ADR 0162 — Product API emergency stop revokes temporary broker grants

- Status: proposed 2026-12-25 under the standing owner approval.
- Decision scope: the emergency-stop activation path of the [product API](../contracts/product-api-contracts.md) (`StorageProductControl`) and its `impkeeper serve` wiring. No migration, event type, route, response key, crate or dependency.

## Context

[WP15 live-path review](../packages/evidence/WP15-integration-release-slices.md) finding 4: `Orchestrator::activate_emergency_stop` commits the durable stop and then revokes every active temporary (one-time or expiring) broker grant ([ADR 0041](0041-wp05-emergency-stop.md)). `POST /api/v1/emergency-stop` does not use that path: `StorageProductControl` only flips the stop state and holds no broker, and `impkeeper serve` wires it without one. Temporary grants in the provider route's grant store therefore stay active after an owner stop and remain usable by an in-flight or peer process sharing the store, or after release.

## Decision

- The revocation rule moves to one place, `Broker::revoke_temporary_grants`: every grant that is not revoked, not consumed and either `one_time` or carries `expires_at` is revoked; persistent grants are untouched; the first listing or revocation failure is returned. The orchestrator path and the product API call the same method, so the two cannot drift.
- `StorageProductControl::with_broker` attaches the broker. `impkeeper serve` passes the very `Arc<Broker>` of the provider route's runner authentication, so there is one grant store and no second open or path derivation. Without `--provider-route` there is no broker and the route behaves as before (stop state only). Read-only instances still have no stop route.
- Order: the durable stop commits first, then the revocation runs while the control lock is still held, so a release through the same instance cannot overtake it.
- Failure: a listing or revocation failure answers `503 {"error":"emergency_stop_grant_revoke_failed"}` (the orchestrator path's fixed label, in the existing error shape), never success. The stop stays active and the refusal is audited as a blocked action with that reason.
- Retry: with a broker attached, `POST /api/v1/emergency-stop` while the stop is already active changes no stop state, runs the revocation again and answers `200` with the unchanged state. Without this, a failed or interrupted revocation could never be repeated, because the second call was refused `409 control_blocked` before it reached the broker. Without a broker the `409 control_blocked` refusal is unchanged.
- The product API contract version stays 14. Route, request, response keys and authority rules are unchanged; the change is the activation side effect, one refusal label and the repeat-call answer on broker-backed instances. A version bump would also require regenerating the UI golden fixture and changing the UI version constant, which this slice does not own.

## Consequences

- A provider request that already passed its grant check when the stop committed can still finish; every later request reloads the grant view from the store and is refused. One-time consumption stays atomic with revocation in the store.
- A repeated activation revokes every temporary grant present at that moment, including one added during the active stop.
- After a `503` the owner has to repeat the activation before releasing. Release does not check or repeat the revocation; that stays open.
- A revocation failure on one grant stops the loop, leaving later temporary grants active until a successful retry.

## Rejected alternatives

- Calling `Orchestrator::activate_emergency_stop` from the product API: the security crate cannot depend on the orchestrator, and a second orchestrator instance in the HTTP layer would add a second writer for one state change.
- Opening a second `GrantStore` in the control bridge from the route file: a second path derivation that could diverge from the store the provider route reads.
- Mapping the failure to `source_unavailable`: the owner could not tell from the answer or the audit row that the stop is active and only the revocation is missing.
- Keeping `409` on the repeat call while revoking in the background of the refusal: it reports a failure for an action that did its work.
