# WP03 · Records 02

[Previous](records-01.md) · [Index](../../WP03-provider-adapters.md)

## Slice — Opt-in plan quota probe and reading classification (beta C4)

Status: accepted with fixture evidence 2026-12-29 under the standing owner approval for beta C4; implemented in `b68300c` with remote CI run [52601625602](https://github.com/Andre1Becker/SynapBench/actions/runs/52601625602) green on all four jobs, and the focused re-review approved with all 8 findings of the first block review closed. No CLI/host command caller and no live probe run (C5 owner-run) are carried forward, listed below.

### Gap analysis (master `389d9e4`; `prov` = `crates/impkeeper-providers/src`, `core` = `crates/impkeeper-core/src`)

| Item of the row | State before | Evidence | Gap |
|---|---|---|---|
| Existing usage observation adapter/parser | partial (parser present, probe missing) | `prov/quota_usage.rs:73` (`PlanQuotaUsageObservation`), `:85` (`parse_subscription_quota_usage`), `:23-34` (payload, window, text and reset bounds and the `5h`/`Weekly` labels), `:38-52` (fixed `quota_usage_*` failure labels) and the module doc `:1-8` (pure, no network, no credential, no live probe). `SubscriptionRoute` exists at `prov/subscription.rs:58-61`, but it has no usage endpoint descriptor and no usage path constant exists in `crates/`; the recorded endpoints live only in docs (`docs/contracts/provider-contracts.md:73`, `docs/discovery/1a-provider-matrix.md:46`, `:131-133`). The shared request type `prov/transport.rs:13-41` has no method field and `:449` hardcodes `POST` in the request line, so a recorded `GET .../wham/usage` or `GET .../api/oauth/usage` call cannot be expressed today. | Build the probe module (`prov/quota_probe.rs`) with the recorded usage request builders (method, path, auth/header identity, bounded body, strict parser reuse) and add the `GET`/`POST` method to the shared transport request. |
| Recorded `reported` snapshot path | partial (storage API and validation present, probe recording path missing) | `crates/impkeeper-orchestrator/src/quota.rs:16-22` delegates to `crates/impkeeper-storage/src/quota.rs:323-435`, which already validates `unknown` requires null limit/used/reset (`:344-352`) and accepts the bounded provider `window_label` (`:334-342`, record `:227-252`, migration `0034_plan_quota_window_label.sql`, contract `docs/contracts/quota-failover-contracts.md:28-38`, schema 49 at `core/lib.rs:24`). The existing fixture test builds the drafts by hand (`crates/impkeeper-orchestrator/tests/quota_failover.rs:1714-1779`). | Add a host-facing `Orchestrator::record_plan_quota_reading` that maps a classified reading to drafts at the account scope `provider:account_id`, so callers do not hand-build drafts. No schema migration; schema stays 49. |
| Probe opt-in gating and bounded frequency | missing | The live-call policy exists (`core/live.rs:561-565` `LiveCallPolicy`, `:641-657` `from_env`, `:659-675` `authorize`, env flags `:23-25`) and the live-smoke harness bounds subscription runs per UTC day (`prov/live_smoke.rs:697-714`, `:444-457`), but there is no probe opt-in flag/env, no probe interval bound, no probe ledger and no probe module in `prov/lib.rs:9-24`. | Add the opt-in policy (`IMPKEEPER_ALLOW_PLAN_QUOTA_PROBE=1` plus a valid live-call route rule in subscription mode), a per-route probe interval ledger over the injected clock, and fixed denial labels; deny by default with zero network. |
| Unsupported/unknown/stale classification never zero | partial (storage and UI only, provider/WP06 layer missing) | Storage requires null limit/used/reset for `unknown` (`crates/impkeeper-storage/src/quota.rs:344-352`; contract `docs/contracts/quota-failover-contracts.md:7`). The design-system module already classifies snapshots as current/stale/expired/unknown with a 900-second stale bound (`ui/packages/design-system/src/quota-usage.ts:149`, `:470-491`). The provider layer has no reading class (the parser returns only observations or a fixed error, `prov/quota_usage.rs:38-64`), `core/quota.rs:15-35` has no stale bound, routes without a usage endpoint (API-key/local) have no `unsupported` class and no WP06 recording distinguishes reported, unknown and stale. | Add `PlanQuotaReadingClass` (`reported`, `unsupported`, `unknown`, `stale`), the shared 900-second staleness bound and `plan_quota_reading_is_stale` in `core/quota.rs`; classify probe outcomes in `prov/quota_probe.rs` and record reported/unknown/stale/unsupported through the orchestrator helper without ever zero-filling or inventing a reset. |
| Honest slice scope | buildable in one session | All four gaps are additive provider/core/orchestrator code with loopback fixtures; no migration, no live call and no UI change is needed. | A CLI/host command caller and the owner-run live evidence are carried forward, named below. |

### Objective

Expose an explicit opt-in plan-quota usage probe for the existing experimental subscription routes (recorded usage endpoint request builders over the existing `Transport` boundary, loopback-fixture tested, per-route bounded frequency, denied by default) and classify every reading as `reported`, `unsupported`, `unknown` or `stale`, recording `reported` observations and `unknown` outcomes through the unchanged `record_quota_snapshot` API so unknown, unsupported and stale readings are never recorded as zero and no reset is invented.

**Scope decision.** The parser, snapshot storage and UI display are already accepted; the proven gaps are the probe/request layer, the opt-in and interval gate, the shared classification and the recording helper. No CLI command, no new quota window, no schema migration, no UI change.

### Non-goals

Real live provider calls or credentials, network access in default CI, paid fallback or paid authorization, UI/composer/header changes (WP12 display is accepted), calculated plan-quota values from local token accounting (Q334 second source), a CLI or host command caller, new quota windows, routing/scoring/failover changes, closing WP03/WP06/Gate C.

### Contracts

[Provider contracts](../../../contracts/provider-contracts.md) 7 to 8 (`PROVIDER_CONTRACT_VERSION`): the opt-in plan-quota usage probe module (`impkeeper_providers::quota_probe`), the recorded usage endpoint descriptors in `subscription`, the `HttpRequest` method (`GET`/`POST`) and the `PlanQuotaReading` classification. [Quota/failover contract](../../../contracts/quota-failover-contracts.md) 8 to 9 (`QUOTA_FAILOVER_CONTRACT_VERSION`): `PlanQuotaReadingClass`, the 900-second staleness bound, the probe opt-in env and interval bound with fixed denial labels and `Orchestrator::record_plan_quota_reading`. SQLite schema stays 49, no migration, no new table; orchestrator contract 51, live-smoke contract 8 (the live-call policy only gains the read-only `route_mode` accessor; behaviour and env unchanged), product API, interface, runner and core events unchanged. [ADR 0199](../../../adr/0199-wp03-opt-in-plan-quota-probe.md) records the opt-in/frequency and classification trade-offs.

### Allowed files

`crates/impkeeper-providers/src/{quota_usage.rs,quota_probe.rs,subscription.rs,lib.rs,transport.rs}` and `crates/impkeeper-providers/tests/{quota_usage.rs,provider_contracts.rs}`; `crates/impkeeper-core/src/{quota.rs,live.rs,lib.rs}`; `crates/impkeeper-orchestrator/src/quota.rs` and `crates/impkeeper-orchestrator/tests/{quota_failover.rs,handover_continuity.rs}`; the two contracts above, ADR 0199 and the ADR index, the current-state version rows in `docs/contracts/{runner-contracts.md,orchestrator-contracts.md,telemetry-contracts.md}` and the carried-forward wording in `docs/contracts/{product-api-contracts.md,security-contracts.md}`, the WP03/WP06 briefs and evidence, `docs/work-plan/{beta-dispatch.md,beta-release-ready.md,provider.md}`. No migration, no schema file, no UI file, no CLI file.

### Acceptance checks

- Non-vacuous probe fixtures over loopback only: OpenAI, Anthropic and Gemini usage requests (method, path, auth/header identity including the derived `ChatGPT-Account-ID`, Anthropic `anthropic-beta`/`anthropic-version`/user-agent and the bounded Gemini project body) are captured by the scripted loopback server with synthetic canaries; a valid fixture payload yields `reported` observations and records them through the unchanged `record_quota_snapshot`/read-back path with provider `window_label` and reset (paired positive control extending `parsed_plan_quota_usage_observation_...`).
- Opt-in refusal is non-vacuous: with the default/denied policy or without a route rule the probe returns the fixed denial label (`quota_probe_opt_in_required`, `live_not_allowed`, `live_route_missing`) and the loopback server records zero requests; with explicit opt-in and a valid subscription route rule the same fixture route performs exactly one bounded call. Default CI stays live-call-free (`assert-live-calls-disabled` unchanged).
- Bounded frequency: a second probe within `MIN_PLAN_QUOTA_PROBE_INTERVAL_SECONDS` is refused with `quota_probe_interval` and zero provider calls; with the injected clock advanced past the interval it is allowed again. No wall-clock sleep.
- Classification never zero: an API-key or unknown-provider route yields `unsupported` with zero network calls and no snapshot; malformed, non-2xx and empty probes yield `unknown`, recorded as `label = unknown` with SQL `NULL` limit/used/reset and null window label (never 0, no invented reset); a reading with a passed provider reset, or evaluated past the 900-second bound, yields `stale` and is not recorded or returned as reported; every refusal and classification asserts the exact label, row count and request count.
- Existing quota/provider/orchestrator tests stay green; focused targets, one workspace test run (both contract literals moved), `cargo fmt --all --check`, strict clippy, `docs_links`, `scripts/pre-push.sh --base origin/master`.

### Budget

One implementation session (cap 4 agent-hours); fixtures only, no live provider calls, no paid services; one independent review.

### Implemented changes and local evidence

Implemented as proposed, plus the review fixes: `PlanQuotaReading::classify_at(now)` re-classifies a `reported` reading as `stale` through the shared 900-second bound or a passed reset, the probe and `Orchestrator::record_plan_quota_reading` both use it (the recording helper applies it at its clock before any write, so a held reading older than 900 s returns class `stale` with zero rows and an unchanged latest snapshot), and the helper refuses a reading whose provider does not match `route` (`invalid_input`, zero rows). The request method whitelist rejects any non-`GET`/`POST` token before a socket; `parse_plan_quota_probe_opt_in` covers the exact-`1` flag parse; the probe tests cover `live_route_invalid` and assert the access-token canary never appears in a reading label, its rendering or the recorded database bytes while it is present in the loopback request header.

Local gates (implementation session, real exits): `cargo fmt --all --check` pass; `cargo test --locked -p impkeeper-providers --test quota_usage --test provider_contracts` 17 and 31 passed; `cargo test --locked -p impkeeper-providers --lib` 80 passed; `cargo test --locked -p impkeeper-core --lib plan_quota` 4 passed (62 filtered); `cargo test --locked -p impkeeper-core --test docs_links` 1 passed; `cargo test --locked -p impkeeper-orchestrator --test quota_failover --test handover_continuity` 14 and 6 passed; `cargo clippy --locked -p impkeeper-core -p impkeeper-providers -p impkeeper-orchestrator --all-targets -- -D warnings` exit 0; `git diff --check` clean. The full workspace test ran green before the review fixes (1869 passed); no code contract-version literal moved since, so only the affected targets were re-run.

### Open / carried forward

| Item | Plan |
|---|---|
| CLI/host command caller for the probe | Not built: no command surface in this slice; the library path (`probe_plan_quota_usage` + `record_plan_quota_reading`) is the exposure. |
| Live provider payload drift, real reset behavior, real usage probes | Unproven fixture-backed; C5 stays owner-run live and open. |
| Calculated source from local token accounting (Q334) and WP12 live wiring | Open; not attempted here. |
| WP03/WP06 closure and Gate C | Evidence-gated; remains open. |
