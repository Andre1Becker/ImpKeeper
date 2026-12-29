# WP13 · Records 03

[Previous](records-02.md) · [Index](../../WP13-live-ui-dashboards.md)

## Slice proposal — doctor report in the live setup view (beta S6 follow-up)

Recorded under the standing owner approval for beta S6. View half of the slice; the route half is in [WP01 records 08](../WP01/records-08.md). It closes the "Closing doctor report" row of the [S6 views slice](records-01.md).

### Gap analysis (master `3447f65`)

| Item | Today | Gap and decision |
|---|---|---|
| After activation | `LiveSetupNotice.tsx:108`-`:111` says the view has no report and names the command | Show the report. |
| Activated install on connect | One line `Setup is activated.` (`LiveSetupNotice.tsx:214`-`:217`) | Show the report below it. |
| Unreadable setup | Names the command (`LiveSetupNotice.tsx:143`-`:147`) | Unchanged: no activation is known. |
| Partial install | Missing steps as in CLI `setup status` | Unchanged; no report is read. |

### Objective

While setup is activated, read `GET /api/v1/doctor` once and show the summary, each check's state, message and remedy. A failed read says so, names the terminal command and offers `Retry doctor report`, which only reads.

### Non-goals

Doctor writes or repair actions, polling, a dashboard, reports before activation, `strict` or canary options.

### Contracts

[Interface contract 60](../../../contracts/interface-live-contracts.md#first-run-setup) over [product API 28](../../../contracts/product-api-contracts.md#get-apiv1doctor-contract-version-28).

### Allowed files

`ui/packages/design-system/src/`, `ui/apps/web/{tests,e2e}/`, UI fixtures and `ui/flake-policy.json`, version literals.

### Acceptance checks

Unit and Chromium tests with mocked routes: an activated install shows checks with states and remedies; a failed or invalid read shows unavailable with a read-only retry; partial and completed fixtures still match the CLI step names and phases. Prettier, lint, typecheck.

### Budget

One implementation session (cap 4 agent-hours); fixtures only, no live provider calls, no paid services.
