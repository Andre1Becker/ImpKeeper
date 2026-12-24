# MVP task list

Current-only working list for the path to the first MVP demonstration. It lists **open points only** for the **MVP demonstration** gate — not full package closures, Gate B–E exits or later items (those stay in the [roadmap](roadmap.md) and [work plan](work-plan.md)). Accepted slice evidence is in the [package briefs](packages/README.md) and their evidence files; removed narrative is in the [MVP task list history archive](archive/mvp-task-list-history.md). Item numbers 1–12 are stable because evidence files cite them. Last updated: 2026-12-24.

**MVP definition:** the work-plan MVP acceptance scenario — recover a coding task remotely: task in project A shown live in the UI, real provider route A with an approved read-only tool call and evidence-backed answer, close UI and restart the service after the checkpoint, inject a documented quota error at the adapter boundary and resume the same task through authorized provider B without repeating the completed call, optionally deny fallback and verify waiting without spending, second LAN device authenticates over TLS, reconnects and replays without lost progress, deny anonymous/revoked clients, disconnect the remote browser while progress continues; recorded reproducible fixture, expected answer, redacted trace, restart procedure, denial results and usage report. Both providers need authorized live smoke evidence. A localhost-only demonstration cannot pass the gate. See [work plan](work-plan.md#mvp-acceptance-scenario--recover-a-coding-task-remotely) and [Round 20](round-20-decisions.md).

**Classification.** *MVP-critical* items block the scenario above. *After the MVP* items stay open in their packages but are not needed for the demonstration and must not be pulled ahead of MVP-critical work. The live-path blockers in item 12 were found on 2026-12-24 by checking the [demo runbook](runbooks/mvp-demo.md), the [runner contract](contracts/runner-contracts.md#cli-operator-provider-route-file-version-15) and the CLI command list against the live checklist.

## MVP-critical — implementation slices (dependency order)

1. **End-to-end runner / headless service — live path.** Headless runner, service loop, product API, shared approval source, production HTTPS route, operator provider route file (runner contract 15) and operator failover route (runner contract 17) are accepted fixture-backed ([WP05 brief](packages/WP05-orchestrator.md)). Open: the remaining WP04↔WP05 persistence/orchestration integration (estimate 1–2 slices).
12. **Live-path operator preconditions (blocks every live provider run).**
    - **Vault population and consent/catalog seeding command.** A `--provider-route` file needs a sealed vault holding the credential and a capability registry with recorded consent, but the CLI has no operator command for either ("capability/catalog seeding and vault secret population remain operator preconditions", [runner contract](contracts/runner-contracts.md#cli-operator-provider-route-file-version-15)); only the fixture harness seeds them synthetically. The secret is entered at a silent prompt, never on argv. Estimate 1 slice.
    - **Documented live quota injection at the adapter boundary.** The live layer has no documented way to inject `429 insufficient_quota` on the continuation request of a real route (the fixture layer uses the loopback fixture provider). Estimate 1 slice: a bounded, clearly labelled injection mechanism plus runbook step.
    - **Provider B route — decided.** [Round 30](round-30-decisions.md) Q338 (2026-12-24): the Mistral API key route over its OpenAI-compatible endpoint is provider B with the Round 20 ceilings; DeepSeek stays provider A. No code slice; it needs a live smoke run (item 10).
6. **WP12/WP13 live UI binding — MVP parts.** Read-only live connection, live write-enabled composer, task controls, steering, approval inbox, route scope and emergency-stop UI are accepted fixture-backed. Open for the MVP: write-route wiring for `synapbench serve` behind the live UI, pause in the UI, full Workbench shell live binding and the second-device view (estimate 2–4 slices).
7. **WP09 local management check on the real service.** The [work plan](work-plan/extensions-migration.md) marks local management (install a local skill disabled, inspect requests, activate for project A, load on demand, disable) as an MVP requirement; run it against the real service, not only fixtures, including the minimal extensions view it needs (estimate 1–2 slices).

Buffer: expect 1–3 fix slices from the first end-to-end run with real providers. Estimated total: 7–12 implementation slices.

## MVP-critical — owner-executed live evidence (after the slices above)

These are runs, not code slices. No agent session executes a live provider call without explicit owner authorization ([live smoke runbook](runbooks/live-smoke.md)); credentials are entered by the owner only. Record results in [runbook section 11](runbooks/mvp-demo.md#11-fixture-versus-live-evidence-and-the-owner-live-evidence-checklist).

10. **Confirm live prerequisites.** Recorded smoke runs exist (DeepSeek API key 2026-12-20, OpenAI and Anthropic subscriptions 2026-12-21; ledger outside the repository); second LAN device `agentrunner` (`172.18.0.120`) is available. Open: DeepSeek and Mistral model ids and price snapshots, a first authorized live smoke run on the Mistral API-key route ([Round 30](round-30-decisions.md) Q338), refreshed smoke runs for the routes used on the demo day and live route files with populated vault and consent.
2. **Remote/TLS boundary with a live route.** [Second-device LAN TLS evidence](packages/evidence/WP05-orchestrator-slices.md#live-evidence--second-lan-device-over-tls-2026-12-23) is recorded with a loopback fixture provider; open: the same scenario with a live provider route.
3. **Restart recovery and failover — live.** Open: injected quota error at the adapter boundary (item 12), provider-B handover without repeating the completed call, fallback denial with wait-without-spend.
4. **Project isolation and canary proof — live.** Open: project-B denial with no I/O; no canary in model input, events, exports, SQLite/WAL bytes; redaction fail-closed — on the live route and database.
5. **WP13 write/control routes — live.** Fixture scope accepted; open: owner-executed live evidence of the controls used in the scenario.
9. **MVP demonstration run.** The [reproducible fixture and runbook](runbooks/mvp-demo.md) are accepted fixture-backed; open: the live run with both providers, remote browser disconnect, comparison with an uninterrupted run, redacted trace and usage report.
11. **Acceptance evidence.** Fresh independent agent review before the demo, owner manual checks on the Linux desktop (Linux-first packaging where the run needs it), then execute and document the MVP demonstration with real evidence.

## After the MVP (not MVP-blocking)

- Item 2 remainder: certificate renewal/rotation and trust-store installation.
- Item 6 remainder: security dashboard, analytics, scheduler and optimization management views (the vault/credential metadata view is accepted).
- Item 8 — WP10: the minimal trace and usage report and the report/export/retention CLI are accepted fixture-backed; the configurable retention policy and deletion audit rows slice is proposed 2026-12-24 in the [WP10 brief](packages/WP10-telemetry-analytics.md). Its implementation and the remaining WP10 analytics are not needed for the demonstration.
- Round 22 P0 package-closure slices Q277 (resource arbitration), Q279 (impact budget), Q275 (checkpoint fork), Q278 (data classes and disclosure profiles).
- Full WP10 analytics, WP11 adaptive router, WP14 self-optimization, WP15 release/integration (end-to-end scenarios, independent reviews, packaging, upgrade/restore, Hermes migration).
- Packaged installers, Gate B–E exits, full package closures and the remaining WP16/WP17 work.
