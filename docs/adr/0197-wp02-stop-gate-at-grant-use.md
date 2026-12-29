# ADR 0197 — The broker applies the latest emergency stop before it uses a grant

- Status: accepted 2026-12-29 under the standing owner approval with local fixture evidence and passing implementation CI run [52520581569](https://github.com/Andre1Becker/ImpKeeper/actions/runs/52520581569) on `316d8df` ([result](../packages/evidence/WP02/records-04.md#slice--bind-the-emergency-stop-to-the-grant-store-in-use-beta-b2))
- Decision scope: WP02/WP05 beta B2; the broker of `impkeeper run` and `impkeeper serve`. No migration, route, label, event type, contract version or dependency.

## Context

[ADR 0162](0162-wp02-emergency-stop-broker-grants.md) and [ADR 0166](0166-wp02-emergency-release-grant-check.md) revoke temporary grants when the stop is activated or released through a caller that holds the broker. A caller without it, or with another grant store, leaves the grants as they were, and ADR 0166 recorded this as open. After such a release a temporary grant from before the stop was usable again.

## Decision

- `Broker::with_stop_watermark` takes a source for the latest activation time. Before each grant selection the broker applies the release rule of ADR 0166 (`revoke_temporary_grants_for_release`) to its own store: unused temporary grants are revoked unless `activated_at < created_at <= now`.
- `run` and `serve` with `--provider-route` read that time from the state database (`--db`) over a new read-only connection on each use.
- A source or revocation failure refuses the use, so no provider request is sent.
- Activation and release revocation stay unchanged. They revoke at once; this rule covers what they could not reach.

## Consequences

- A temporary grant added after a stop needs a `created_at` later than the activation. An older or future date gets it revoked at first use.
- Persistent grants stay usable, as in ADR 0041.
- The grant rows of a store that no broker has used since the stop still read as not revoked.
- A request past its grant check when the stop commits can still reach the provider.
- The watermark is per state database: `run --db <other>` on the same grant store does not see the stop.

## Rejected alternatives

- Revoking once at service start: a running service would miss a stop and release made by another process.
- Refusing stop or release on instances without a broker: the stop must stay available everywhere.
- Storing grant store paths in the state database: needs a migration and still misses a store that is offline at stop time.
