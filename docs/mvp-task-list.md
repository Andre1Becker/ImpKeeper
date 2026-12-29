# MVP task list

Current-only working list for the path to the first MVP demonstration. It lists **open points only** for the **MVP demonstration** gate, not full package closures, Gate B–E exits or later items (those stay in the [roadmap](roadmap.md) and [work plan](work-plan.md)). Accepted slice evidence is in the [package briefs](packages/README.md) and their evidence files; removed text, including the completed items 1, 3, 7, 10 and 12, is in the [history archive](archive/mvp-task-list-history.md). Item numbers are stable because other documents cite them. Last updated: 2026-12-29.

**MVP definition:** the work-plan MVP acceptance scenario — recover a coding task remotely: task in project A shown live in the UI, real provider route A with an approved read-only tool call and evidence-backed answer, close UI and restart the service after the checkpoint, inject a documented quota error at the adapter boundary and resume the same task through authorized provider B without repeating the completed call, optionally deny fallback and verify waiting without spending, second LAN device authenticates over TLS, reconnects and replays without lost progress, deny anonymous/revoked clients, disconnect the remote browser while progress continues; recorded reproducible fixture, expected answer, redacted trace, restart procedure, denial results and usage report. Both providers need authorized live smoke evidence. A localhost-only demonstration cannot pass the gate. See [work plan](work-plan/mvp.md#mvp-acceptance-scenario--recover-a-coding-task-remotely) and [Round 20](round-20-decisions.md).

**Open: none.** The MVP demonstration was [accepted on 2026-12-27](packages/evidence/WP15/evidence-04.md#mvp-demonstration-acceptance-2026-12-27) with stated limits: canary absence in model input is fixture-only, a browser close while the task was exactly `running` is not proven, and revocation of the paired phone was not exercised. No package or gate is closed by it.

## After the MVP (not MVP-blocking)

- **Next priority:** [WP18 — Conversations](packages/WP18-conversations.md) (Round 33), then the first-run wizard (Round 25).
- Beta H3 follow-up, denial visible after a page reload: [accepted with fixture evidence](packages/evidence/WP18/chat-03.md#h3-follow-up-result) (implementation CI run 52491469955); the H4 live trace stays open.
- Beta S6 follow-up, doctor report over the product API and in the setup view: [accepted with fixture evidence](packages/evidence/WP13/records-03.md#doctor-report-view-result) (implementation CI run 52509062124).
- Beta B2, emergency stop applied to the grant store at grant use: [accepted with fixture evidence](packages/evidence/WP02/records-04.md#slice--bind-the-emergency-stop-to-the-grant-store-in-use-beta-b2) (implementation CI run 52520581569); live evidence (B5) stays open.
- Finding 2 (failover target quota wait) did not reproduce and stays open ([investigation](packages/evidence/WP05/records-02.md#investigation-slice--failover-target-quota-wait)).
- Item 1 remainder: no production caller uses the task-bound extension, MCP and shell dispatch (beta B3), some other WP04 paths do not consult steering invalidations, and only a library host can configure the per-task impact budget ([orchestrator contracts](contracts/orchestrator-contracts.md#limitations-carry-forward), [runner contract](contracts/runner-contracts.md#non-goals-and-carried-forward)).
- Item 2 remainder: certificate renewal/rotation and trust-store installation.
- Item 6 remainder: live binding, controls, filters, comparison, drill-down and export for the management views, and diffs in the live stream (the service run has no producer of diffs; the MVP scenario does not ask for them).
- Item 8 remainder (WP10): scheduled retention, automatic policy application, deletion of non-event telemetry tables and the remaining analytics.
- Round 22 closure slices Q275 remainder (reversible operations; the checkpoint fork creates no Git worktree and is untested through `serve`) and Q278 (data classes and disclosure profiles: [fixture-backed slice accepted](packages/evidence/WP02/records-03.md); live provider terms open).
- Full WP10 analytics, WP11 adaptive router, WP14 self-optimization, WP15 release and integration.
- Packaged installers, Gate B–E exits, full package closures and the remaining WP16/WP17 work.
