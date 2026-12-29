# WP02 · Records 03

[Previous](records-02.md) · [Index](../../WP02-security-vault.md)

## Slice — data classes and provider disclosure profiles (beta B1)

Status: accepted under the standing owner approval with fixture evidence; [result](#result).

Proposal recorded under the standing owner approval for beta B1. Decision: [Round 22](../../../round-22-decisions.md) Q278; design: [ADR 0195](../../../adr/0195-wp02-data-class-disclosure-gate.md). The capability registry side belongs to [WP03](../../WP03-provider-adapters.md).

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

Loopback-provider tests with request counts: `confidential` with an unknown profile sends nothing and blocks; an allowing profile proceeds; fallback skips or refuses a mismatched target; a resume after restart sends nothing until a profile exists; `secret` sends nothing at any profile; an unclassified value counts as `confidential`; invalid profile values are refused before the write; refusal reasons hold labels only and the `disclose` audit row holds field names only (a refusal writes no audit row).

### Budget

One implementation session; fixtures only, no live provider calls, no paid services.

### Implementation notes

- Allowed files adjusted during implementation (coordinator instruction): test fixtures that configure brokered routes now record a loopback disclosure profile; `scripts/mvp` needed no change. The [live-smoke runbook](../../../runbooks/live-smoke.md) gained the `disclose` step.
- Gated: every `ProviderClient` call (primary, continuation resume, failover handover, chat reply, live smoke as `public`) and `DecisionClient` (fixture use only today); failover selection excludes refused targets.
- The pause is the `blocked` status, and `resume` checks again. A quota wait whose only fallback is refused stays `waiting_for_quota`; the wake applies the same profile check.
- Open: live sourcing of real provider terms (every brokered route blocks project data until then); selectable project data classes; profiles are not bound to the endpoint host; no product API or UI for profiles; `setup` records no profile; `scripts/mvp` live runs need `disclose` first and were not run against real routes.
- Limit against this brief's "audit row recorded without content": a refusal writes no `audit_log` row; the label is on the task event, chat turn or failover exclusion, and only `disclose` is audited.
- Open: `provider-consent list` does not show recorded profiles; the UI has no text for `disclosure_*` labels and shows them raw.
- `disclosure_not_allowed` sits before `quota_exhausted`; `QUOTA_FAILOVER_CONTRACT_VERSION` stays 8 ([contract](../../../contracts/quota-failover-contracts.md) says why).
- Review fixes: reason order (with order test), quota-wake profile check (with wake test), non-vacuous chat test, `DecisionClient` refusal test, documented audit limit.
- `DecisionClient` checks before credential access and has no production caller. `CallContext::fixture` is `public`, so the refusal test sets the default class; a first version that did not reached the server, as the rule allows for `public`.
- Local gates (fixtures, loopback only): `cargo fmt --check` and `cargo clippy --locked --workspace --all-targets -- -D warnings` clean. Full `cargo test --locked --workspace --no-fail-fast`: 148 binaries, 1824 passed, 1 failed (the test-context error above). Reruns after the fix: `disclosure_gate` 4, providers `--lib` 80, security `disclosure` 3, orchestrator `runner_broker`, `runner_failover`, `quota_failover_integration`, `service_loop`, `waiting_wake` 131, CLI `operator_seeding`, `provider_route`, `provider_route_failover`, `setup_cli`, `setup_api` 91, all passed.

### Result

- Implementation commit `8dbcf2e`; [CI run 52469403909](https://github.com/Andre1Becker/ImpKeeper/actions/runs/52469403909): `commit-policy`, `ui`, `desktop` and `checks` all succeeded. No live evidence.
- Pre-push gate on the implementation passed: full workspace 1826 passed, 0 failed; docs links, gitleaks, fmt, clippy `-D warnings` and commit policy (2 commits) clean.
- The first full workspace run had 1824 passed and 1 failed: the `DecisionClient` test used the `public` `CallContext::fixture`. The test now sets the confidential default; no production change.
- Review: the first verdict was block (reason order, quota wake, audit-gap wording, vacuous chat test). All were fixed, the pre-existing `DecisionClient` gate was confirmed with the corrected test, and the focused re-review approved.

### Limits at acceptance

- A refusal writes no `audit_log` row; the label is only on the blocked status event, chat turn reason or failover decision.
- `provider-consent list` does not show recorded profiles, and the UI shows raw `disclosure_*` labels.
- `secret` is tested at the client only; no current call path assigns it.
- Not built: selectable project classes, UI or API for profiles, endpoint-host binding and sourcing of real provider terms.
- Every brokered route blocks project data until `provider-consent disclose` runs; setup records no profile.
- `QUOTA_FAILOVER_CONTRACT_VERSION` stays 8: the label is additive, as the [contract](../../../contracts/quota-failover-contracts.md) states.

### Live provider terms recorded (2026-12-29)

- `provider-consent disclose` recorded the sourced terms in the live route stores. DeepSeek (`deepseek-flash`, `DeepSeek-V4.1-Flash-1214`): region CN, no fixed retention period, `training_use = used` (Open Platform Privacy Policy, effective 2026-11-11, ch. 7) — its route refuses confidential project data with `disclosure_confidential_training_use`. Mistral (`mistral-small-2603@v26.03`, `mistral-small-latest@2026-12-24`): region EU/France, 30 rolling days unless ZDR is activated, `training_use = none` after the owner disabled "Anonymous improvement data" in the Mistral Admin Privacy panel (owner-reported).
- The first real-project-data chat run was refused before any provider request by this gate; the [H4 live trace](../WP18/records-02.md#live-evidence--h4-follow-up-across-restart-model-change-and-project-switch-2026-12-29) ran on the Mistral route afterwards. B1 real provider terms stay open for DeepSeek and for any provider without a ZDR/opt-out record.
