# MVP task list

Current-only working list for the path to the first MVP demonstration. It lists **open points only** for the **MVP demonstration** gate, not full package closures, Gate B–E exits or later items (those stay in the [roadmap](roadmap.md) and [work plan](work-plan.md)). Accepted slice evidence is in the [package briefs](packages/README.md) and their evidence files; removed text, including the completed items 1, 10 and 12, is in the [history archive](archive/mvp-task-list-history.md). Item numbers are stable because other documents cite them. Last updated: 2026-12-25.

**MVP definition:** the work-plan MVP acceptance scenario — recover a coding task remotely: task in project A shown live in the UI, real provider route A with an approved read-only tool call and evidence-backed answer, close UI and restart the service after the checkpoint, inject a documented quota error at the adapter boundary and resume the same task through authorized provider B without repeating the completed call, optionally deny fallback and verify waiting without spending, second LAN device authenticates over TLS, reconnects and replays without lost progress, deny anonymous/revoked clients, disconnect the remote browser while progress continues; recorded reproducible fixture, expected answer, redacted trace, restart procedure, denial results and usage report. Both providers need authorized live smoke evidence. A localhost-only demonstration cannot pass the gate. See [work plan](work-plan.md#mvp-acceptance-scenario--recover-a-coding-task-remotely) and [Round 20](round-20-decisions.md).

**Open: 8 items (2, 3, 4, 5, 6, 7, 9, 11).** Estimate: about 4–6 implementation slices, 5–9 including fix slices from the first end-to-end runs.

## Open implementation

6. **WP12/WP13 live UI binding.** Write-route wiring for `impkeeper serve` behind the live UI, pause in the UI, full Workbench shell live binding and the second-device view (estimate 2–4 slices). Current: [same-origin web UI hosting by `impkeeper serve`](packages/evidence/WP13-live-ui-dashboards-slices.md#current-slice--same-origin-web-ui-hosting-by-impkeeper-serve) (ADR 0156, proposed 2026-12-25). Proven locally with that slice (real-process and real Chromium against the loopback fixture provider, not live provider evidence): the served live page enrolls, lists tasks, re-authenticates, submits a task, follows its event stream, decides the read approval and resumes it to completion. The browser check ran over plain loopback HTTP only; a browser over LAN TLS has not been exercised. Still open: pause in the UI, full Workbench shell live binding, the second-device view, the owner's second-device and live-provider run, and packaging the bundle.
7. **WP09 local management on the real service.** Open: the [extensions read route and minimal live extensions view](packages/evidence/WP13-live-ui-dashboards-slices.md#accepted-slice--extensions-read-route-and-minimal-live-extensions-view) (accepted 2026-12-25, ADR 0155, implementation CI run [51804987703](https://github.com/Andre1Becker/ImpKeeper/actions/runs/51804987703) on `a3ca49e`) and the owner's manual run of the [work-plan check](work-plan/extensions-migration.md). The operator commands for that run are available now (`impkeeper extension`); the slice proves, through its recorded tests and local gate evidence (acceptance-commit CI run [51806661055](https://github.com/Andre1Becker/ImpKeeper/actions/runs/51806661055) on `b2836c4` passed), the route's exact metadata-only shape, project isolation, non-owner project-session access, missing/drifted-schema and missing-source refusals, the bounded storage overview with review and project-activation state, and the real `serve --api-write` flow from CLI install to review, activation, deactivation and revocation without a restart, with the instruction body and script canaries absent from the response and a positive control in the database; the UI is proven by jsdom and mocked-response Playwright coverage of the read-only panel states, keyboard and axe checks, while live browser evidence against a real `serve` process stays carried forward; the owner's manual run still needs the real UI connected to a real `impkeeper serve` process, the owner-approved operator walkthrough (install a local skill disabled, inspect requests, review and activate for project A, load on demand, disable and revoke) and a check that the live extensions panel visibly matches the database state next to the fixture view.

Also delivered: one batch of owner-run live evidence scripts for items 2, 3, 4, 5 and 9 with a pre-demonstration review (delivered fixture-backed, see below).

**Next fix slices (2026-12-25):** the [live-evidence preparation](packages/evidence/WP15-integration-release-slices.md#mvp-live-evidence-preparation-result-fixture-backed-2026-12-25) added owner scripts in `scripts/mvp/` for items 2–5 and 9 (fixture-backed, no item closed) and its review left open findings; fix the quota-wake retry under denied paid fallback before any live denial run.

Buffer: expect 1–3 fix slices from the first end-to-end run with real providers. Estimated total: 7–12 implementation slices.

## Open live evidence (owner-executed)

No agent session makes a live provider call without explicit owner authorization ([live smoke runbook](runbooks/live-smoke.md)); only the owner enters credentials. Record results in [runbook section 11](runbooks/mvp-demo.md#11-fixture-versus-live-evidence-and-the-owner-live-evidence-checklist).

2. **Second LAN device over TLS with a live provider route.** Session and CSRF tokens come from OS randomness since the live-evidence preparation; run the second-device step only with a binary built from that change or later.
3. **UI-attached close and service restart** on the live route. Needs item 6.
4. **Project isolation and canary proof** on the live route and database: project-B denial with no I/O; no canary in model input, events, exports or SQLite/WAL bytes; redaction fails closed.
5. **WP13 write/control routes** used in the scenario, on a live route.
9. **MVP demonstration run.** Fresh smoke runs for both providers on the demo day, the run with both providers, remote browser disconnect, comparison with an uninterrupted run, redacted trace and usage report.
11. **Acceptance.** Fresh independent agent review before the demo, owner manual checks on the Linux desktop (Linux-first packaging where the run needs it), then execute and document the demonstration.

## After the MVP (not MVP-blocking)

- Item 1 remainder: other WP04 dispatch paths do not consult steering invalidations, an in-flight provider call is not cancelled, and the runner and service tool loop do not admit actions against the per-task impact budget automatically ([orchestrator contracts](contracts/orchestrator-contracts.md#limitations-carry-forward), [runner contract](contracts/runner-contracts.md#non-goals-and-carried-forward)).
- Item 2 remainder: certificate renewal/rotation and trust-store installation.
- Item 6 remainder: live binding, controls, filters, comparison, drill-down and export for the management views.
- Item 8 remainder (WP10): scheduled retention, automatic policy application, deletion of non-event telemetry tables and the remaining analytics.
- Round 22 closure slices Q275 (checkpoint fork), Q278 (data classes and disclosure profiles) and agent arbitration (second Q277 sentence).
- Full WP10 analytics, WP11 adaptive router, WP14 self-optimization, WP15 release and integration.
- Packaged installers, Gate B–E exits, full package closures and the remaining WP16/WP17 work.
