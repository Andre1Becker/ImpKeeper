# ADR 0102 — Production HTTPS route configuration for the WP05 runner

- Status: accepted under standing owner approval; local and remote evidence recorded in the [WP05 brief](../packages/WP05-orchestrator.md).
- Scope: [runner contract version 11](../contracts/runner-contracts.md#production-https-route-version-11); no new production dependency, event type or storage migration.

## Context

The runner can complete the approved report flow over brokered HTTPS on literal `127.0.0.1` (ADR 0101), but a production provider endpoint is a DNS hostname (optionally with a port and path prefix), and the quota-failure failover path only accepts plain loopback routes. The MVP demonstration needs provider A and provider B reachable over HTTPS with host-configured routes and credentials.

## Decision

Add `RunnerProviderAuth::BrokerHttps`, combining the existing WP02 broker, WP03 consent gate and a host-supplied `LiveHttpsTransport` with a validated configured `https://` route endpoint. Production endpoints accept a DNS hostname or IP literal, an optional nonzero port (default 443) and an optional path prefix, with the existing length and character bounds; userinfo, query, fragment, backslash, whitespace and control characters stay refused. When `BrokerHttps` is selected, `RunnerFailover` route entries may use the same production HTTPS rule and the selected handover route resolves its base URL, model, account id and credential ref over the same transport. `LoopbackFixture` and `Broker` keep the plain loopback HTTP rule, and `BrokerLoopbackTls` keeps its literal `127.0.0.1` rule and failover refusal.

The host supplies and owns the trusted transport (native roots for production trust, explicit roots for fixtures) rather than the runner performing a native trust lookup. The public CLI stays on `LoopbackFixture` with no production route flag, so no endpoint, credential or spending authority is added to a default invocation.

## Consequences

The runner and service can be configured for real HTTPS providers and HTTPS failover without a provider account in tests: fixture TLS servers on `localhost` exercise the same endpoint, certificate and streaming path. This is not live provider evidence; operator route configuration, per-call budget admission, CLI broker/vault flags and the owner-executed demonstration remain follow-ups.
