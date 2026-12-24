# ADR 0142 — WP03 live-smoke pre-billing refusals and owner cost review

- Status: accepted 2026-12-24 under the standing owner approval (CI run 51571481744); see the [WP03 slice](../packages/evidence/WP03-provider-adapters-slices.md#accepted-slice--live-smoke-pre-billing-refusals-and-owner-cost-review-fixture-backed).
- Context: the first Mistral live smoke run was refused by the provider with `quota_exhausted` (API usage limit reached). Every failed API-key run latched `cost_unknown`, which denies all further runs of the route, and no command could clear it; the runbook forbids deleting or hand-editing the ledger. A provider refusal before any output therefore blocked the route after the owner fixed the cause.
- Decision: (1) a failed API-key run with an HTTP 4xx response status consisting only of provider errors of kind `rate_limited`, `quota_exhausted`, `auth_expired`, `auth_revoked` or `invalid_request` without usage does not latch `cost_unknown`; every other failure still latches. (2) A new `live-smoke-review` command clears the latch of one route only with `--confirm-no-charge`, keeps spend, `over_limit` and run records, and fails closed with fixed labels. Bump the live-smoke contract to version 8; no ledger schema change, migration or new dependency.
- Consequences:
  - A provider limit or credential refusal no longer needs a manual ledger change; ambiguous failures (server error, disconnect, timeout, malformed output) stay latched and need the owner's review command.
  - The review is an owner attestation: the ledger holds no audit row for it, so the evidence brief records it.
  - The classification requires the HTTP 4xx status, so error frames inside a 2xx stream (where usage may already be billed) keep the latch (independent review finding, fixed before push).
  - The review command does not lock the ledger; the owner must not run it while a `live-smoke` run is in progress.
