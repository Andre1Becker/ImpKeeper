# ADR 0166 — Emergency-stop release repeats the grant revocation

- Status: accepted 2026-12-26 under the standing owner approval with local fixture evidence, independent review and implementation CI run [51938820353](https://github.com/Andre1Becker/ImpKeeper/actions/runs/51938820353) on `2bf55a4`.
- Decision scope: the release path of the [product API](../contracts/product-api-contracts.md) (`StorageProductControl`). No migration, route, response key, error label, event type or dependency.

## Context

[ADR 0162](0162-wp02-emergency-stop-broker-grants.md) made activation revoke temporary broker grants and answer `503 emergency_stop_grant_revoke_failed` if that fails, with the stop kept active. Release did not look at the grants, so an owner could release after a failed activation and the temporary grants became usable again.

## Decision

- With a broker attached, a release request for the active stop with the current `expected_version` first applies the activation rule under the control lock to every grant except those with `activated_at < created_at <= now` (`Broker::revoke_temporary_grants_for_release`).
- A listing or revocation failure answers the existing `503` label, releases nothing and is audited as a blocked action.
- Grants declared as issued after the activation and not in the future are not touched, the same boundary as the approval watermark ([ADR 0160](0160-wp05-emergency-stop-watermark-approval-gate.md)). `created_at` is operator-supplied and not validated, so the exemption trusts it: a wrong date between the activation and now is spared.
- A request that storage refuses (no active stop, stale version) changes no grant.
- The product API contract version stays 16: request, response and label sets are unchanged, and the live client already accepts this label on any route.

## Consequences

- A release can now be blocked by a broken grant store until the store works again.
- The revocation runs before the selection is validated, so a release refused for its selection has still revoked the pre-stop temporary grants. They were due for revocation anyway.
- A revocation failure on one grant stops the loop, as on activation.
- Trusted-host follow-up (orchestrator contract 41): `Orchestrator::release_emergency_stop` now takes an explicit `Option<&Broker>` and repeats the same grant check with the supplied broker. It returns `emergency_stop_grant_revoke_failed` to the host without an HTTP blocked-action audit entry. See the [WP02 slice evidence](../packages/evidence/WP02-security-vault-slices.md#slice--trusted-host-emergency-stop-release-grant-check).
- Open: a host can still omit or bind the wrong grant store. The trusted-host caller is responsible for supplying the deployment's broker and using `None` only when there is no broker. Direct calls to the lower-level `Database::release_emergency_stop`, including through `Orchestrator::database_mut`, do not check grants. The Product API still skips the check if `serve` starts without `--provider-route`, and another route may address another store.
- Open: the grant store and the state database are not updated atomically together. A grant added by another process during a release may escape the check. The Product API also retains the race in which a request names a future version that becomes active before the storage write; the trusted-host path refuses a mismatched version before making any grant changes or attempting a release.

## Rejected alternatives

- Storing a "revocation complete" flag: needs a migration and can disagree with the grant store.
- Revoking every temporary grant at release, as a repeated activation does: it would remove authority issued after the stop.
