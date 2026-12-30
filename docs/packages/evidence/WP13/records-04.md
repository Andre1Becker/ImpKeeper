# WP13 · Records 04

[Previous](records-03.md) · [Index](../../WP13-live-ui-dashboards.md)

## Slice proposal — real-browser first-connect resume against a loopback service (beta S6 follow-up)

Recorded under the standing owner approval for beta S6, before implementation. Closes the S6 gap recorded in the [Phase 1 exit review](../../../work-plan/beta-chat-setup.md#phase-exit-review): the S6 evidence uses mocked routes and does not prove a first-connect browser resume on a real loopback `serve`, and a service paired with the setup-issued `owner.token` refuses the API resume.

### Gap analysis (at `b831a51`)

- The browser wizard and reads exist ([records-01](records-01.md), [records-03](records-03.md)); the resume is exercised only with mocked routes in `ui/apps/web/e2e/live-workspace.spec.ts`.
- The API resumes a partial record through `POST /api/v1/setup/*` when the write-capable `serve` uses an enrollment-token file separate from the draft's `owner.token` (`crates/impkeeper-cli/tests/setup_api.rs`, `the_api_resumes_a_record_the_cli_left_partial`), but no browser run proves the documented pairing end to end.
- The service-own-file rule stays unchanged: a draft naming the service's own enrollment token file is `invalid_path: enrollment_token_file` ([setup contracts](../../../contracts/setup-contracts.md#product-api-setup-writes), [interface contract 58](../../../contracts/interface-live-contracts.md#first-run-setup)).

### Objective

Exercise the documented supported pairing in a real Chromium against a real loopback `impkeeper serve` on a partial installation created through the CLI, with local fixtures and no provider call: pair the service with its own enrollment token file from `impkeeper enrollment issue`, keep the draft naming the setup-issued `owner.token`, resume at the first missing step, review, write each missing step after confirmation, activate and read the doctor report. Compare UI, API and CLI `setup status` step names and phases on the partial and the activated installation. Document the operator pairing steps in a runbook.

### Non-goals

Any change to the refusal rules, atomic-write or permission checks, token ownership or secret redaction; recorded-value read-back; new UI controls or styling; S7; a Phase 1 exit or Phase 1 complete status; live provider calls.

### Contracts

[Setup contracts](../../../contracts/setup-contracts.md#product-api-setup-writes) and [interface contract 58/60](../../../contracts/interface-live-contracts.md#first-run-setup) unchanged; a runbook documents the pairing steps. No schema or contract version bump is planned; if a contract wording fix is required it is recorded with its version literal.

### Allowed files

`scripts/` (new real-process browser check), `.github/workflows/ci.yml` (run the check in the required gates), `docs/runbooks/` (supported pairing steps), `ui/` only if the run exposes a real UI defect, with its focused unit or e2e test, `docs/packages/evidence/WP13/records-04.md`, `docs/packages/WP13-live-ui-dashboards.md`, `docs/packages/evidence/WP13-live-ui-dashboards-slices.md`, `docs/work-plan/beta-chat-setup.md`, `docs/work-plan/beta-release-ready.md`, the S6 contracts above if a wording fix is needed.

### Acceptance checks

Real loopback `serve` with fixture data and the built web bundle; partial CLI record (deployment mode and token recorded, vault missing) resumed in Chromium at Vault; no write before review and confirmation; review, step writes and activation succeed; no echo of credentials; UI, `GET /api/v1/setup` and CLI `setup status` agree on missing steps and phase (`awaiting_activation` vs CLI `partial` documented); the doctor report renders after activation. Stale-step and activation refusal handling stays covered by the existing unit and e2e tests, the service-own-file refusal by the existing API tests. Existing S6 unit and e2e tests stay green. Focused script run locally and in PR CI; `docs_links` and repository gates pass.

### Budget

One implementation session; fixtures only, no live provider calls, no paid services.

## Result

Accepted under the standing owner approval. Implementation `19c4446`, PR 50, [CI run 52792201744](https://github.com/Andre1Becker/ImpKeeper/actions/runs/52792201744), all four jobs passed; the `checks` job ran the new `First-connect browser resume check against loopback serve` step. The pairing is documented in [setup-bootstrap.md](../../../runbooks/setup-bootstrap.md#browser-resume-with-a-separate-service-enrollment-token).

`scripts/setup-resume-browser-check.mjs` starts a real loopback `impkeeper serve --api-write --api-ui-dir` on a CLI-created partial record (deployment mode and owner authentication recorded before a blocked vault audit insert, with the issued `owner.token`) and drives the built bundle in real Chromium. The service uses its own separate `browser.token` from `impkeeper enrollment issue`; the resume draft names the setup-issued `owner.token`. No UI or Rust production code changed; the service-own-file refusal, token ownership, permission checks and redaction are unchanged.

Local run: 52 checks passed (system Chromium, exit 0), including no write before review and confirmation, resume at Vault, step writes and activation each sent once, no credential text echoed, UI/API/CLI step parity (`awaiting_activation` vs CLI `partial`), doctor report rendering, an empty-to-`started`/`allowed` activation audit chain verified with `impkeeper audit-verify`, and no secret in service output or the audit database. `docs_links` passed; the full workspace suite and the CI `ui` job keep the existing S6 tests green.

Limits: the run exercises the success path on a `local`/manual-vault fixture only; stale-step and activation refusals stay covered by the existing mocked e2e and API tests, not by this browser run. No provider call; the doctor report renders its fixture state.
