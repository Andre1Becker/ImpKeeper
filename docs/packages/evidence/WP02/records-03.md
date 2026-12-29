# WP02 · Records 03

[Previous](records-02.md) · [Index](../../WP02-security-vault.md)

## Proposed slice — data classes and provider disclosure profiles (beta B1)

Recorded under the standing owner approval for beta B1. Decision: [Round 22](../../../round-22-decisions.md) Q278; design: [ADR 0195](../../../adr/0195-wp02-data-class-disclosure-gate.md). The capability registry side belongs to [WP03](../../WP03-provider-adapters.md).

### Gap analysis (master `bfea536`)

| Item of the row | Today | Gap |
|---|---|---|
| Classify inputs; unknown is `confidential` | Only the stored project value, fixed by `migrations/0042_project_registry.sql:19` and `crates/impkeeper-storage/src/registry.rs:340`; no call carries a class (`crates/impkeeper-providers/src/client.rs:26-36`) | Class type, default and a class on every call |
| Disclosure profile per route | `migrations/0003_provider_catalog.sql` has catalog, consent, account routes and project constraints, no terms | Storage, validation, audited write |
| Check before every call | `enforce_project_and_consent` (`crates/impkeeper-providers/src/client.rs:225-252`) is the one place both `ProviderClient` (`client.rs:370`) and `DecisionClient` (`decision.rs:447`) pass before any request | Add the class × profile check there |
| Primary and resume | `crates/impkeeper-orchestrator/src/runner.rs:2258` and `:2697` through `provider_client` (`runner.rs:1203`) | Covered by the client gate; a refusal today would end the task `failed` (`runner.rs:3575`), so it must block instead |
| Fallback | `finish_failover` (`runner.rs:3027`) selects a target without knowing its terms; its turns run through `runner.rs:2697` | Exclude the target at selection, and gate the call |
| Chat reply | `crates/impkeeper-orchestrator/src/chat.rs:1038` | Covered by the client gate; pass the project class |
| Tool model calls | None: tools never call a model (`runner.rs:1416` sends no tools; MCP `call_tool` in `extensions.rs` is no model call) | None |
| Live smoke | `crates/impkeeper-providers/src/live_smoke.rs:564`, fixed prompt without project data | Class `public` |
| Secrets out of model input | Redaction checks (`runner.rs:811`, `chat.rs:671`) | `secret` class refused at every profile |

### Objective

Refuse, before any request, a model call whose data class the route's recorded terms do not carry; pause the task with a content-free reason naming the class and the profile field.

### Non-goals

Selectable project data classes, a content classifier, live sourcing of provider terms, a profile route or screen in the product API or UI, and per-host binding of a profile.

### Contracts

[Security](../../../contracts/security-contracts.md) (classes and rule), [provider](../../../contracts/provider-contracts.md) (registry table, CLI write, gate). No product API change. Schema version 49.

### Allowed files

`migrations/0049_provider_disclosure.sql`, `crates/impkeeper-{core,security,storage,providers,orchestrator,cli}` (code and tests), the documents above, the [WP03 brief](../../WP03-provider-adapters.md), `docs/roadmap.md`, `docs/packages/README.md` and `docs/adr/`.

### Acceptance checks

Loopback-provider tests with request counts: `confidential` with an unknown profile sends nothing and blocks; an allowing profile proceeds; fallback skips or refuses a mismatched target; a resume after restart sends nothing until a profile exists; `secret` sends nothing at any profile; an unclassified value counts as `confidential`; invalid profile values are refused before the write; reasons and audit rows hold labels only.

### Budget

One implementation session; fixtures only, no live provider calls, no paid services.
