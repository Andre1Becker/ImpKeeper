# ADR 0162 — Product API emergency stop revokes temporary broker grants

- Status: accepted 2026-12-25 under the standing owner approval with local fixture/real-process evidence and passing implementation CI run [51859552204](https://github.com/Andre1Becker/ImpKeeper/actions/runs/51859552204) on `551b4b4` ([result](../packages/evidence/WP02-security-vault-slices.md#accepted-slice--product-api-emergency-stop-revokes-temporary-broker-grants)).
- Decision scope: the emergency-stop activation path of the [product API](../contracts/product-api-contracts.md) (`StorageProductControl`) and its `impkeeper serve` wiring. No migration, event type, route, response key, crate or dependency.

## Context

[WP15 live-path review](../packages/evidence/WP15-integration-release-slices.md) finding 4: `Orchestrator::activate_emergency_stop` commits the durable stop and then revokes every active temporary (one-time or expiring) broker grant ([ADR 0041](0041-wp05-emergency-stop.md)). `POST /api/v1/emergency-stop` does not use that path: `StorageProductControl` only flips the stop state and holds no broker, and `impkeeper serve` wires it without one. Temporary grants in the provider route's grant store therefore stay active after an owner stop and remain usable by an in-flight or peer process sharing the store, or after release.

## Decision

- The revocation rule moves to one place, `Broker::revoke_temporary_grants`: every grant that is not revoked, not consumed and either `one_time` or carries `expires_at` is revoked; persistent grants are untouched; the first listing or revocation failure is returned. The orchestrator path and the product API call the same method, so the two cannot drift.
- `StorageProductControl::with_broker` attaches the broker. `impkeeper serve` passes the very `Arc<Broker>` of the provider route's runner authentication, so there is one grant store and no second open or path derivation. Without `--provider-route` there is no broker and the route behaves as before (stop state only). Read-only instances still have no stop route.
- Order: the durable stop commits first, then the revocation runs while the control lock is still held, so a release through the same instance cannot overtake it.
- Failure: a listing or revocation failure answers `503 {"error":"emergency_stop_grant_revoke_failed"}` (the orchestrator path's fixed label, in the existing error shape), never success. The stop stays active and the refusal is audited as a blocked action with that reason.
- Retry: with a broker attached, `POST /api/v1/emergency-stop` while the stop is already active changes no stop state, runs the revocation again and answers `200` with the unchanged state. Without this, a failed or interrupted revocation could never be repeated, because the second call was refused `409 control_blocked` before it reached the broker. Without a broker the `409 control_blocked` refusal is unchanged.
- The product API contract version moves from 14 to 15. Routes, request and response keys and authority rules are unchanged, but the new refusal label and the repeat-call answer are wire behaviour, and the live client's error labels are a closed allowlist: a client without the label would report the `503` as an unexpected response and hide that the stop is active. The UI mirror therefore moves with it (interface contract 39: version constant, one error label and its text, regenerated golden fixture). This extends the slice's allowed paths, which first excluded `ui/`; the proposal had kept the version at 14 and independent review rejected that.
- Repeat activation never answers with an inactive state: if another writer releases the stop between the refused activation and the state read, activation runs again, and losing that race twice answers `409 control_blocked`.
- A poisoned grant-store, broker grant-state or audit lock is an error (`503` on this route), not a second panic that would also poison the control lock held during the revocation.

## Consequences

- A provider request that already passed its grant check when the stop committed can still finish; every later request reloads the grant view from the store and is refused. One-time consumption stays atomic with revocation in the store.
- A repeated activation revokes every temporary grant present at that moment, including one added during the active stop.
- After a `503` the owner has to repeat the activation before releasing. Release did not check or repeat the revocation; [ADR 0166](0166-wp02-emergency-release-grant-check.md) adds that check.
- A revocation failure on one grant stops the loop, leaving later temporary grants active until a successful retry.
- The broker keeps its existing audit-before-write rule, so a failed durable write leaves a `grant_revoked` audit row for a grant that is still active; the `emergency_stop_grant_revoke_failed` blocked-action row marks that attempt.

## Rejected alternatives

- Calling `Orchestrator::activate_emergency_stop` from the product API: the security crate cannot depend on the orchestrator, and a second orchestrator instance in the HTTP layer would add a second writer for one state change.
- Opening a second `GrantStore` in the control bridge from the route file: a second path derivation that could diverge from the store the provider route reads.
- Mapping the failure to `source_unavailable`: the owner could not tell from the answer or the audit row that the stop is active and only the revocation is missing.
- Keeping `409` on the repeat call while revoking in the background of the refusal: it reports a failure for an action that did its work.
