# WP13 · Records 01

[Index](../../WP13-live-ui-dashboards.md) · [Next](records-02.md)

## Slice proposal — first-run setup views in the live view (beta S6)

Accepted on 2026-12-29 under the standing owner approval for beta S6 (implementation `bc05746`, [CI run 52439117583](https://github.com/Andre1Becker/ImpKeeper/actions/runs/52439117583), jobs commit-policy, checks, ui and desktop passed). Rendering only, over the accepted [product API writes](../../../contracts/setup-contracts.md#product-api-setup-writes) (beta S5). Shared shell and design system: [WP12](../../WP12-interface.md).

### Gap analysis (master `4256f25`)

| Item | Today | Gap and decision |
|---|---|---|
| First-connect resume | Notice with missing step names and the terminal command for `partial` and `awaiting_activation` only (`ui/packages/design-system/src/components/LiveSetupNotice.tsx:43`, `:68-92`); nothing for `not_started`; no setup write (`ui/packages/design-system/src/live-setup.ts:82-115` is the only request) | Build: offer for `not_started`, resume for `partial` and `awaiting_activation`, starting at the first missing step. `serve` itself starting a wizard stays open (terminal only). |
| New project and profile | The registry card creates them (`ui/packages/design-system/src/components/LiveRegistry.tsx:199-246`), but the registry `POST` routes answer `409 setup.incomplete` while a record is unactivated (`crates/impkeeper-security/src/remote.rs:13408-13430`) and the card has no text for that label (`LiveRegistry.tsx:19-30`) | During setup, profile and project are part of the draft manifest, which the service runs through the registry rules; recorded ones are read from the registry routes. After activation the registry card stays the one way. Add the refusal text. |
| Review and activation | None in the UI; routes at `crates/impkeeper-security/src/remote.rs:2072-2086`, service code `crates/impkeeper-cli/src/setup_command/api.rs:118-133` | Build: review, one confirmed request per step, confirmed activation. |
| Closing doctor report | No product API doctor route (no `doctor` request path in `crates/impkeeper-security/src/remote.rs`); the API activation runs no `doctor` ([contract](../../../contracts/setup-contracts.md#product-api-setup-writes)); the CLI does (`crates/impkeeper-cli/src/setup_command.rs`, `closing_report`) | **Kept open: carried-forward blocker.** Needs a Rust route. The view names the terminal `impkeeper doctor` command and shows no report. Later closed by [records-03](records-03.md). |
| Optional first task | Confirmed task submission exists (`ui/packages/design-system/src/components/LiveWorkspace.tsx`, `Owner task submission`) | After activation, a button moves to that form when the set-up project is the connected one; no second submit path. |
| Recorded values on resume | `GET /api/v1/setup` returns step names only (`live-setup.ts:25-29`); the CLI wizard reads recorded values from the record (`crates/impkeeper-cli/src/setup_command/wizard.rs`, `recorded`) | **Kept open:** recorded mode and file paths are not readable over the API, so the owner enters them again; a different value is refused as `setup_conflict: <step>`. |

### Objective

In `?live=1`, offer first-run setup or its resume, review the draft, write each missing step and activate after explicit confirmation, show refusals in readable text and offer the existing task form afterwards.

### Non-goals

Rust or product API changes; a doctor report in the UI; provider, privacy, budget or indexing inputs (use the terminal or a manifest); entering or storing any secret; creating the passphrase file; automatic writes or retries.

### Contracts

[Interface contract 58](../../../contracts/interface-live-contracts.md#first-run-setup). Product API 26, setup manifest 1 and schema 46 unchanged.

### Allowed files

`ui/` (design system, web app, tests, e2e, flake policy, README), `docs/contracts/interface-contracts.md`, `interface-live-contracts.md` and the changelog, this brief, `docs/packages/WP12-interface.md`, `docs/roadmap.md`, `docs/packages/README.md`.

### Acceptance checks

Unit and Chromium tests with mocked routes: partial install resumes at the first missing step; no write before review and confirmation; activation after review; stale-step and activation refusals show readable text and are not resent; unknown outcome is read back; recorded profile and project come from the registry; completed install shows its status and no wizard; step names and phases match CLI `setup status` on captured partial and completed fixtures. Prettier, lint, typecheck, unit, end-to-end and flake-policy checks. The doctor-report check of the slice plan stays open with the blocker above.

### Budget

One implementation session; fixtures only, no live provider calls, no paid services.

### Result

Built as proposed, with one independent review whose findings (1 blocking, 5 important, minors) are applied. A failed read-back keeps the open wizard, its warning and inputs, with writes disabled until a read succeeds. CLI and API/UI differ in one phase name: all steps recorded without activation is `partial` in CLI `setup status` and `awaiting_activation` in the API and UI; the missing steps match on the captured installs, and the [live contract](../../../contracts/interface-live-contracts.md#first-run-setup) documents the difference.

Limits and open items:

- No doctor report is rendered: there is no product API route. The view names the terminal `impkeeper doctor` command. This stays a carried-forward blocker, to be paired with a WP01 Rust route. Later closed by [records-03](records-03.md).
- On resume the recorded mode and file paths are typed again. A setup with recorded provider, privacy or budget values must be finished in a terminal.
- A service paired with the setup-issued `owner.token` as its enrollment token file refuses the API resume (carried from beta S5); pair with a separate token file or use the terminal.
- The review shows raw keys and JSON values.
- Interface contract 58; no Rust changes. No live evidence: the browser ran against mocked routes. Separately from the browser tests, a scripted manifest check ran against a real loopback `serve`; it is not browser-live evidence.
- Open from the re-review (non-blocking): `load()` does not order responses, so a slow `Check again` could overwrite newer progress (the server revision check should refuse the next write); `Retry` removes the focused button without moving focus.

Local gates (fixtures and mocked routes, no live calls): Prettier check, lint, typecheck and build passed; 572 unit tests in 34 files; 120 Chromium end-to-end tests with system Chromium; flake policy ok (120 critical, 0 quarantined); `docs_links` passed. Implementation `bc05746`: [CI run 52439117583](https://github.com/Andre1Becker/ImpKeeper/actions/runs/52439117583), all four jobs passed.

## Slice history

Accepted slice proposals and their results are recorded verbatim in the [WP13 slice evidence](../WP13-live-ui-dashboards-slices.md). New accepted slices add one line here and their detail there.

- [Anchored scrolling in the live task stream](evidence-16.md#accepted-slice--anchored-scrolling-in-the-live-task-stream): accepted with mocked API and Chromium evidence.
- [Grouped effect activity in the live task stream](evidence-16.md#accepted-slice--grouped-effect-activity-in-the-live-task-stream): accepted with mocked API and Chromium evidence.
- [Confirmed tool result in the live task stream](evidence-17.md#accepted-slice--confirmed-tool-result-in-the-live-task-stream): accepted with fixture, mocked API and Chromium evidence.
- [Second-device view: ended session in the live UI](evidence-17.md#accepted-slice--second-device-view-ended-session-in-the-live-ui): accepted with mocked API, Chromium and loopback real-process evidence; the owner's [phone check](evidence-01.md#owner-check--phone-over-lan-tls-2026-12-26) passed on 2026-12-26 with a fixture provider.

- [Accepted slice — pair a phone from the web UI, device list and revocation](evidence-17.md#accepted-slice--pair-a-phone-from-the-web-ui-device-list-and-revocation): accepted with route, mocked UI, Chromium and loopback real-process evidence; [phone pairing checked](evidence-01.md#owner-check--phone-pairing-by-qr-code-2026-12-27) on 2026-12-27; phone revocation not exercised.

- [Accepted slice — live Workbench shell layout](evidence-01.md#accepted-slice--live-workbench-shell-layout)
- [Accepted slice — pause in the live UI](evidence-01.md#accepted-slice--pause-in-the-live-ui)
- [Accepted slice — subscription plan quota usage adapter, reported snapshot and product API read route](evidence-03.md#accepted-slice--subscription-plan-quota-usage-adapter-reported-snapshot-and-product-api-read-route)
- [Accepted slice — durable approval persistence across restart](evidence-05.md#accepted-slice--durable-approval-persistence-across-restart)
- [Accepted slice — product API route-scope pin-approval flow](evidence-07.md#accepted-slice--product-api-route-scope-pin-approval-flow)
- [Accepted slice — product API project route-scope (model/effort scope) routes](evidence-08.md#accepted-slice--product-api-project-route-scope-modeleffort-scope-routes)
- [Accepted slice — product API emergency-stop read/report route](evidence-09.md#accepted-slice--product-api-emergency-stop-readreport-route)
- [Accepted slice — product API pause route with runner-supplied safe-point checkpoint](evidence-10.md#accepted-slice--product-api-pause-route-with-runner-supplied-safe-point-checkpoint)
- [Accepted slice — product API goal binding on task submission](evidence-11.md#accepted-slice--product-api-goal-binding-on-task-submission)
- [Accepted slice — product API approval inbox and decision routes](evidence-12.md#accepted-slice--product-api-approval-inbox-and-decision-routes)
- [Accepted slice — product API steering and emergency-stop/release controls](evidence-14.md#accepted-slice--product-api-steering-and-emergency-stoprelease-controls)
- [Accepted slice — product API task submission and stop, cancel and resume controls](evidence-15.md#accepted-slice--product-api-task-submission-and-stop-cancel-and-resume-controls)
- [Accepted slice — Versioned product API contract and durable task/event stream binding](evidence-16.md#accepted-slice--versioned-product-api-contract-and-durable-taskevent-stream-binding)
- [Accepted slice — first-run setup views in the live view (beta S6)](#slice-proposal--first-run-setup-views-in-the-live-view-beta-s6): accepted with fixture and mocked-browser evidence; local 572 unit tests in 34 files, 120 Chromium end-to-end tests (system Chromium), flake policy 120 critical / 0 quarantined, Prettier, lint, typecheck and build clean, `docs_links` 1 passed, no Rust changes; [CI run 52439117583](https://github.com/Andre1Becker/ImpKeeper/actions/runs/52439117583).
- [Accepted slice — real-browser first-connect resume against a loopback service (beta S6 follow-up)](records-04.md#result): accepted with real loopback `serve` and Chromium evidence on a CLI-created partial record; the `checks` job runs the 52-check script; no production UI or Rust change; [CI run 52792201744](https://github.com/Andre1Becker/ImpKeeper/actions/runs/52792201744).

## Cross-package slices

- Beta S5, guarded setup writes over the product API (contract 26): owned by [WP01 slice 15](../WP01/records-06.md#slice-15--guarded-setup-writes-review-and-activation-over-the-product-api-beta-s5), accepted 2026-12-29 with fixture evidence, [CI run 52429874823](https://github.com/Andre1Becker/ImpKeeper/actions/runs/52429874823); the setup views are S6 ([proposal](#slice-proposal--first-run-setup-views-in-the-live-view-beta-s6)).
