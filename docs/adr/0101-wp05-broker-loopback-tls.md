# ADR 0101 — Brokered loopback HTTPS for the WP05 runner

- Status: accepted under standing owner approval; local and remote evidence recorded in the [WP05 brief](../packages/WP05-orchestrator.md).
- Scope: [runner contract version 10](../contracts/runner-contracts.md#brokered-loopback-https-version-10); no new production dependency, event type or storage migration.

## Context

The existing brokered runner exercises consent and scoped credentials through a fixture HTTP transport. WP03 already verifies peer identity and streams responses over HTTPS. Composing those two paths is testable without granting the runner authority to call a provider account or spend money.

## Decision

Add `RunnerProviderAuth::BrokerLoopbackTls`, combining the existing WP02 broker and WP03 consent gate with an explicitly constructed `LiveHttpsTransport`. Accept only `https://127.0.0.1` with an explicit nonzero port. Refuse failover in this mode rather than allowing a downgrade to a plain HTTP route. Keep the existing HTTP modes and both CLI defaults unchanged. Use the existing transport's verification, redirect and proxy behavior; do not add TLS settings to the CLI or extend the set of production provider endpoints.

A transport trait injection would make the runner's wire and certificate guarantees dependent on a caller's implementation. A generic production endpoint would need operator-supplied route and spending authorization, and accountable usage settlement. Neither is needed to exercise the exact TLS path in this slice.

## Consequences

The service can complete its approved report flow over real TLS locally, without a provider account. A TLS fixture is not live provider evidence or product API TLS/LAN exposure. Production endpoints, per-call budget admission, operator-provisioned credentials, TLS-capable failover and the owner-executed demonstration remain follow-ups.
