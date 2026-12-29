# ADR 0199 — Opt-in plan-quota probe and reading classification

- Status: accepted 2026-12-29 for beta C4 (WP03/WP06); implementation `b68300c` with fixture evidence ([WP03 records-02](../packages/evidence/WP03/records-02.md#slice--opt-in-plan-quota-probe-and-reading-classification-beta-c4))
- Decision scope: WP03/WP06 beta C4; provider contract 8, quota/failover contract 9. No migration (schema 49 unchanged), no route, event type or new third-party crate.

## Context

Round 29 Q334/Q337 delivered a strict, pure fixture parser for the recorded OpenAI, Anthropic and Gemini subscription usage payloads ([ADR 0119](0119-wp13-subscription-plan-quota-usage.md)) and the WP12 display ([ADR 0120](0120-wp12-subscription-quota-usage-display.md)). No code builds a usage request, gates an opt-in probe, bounds its frequency or classifies a reading as stale; the shared transport request is POST-only, and the WP06 layer records only caller-built drafts. Q29/Q334/Q336 require that unknown never renders as zero and that resets are never invented.

## Decision

- Usage endpoint descriptors and header identity stay in `subscription`; the request builders and probe live in the new `quota_probe` module and reuse the strict parser unchanged. The shared `HttpRequest` gains a `GET`/`POST` method (whitelisted and injection-checked), because the recorded OpenAI and Anthropic usage endpoints are `GET` calls.
- Deny by default: a probe needs `IMPKEEPER_ALLOW_PLAN_QUOTA_PROBE=1` **and** a valid live-call route rule in subscription mode under the existing `LiveCallPolicy` (ADR 0009, Round 20). Every denial returns a fixed label (`quota_probe_opt_in_required`, `live_not_allowed`, `live_route_missing`, `live_route_invalid`) and opens no socket.
- Bounded frequency: a caller-held probe ledger records the last probe per live route; a second probe inside `MIN_PLAN_QUOTA_PROBE_INTERVAL_SECONDS = 300` is refused with `quota_probe_interval` on the injected clock. A call that times out or fails still counts; a denied, unsupported or request-build-failed attempt counts nothing.
- Classification is explicit: `reported`, `unsupported`, `unknown`, `stale` (`PlanQuotaReadingClass`). Routes without a subscription usage endpoint (API-key, local or unknown providers) are `unsupported` with zero calls and no snapshot. Probe transport, non-2xx, truncated, malformed or empty payloads are `unknown`, recorded as `label = unknown` with null limit, used, reset and window label. A provider-reported reset that has already passed, or a reading older than `PLAN_QUOTA_READING_STALE_AFTER_SECONDS = 900` (the WP12 UI bound), is `stale` and is never recorded or returned as reported; `PlanQuotaReading::classify_at(now)` applies that bound and the recording helper re-classifies the reading at its clock before any write, so a `reported` reading held past the bound records nothing.
- Recording goes through the unchanged `record_quota_snapshot` at the account scope with `scope_ref` `provider:account_id`: a reading whose provider does not match the route fails closed with `invalid_input` and writes nothing; `reported` observations keep the provider `window_label` and reset, `unknown` writes session and weekly `unknown` rows with null values, and `unsupported`/`stale` write nothing. No zero fill, no invented reset, no schema change.

## Consequences

- Probe results stay fixture-tested over loopback only; live payload drift, real reset behaviour and actual provider responses remain unproven until an owner-run live comparison (C5).
- No CLI or production caller is added; the library path is the host-facing exposure.
- The interval bound is per caller-held ledger, not persisted; a restart allows one probe immediately. The ledger is bounded by the configured route-rule count.

## Rejected alternatives

- A persisted probe ledger or schema table: a migration is not justified for a frequency bound that a caller-held in-memory map enforces deterministically with an injected clock.
- Treating a failed or missing probe as zero or 0 %: violates Q29/Q334/Q336 and the storage `unknown` rule.
- A probe-only opt-in without the live-call route rule: bypasses the recorded route ceilings and the default-deny live-call policy.
