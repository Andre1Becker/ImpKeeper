# ADR 0096 — WP02 broker provider credential and WP03 consent gate for the runner route

- Status: accepted under the standing owner approval; independently reviewed, locally verified and CI [50913513939](https://github.com/Andre1Becker/SynapBench/actions/runs/50913513939) passed on `212b415`
- Decision scope: the WP05 headless runner provider boundary (`RunnerProviderAuth` in `crates/synapbench-orchestrator/src/runner.rs`), `provider_auth` forwarding in `synapbench_orchestrator::service`, the loopback defaults in `synapbench-cli` `run`/`serve` and the broker-mode fixture tests; [runner contract](../contracts/runner-contracts.md) version 7 (`RUNNER_CONTRACT_VERSION = 7`); orchestrator contract 37, product API wire version 1, provider contract 3 and schema 32 unchanged

## Context

The headless runner and the service loop built every provider turn with a hard-wired `StaticCredentialSource("loopback-fixture-only")` and the fixed `LoopbackFixtureGate`, so no WP02 vault secret, broker grant, audit entry or WP03 consent decision stood between the runner and the loopback fixture route. MVP task list item 2 names the gap as wiring the real provider boundary (WP02 policy, approvals, broker, vault and WP03 adapters/consent) into the runner; the WP02 `Broker` with `BrokerCredentialSource`, `Vault::credential_state` and the WP03 `CapabilityRegistry` implementing `ProviderRuntimeGate` already exist and are exercised by their own fixtures.

## Decision

- Add `RunnerProviderAuth` to `synapbench_orchestrator::runner` with two variants: `LoopbackFixture` (today's synthetic credential and fixed loopback gate, unchanged) and `Broker { broker: Arc<Broker>, gate: Arc<dyn ProviderRuntimeGate>, account_id: String, credential_ref: String }`. `RunnerRequest` and `ServeRequest` each gain one `provider_auth` field; the service loop forwards it unchanged to every tick's runner invocation. Broker-mode `account_id` and `credential_ref` are runner tokens (`[A-Za-z0-9_-]`, 1..=64 bytes) and fail with the fixed validation label `provider_auth` before any task creation, claim, provider call or write.
- In broker mode the provider client keeps the loopback `FixtureHttpTransport` and the `openai_compatible` adapter, uses `BrokerCredentialSource` and the supplied gate instead of the fixture gate, and builds the `CallContext` with the configured `account_id`, `credential_ref` and the unchanged runner agent, tool and operation tokens. The runner neither creates, changes nor defaults a model consent decision; the existing `enforce_project_and_consent` path applies the gate's project constraints unchanged.
- Broker-mode resolution order per provider turn is the existing client and broker order: the client's consent and project-constraint checks run first (a missing or disabled consent decision fails `consent_required` before any HTTP request, even with a locked vault or a missing grant; the gate's project constraints apply unchanged); then the broker credential source enforces the known project credential (`credential_unavailable`), matching grants (`credential_denied` on denied, expired, consumed, revoked or mismatched grants), the unlocked vault (a locked vault returns `WaitingForCredential`, mapped to the existing credential wait `waiting`/`credential`/`ResumePolicy::Manual` through the same `AuthExpired` mapping, with no HTTP request) and output redaction (`credential_denied`). Grant scope, expiry, one-time consumption, target matching and output redaction stay enforced by the broker per request.
- `provider_turns` counts every provider turn the runner attempted, including turns refused before the HTTP request. A credential wait before dispatch leaves no journal row; a wait reached after a confirmed read keeps the confirmed row. No new outcome label is added.
- `synapbench run` and `synapbench serve` keep `LoopbackFixture` and report `contract_version = 7`; no CLI flag exists for the broker boundary in this slice.

## Consequences

- A runner task can now resolve its provider credential from the unlocked vault under a broker grant and be gated by the real WP03 consent registry, while the loopback fixture route and its labels, recovery and journal semantics are unchanged.
- The vault secret is only exposed inside the broker request-builder closure; the fixture tests prove the secret reaches the provider request authorization header and never the outcome JSON, task events, checkpoints, journal payload, SQLite/WAL bytes or audit log.
- Bumping `RUNNER_CONTRACT_VERSION` to 7 changes the reported contract version of the runner outcome, tick, summary and product-API ready objects.
- Broker grants remain process-local (`Broker::store_grant` keeps them in memory), so the CLI cannot yet issue or load a grant; CLI flags and a durable grant store are carried forward.

## Alternatives rejected

- Add CLI vault and broker flags in the same slice: the broker has no durable grant store, so a CLI process could not load an operator-issued grant without a new schema and grant command.
- Swap the transport to the live HTTPS transport in this slice: live network access is outside the fixture-only boundary; the transport stays the loopback fixture HTTP transport and the live route stays carried forward.
- Make the gate optional in broker mode and fall back to `LoopbackFixtureGate`: a missing consent store would then silently authorize the model; the broker boundary requires an explicit `ProviderRuntimeGate`.
- Synthesize a new `credential_locked` outcome label: the existing credential wait already expresses the locked vault without changing the outcome set.

## Follow-ups

`synapbench run`/`serve` broker flags with a vault unlock source and a durable broker grant store, the live HTTPS transport route, consent-store UI, failover switch to provider B, project isolation proof in the live flow, trace/usage report, reproducible demo runbook, WP05 closure, Gate C and live evidence remain open.
