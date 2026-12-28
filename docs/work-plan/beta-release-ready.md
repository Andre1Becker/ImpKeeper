# Beta Release Ready

Planning baseline: `3b45d06`. This is a proposed cut for a testable Linux beta, not a release decision. [Round 10](../round-10-decisions.md) Q179 names channels but requires all gates only for stable. Keep the existing packages: the [roadmap](../roadmap.md) owns status, the [work plan](../work-plan.md) owns gates, and each linked brief owns scope and evidence. [MVP acceptance](../mvp-task-list.md) is not package closure. [WP00](../packages/WP00-discovery.md) supplies the discovery baseline; reopen its findings only if provider terms, licensing or assumptions change. WP01–04 follow-ups below do not reset accepted scope.

**Target:** a tester can verify and install a signed Linux tarball, configure a project without hidden spend, use chat and approved tools, recover the same task from another device, inspect usage, and restore the installation. Include the web Workbench and the core routing and safety paths below. No automatic publication, account use, paid fallback, notifications, schedules or updates. A smaller feature set must still meet Q185/Q186 for the candidate. Never call a partial package complete.

## How to run the plan

- Start at **H1**. Follow the tables in order; `Needs` lists direct inputs in addition to the phase entry condition. A planning ID is not a new brief number. Reuse accepted evidence against the same contract; implement only the gap. If a row is too large, split by observable outcome in its brief and keep the parent ID.
- One session per slice. Before coding record allowed files, tools, contracts, time/token/cost caps and the positive and refusal test in the owning brief. Default external spend: zero. Require independent review, focused checks, CI and an evidence link before advancing. Record blockers and return conditions under the [selection rules](../work-plan.md#slice-selection-and-parallel-work); serialize shared contracts, migrations, versions and indexes.
- **V** rows collect evidence or decisions, not feature work. Distinguish fixture, build, manual, independent and live results. Live steps are owner-run only under Q187 with explicit route, ceiling, date, model and cost; missing proof stays open. Do not retry uncertain effects. An excluded capability must be unreachable in the candidate, documented and tested as unavailable; otherwise its row blocks.
- At each exit compare the linked briefs and topic checks to actual evidence. WP15 may review another package early; that does not start final sign-off. Gate C needs full WP05–07 plus the P0 checks, D needs WP08–11 and WP12/13 integration, E needs WP14/15 and all prerequisite packages. Record formal exits separately, never infer them from this list.

## 1. Finish chat and first run

Use [Round 33](../round-33-decisions.md) and [Round 25](../round-25-decisions.md). WP18 result history through 5d and the owner proposal run are inputs, not direct tool execution. Reuse the terminal wizards, activation checks and read-only setup notice. Exit with one resumable first project and a policy-bound chat turn.

| ID | Packages (lead first) | Needs | Deliverable and exit test |
|---|---|---|---|
| H1 | [WP18](../packages/WP18-conversations.md) [WP04](../packages/WP04-runtime-tools.md) | 5d | Define model tool requests versus task proposals. Reject malformed, unsupported and out-of-project calls before execution. |
| H2 | [WP18](../packages/WP18-conversations.md) [WP02](../packages/WP02-security-vault.md) [WP05](../packages/WP05-orchestrator.md) | H1 | Run one allowed read through the task dispatcher. Denial, stop, exhausted budget or stale approval must yield zero effects. |
| H3 | [WP18](../packages/WP18-conversations.md) [WP12](../packages/WP12-interface.md) [WP13](../packages/WP13-live-ui-dashboards.md) | H2 | Show approval, denial and confirmed result in history. Reload and cancel without duplicate calls; show unavailable history on read failure and bound/redact receipts. |
| H4 V | [WP18](../packages/WP18-conversations.md) | H3 | Exercise a follow-up across restart, model change and project switch. Retain a scoped live trace for the changed route, not just a successful proposal. |
| S1 | [WP01](../packages/WP01-foundation.md) [WP02](../packages/WP02-security-vault.md) | setup record | Bind deployment, owner, vault and unlock steps to audited commands. Interrupt and resume without repeating initialization or activating early. |
| S2 | [WP01](../packages/WP01-foundation.md) [WP03](../packages/WP03-provider-adapters.md) [WP06](../packages/WP06-quota-failover.md) | S1 | Bind privacy, provider consent, model and budget. Skip leaves restrictive privacy, no route with visible reason, zero paid budget and fallback off. |
| S3 | [WP01](../packages/WP01-foundation.md) [WP08](../packages/WP08-knowledge-memory.md) [WP09](../packages/WP09-extension-manager.md) | S1 | Bind local root, profile copy/inheritance, indexing filters and disabled extensions. Compare manifest dry-run and interactive results; reject remote roots. |
| S4 | [WP01](../packages/WP01-foundation.md) [WP02](../packages/WP02-security-vault.md) [WP05](../packages/WP05-orchestrator.md) | S3 | Apply effective project/profile autonomy and persistent overrides to new work. Audit changes; never bypass isolation, secret, stop or spend limits. |
| S5 | [WP13](../packages/WP13-live-ui-dashboards.md) [WP01](../packages/WP01-foundation.md) | S2 S4 | Expose guarded step writes, review and activation over the shared contract. Reject stale steps and setup after activation; never echo credentials. |
| S6 | [WP12](../packages/WP12-interface.md) [WP13](../packages/WP13-live-ui-dashboards.md) | S5 | Render first-connect resume, new project/profile, review, doctor and optional first task. Compare UI and CLI on partial and completed installs. |
| S7 | [WP01](../packages/WP01-foundation.md) [WP02](../packages/WP02-security-vault.md) [WP03](../packages/WP03-provider-adapters.md) | S6 | Finish read-only doctor coverage for vault, auth metadata, routes, consent and stop. Check strict exit codes, stable IDs and safe remedies without network or writes. |

## 2. Protect dispatch and prove recovery

After the chat and setup path, resolve [security](security.md), [provider](provider.md) and [recovery](orchestration-recovery.md) dependencies before closing C. Pull B1 forward if a chat or setup route needs disclosure enforcement. Exit with a tested refusal path for every effect and comparable recovery traces.

| ID | Packages (lead first) | Needs | Deliverable and exit test |
|---|---|---|---|
| B1 | [WP02](../packages/WP02-security-vault.md) [WP03](../packages/WP03-provider-adapters.md) | Q278 | Classify inputs, default unknown to confidential and intersect disclosure profiles on primary, fallback and resume. Pause on mismatch; keep secrets out of model input. |
| B2 | [WP02](../packages/WP02-security-vault.md) [WP05](../packages/WP05-orchestrator.md) | B1 | Bind stop to the actual grant store. Revoke during dispatch and restart; prove no new effect until authorized release. |
| B3 | [WP04](../packages/WP04-runtime-tools.md) [WP05](../packages/WP05-orchestrator.md) | B2 S4 | Apply steering invalidation and impact budgets beyond the report loop. Exercise isolated real toolchain and MCP paths, CPU/RAM refusal and stale leases. |
| B4 | [WP02](../packages/WP02-security-vault.md) [WP13](../packages/WP13-live-ui-dashboards.md) | S7 | Rotate TLS certificates, document trust installation and test existing/revoked sessions. Preserve durable pairing without re-authentication per Round 32. |
| B5 V | [WP02](../packages/WP02-security-vault.md) [WP04](../packages/WP04-runtime-tools.md) [WP13](../packages/WP13-live-ui-dashboards.md) | B3 B4 | Check phone revocation, two-machine worker identity only, stop and sandbox restore. Reconcile Gate B adapter contracts, smoke and coding/smart-home dry runs; no worker execution implied. |
| C1 | [WP05](../packages/WP05-orchestrator.md) [WP04](../packages/WP04-runtime-tools.md) | B3 | Wire Q275 reversible writes to a production caller. Prove preview, fenced apply, undo and conflict refusal; exercise checkpoint fork through serve without replaying effects. |
| C2 | [WP05](../packages/WP05-orchestrator.md) [WP10](../packages/WP10-telemetry-analytics.md) | C1 | Record Goal, attempt and slot ETA history. Separate active work from waits and suppress unsupported estimates across restart. |
| C3 V | [WP05](../packages/WP05-orchestrator.md) [WP06](../packages/WP06-quota-failover.md) | B3 | Reconcile post-MVP finding 2 against target quota wait, wake and restart. Keep unreproduced cases explicit. Verify scheduler, delegation, controls and drift/stagnation stops. |
| C4 | [WP03](../packages/WP03-provider-adapters.md) [WP06](../packages/WP06-quota-failover.md) | B1 | Expose the opt-in plan quota probe and classify unsupported, unknown and stale readings without treating them as zero. |
| C5 V | [WP06](../packages/WP06-quota-failover.md) [WP03](../packages/WP03-provider-adapters.md) | C3 C4 | Compare real quota, reset and billing payloads with reservations and denial traces. Require separate paid authorization or exclude that route; no live claim from injection. |
| C6 | [WP07](../packages/WP07-context-engine.md) [WP04](../packages/WP04-runtime-tools.md) [WP10](../packages/WP10-telemetry-analytics.md) | B1 B3 | Wire compression compatibility into runner and telemetry. Fall back safely for incompatible models; preserve protected context on rotation and handover. |
| C7 V | [WP07](../packages/WP07-context-engine.md) [WP08](../packages/WP08-knowledge-memory.md) | C6 | Run the five context configurations, compare retrieval, embeddings, ranking and compression on matched tasks. Check rotation, quality, tokens, cost and duration with live labels. |
| C8 V | [WP15](../packages/WP15-integration-release.md) [WP05](../packages/WP05-orchestrator.md) [WP06](../packages/WP06-quota-failover.md) [WP07](../packages/WP07-context-engine.md) | B5 C2 C5 C7 | Review B and C evidence per package, including Q275/Q278, emergency stop and unresolved risks. Return defects to owners; block C on any missing closure. |

## 3. Knowledge, measurement and routing

Use reviewed C contracts while external checks are pending. [Knowledge](context-knowledge.md) precedes [extensions](extensions-migration.md); [telemetry](telemetry.md) must cover WP03–09 before [routing](adaptive-routing.md) is benchmarked. Exit with isolated retrieval and explainable routing against an agreed baseline.

| ID | Packages (lead first) | Needs | Deliverable and exit test |
|---|---|---|---|
| D1 | [WP08](../packages/WP08-knowledge-memory.md) | C7 | Add experience provenance, verification and source invalidation. Unverified or stale experience never influences routing; deletion removes derived access. |
| D2 | [WP08](../packages/WP08-knowledge-memory.md) [WP09](../packages/WP09-extension-manager.md) | D1 | Integrate scoped retrieval with extension activation. Test quarantine, index rebuild, revoked grants and cross-project canaries before loading external content. |
| D3 | [WP09](../packages/WP09-extension-manager.md) [WP04](../packages/WP04-runtime-tools.md) | D2 | Exercise a pinned third-party extension in isolation. Verify install disabled, explicit grant, revoke, rollback and bounded MCP output. |
| D4 | [WP10](../packages/WP10-telemetry-analytics.md) | D3 C6 | Trace WP03–09 from request to effect and recovery. Flag missing evidence, reconcile retries and retain measured, estimated and unknown usage separately. |
| D5 | [WP10](../packages/WP10-telemetry-analytics.md) | D4 | Build workload-class performance records with sample sizes, outcome, cost, retries and confidence. Check sparse data and calibration against held-out outcomes. |
| D6 | [WP10](../packages/WP10-telemetry-analytics.md) [WP13](../packages/WP13-live-ui-dashboards.md) | D4 | Extend project windows to model/provider/task dimensions. Reconcile filters, comparisons and redacted exports against source rows with canaries. |
| D7 | [WP10](../packages/WP10-telemetry-analytics.md) | D4 | Apply retention and deletion to non-event tables and derivatives. Verify opt-in scheduling, bounded cleanup, interruption and disabled defaults. |
| D8 V | [WP11](../packages/WP11-adaptive-router.md) [WP14](../packages/WP14-self-optimization.md) | D5 | Freeze benchmark tasks, quality floors, regression tolerances and baseline measurements before tuning. Keep evaluation tasks separate from training examples. |
| D9 | [WP11](../packages/WP11-adaptive-router.md) | D8 C5 C7 | Rank eligible routes by deterministic rules. Show exclusion reasons and safe no-candidate handling; never override pins, consent, privacy or budgets. |
| D10 | [WP11](../packages/WP11-adaptive-router.md) | D9 D5 | Add empirical ranking, uncertainty, escalation and effort reduction. Compare with rules on matched successes, failures and cold starts; disable losing strategies. |
| D11 | [WP11](../packages/WP11-adaptive-router.md) [WP13](../packages/WP13-live-ui-dashboards.md) | D10 | Return a per-task advisory recommendation with rationale and effort. A manual selection wins and no request is sent by preview. |

## 4. Complete the Linux user journey

Start independent [interface](interface.md) work against stable API shapes only. Exit with the packaged service driving the Workbench, not fixture data. Verify [ETA](eta-display.md) sources before displaying history.

| ID | Packages (lead first) | Needs | Deliverable and exit test |
|---|---|---|---|
| U1 | [WP12](../packages/WP12-interface.md) [WP13](../packages/WP13-live-ui-dashboards.md) | H3 B4 | Close replay gaps on disconnect, cursor expiry and revocation. Keep pending approvals and steering consistent without repeating a command. |
| U2 | [WP04](../packages/WP04-runtime-tools.md) [WP13](../packages/WP13-live-ui-dashboards.md) [WP12](../packages/WP12-interface.md) | C1 U1 | Produce bounded redacted diffs in the service and replay them in the live view. A denied file produces no preview. |
| U3 | [WP13](../packages/WP13-live-ui-dashboards.md) [WP12](../packages/WP12-interface.md) [WP02](../packages/WP02-security-vault.md) | U1 | Bind vault lock/unlock, grants, device and policy controls. Verify masking, confirmation, audit and refusal on revoked sessions. |
| U4 | [WP13](../packages/WP13-live-ui-dashboards.md) [WP12](../packages/WP12-interface.md) | D3 U1 | Bind provider, model, quota, extension, project and profile management. Reject stale writes and show authoritative read-back after changes. |
| U5 | [WP13](../packages/WP13-live-ui-dashboards.md) [WP12](../packages/WP12-interface.md) | C2 C6 D6 | Render context, compression compatibility, subagents, waits, ETA and analytics. Drill down, compare, filter and export without leaking another project. |
| U6 | [WP12](../packages/WP12-interface.md) [WP13](../packages/WP13-live-ui-dashboards.md) | D11 | Show the recommendation in the composer; test override, unavailable estimates and no silent model change. |
| U7 V | [WP12](../packages/WP12-interface.md) | U3 U5 | Run the Round 28 study and visual decision before changing levels. Keep Workbench default; preserve Focus and Control Center presets. |
| U8 | [WP12](../packages/WP12-interface.md) | U7 | Apply decided presentation levels and contextual surfacing. Verify discoverability, reset and no hidden critical control or permission change. |
| U9 V | [WP12](../packages/WP12-interface.md) [WP13](../packages/WP13-live-ui-dashboards.md) | U2 U4 U6 U8 | Check keyboard, zoom, both themes, accessibility, WebKit and desktop parity. Disconnect a running browser over LAN TLS; verify recovery, replay and revocation. |
| U10 | [WP01](../packages/WP01-foundation.md) [WP09](../packages/WP09-extension-manager.md) [WP13](../packages/WP13-live-ui-dashboards.md) | D7 U4 | Complete doctor checks for extension integrity, FTS5, workers/MCP and asset compatibility. A broken installation fails with actionable diagnostics. |
| U11 V | [WP15](../packages/WP15-integration-release.md) [WP08](../packages/WP08-knowledge-memory.md) [WP09](../packages/WP09-extension-manager.md) [WP10](../packages/WP10-telemetry-analytics.md) [WP11](../packages/WP11-adaptive-router.md) [WP12](../packages/WP12-interface.md) [WP13](../packages/WP13-live-ui-dashboards.md) | U9 U10 C8 | Review D coverage, live ranking and retrieval, canaries, retention and interface evidence. Record any missing full-package checks separately from beta eligibility. |

## 5. Additional clients and optimization

Plan the full tracks before final WP15 sign-off. For this proposed Linux cut, rows marked **optional** may move past beta only under the exclusion rule below. They remain in their owning packages. Do not start WP14 before WP08–11 meet their prerequisites.

| ID | Packages (lead first) | Needs | Deliverable and exit test |
|---|---|---|---|
| A1 | [WP17](../packages/WP17-activity-office-achievements.md) [WP13](../packages/WP13-live-ui-dashboards.md) | U1 | Bind the existing Office and achievements projections to live scoped events. Reconnect and replay without duplicate unlocks; test reduced motion and privacy. |
| A2 optional | [WP16](../packages/WP16-mobile-companion.md) [WP13](../packages/WP13-live-ui-dashboards.md) | U1 | Freeze Android contract and shared fixtures. Pair by one-time QR over HTTPS; reject wrong origin and revoked durable sessions without restoring withdrawn re-auth steps. |
| A3 optional | [WP16](../packages/WP16-mobile-companion.md) | A2 | Stream chat, tasks, approvals and stop on Android. Exercise disconnect, denied controls and resync against the same service. |
| A4 optional | [WP16](../packages/WP16-mobile-companion.md) | A3 | Protect stale read-only cache and purge on revocation. Test explicitly enabled self-hosted notifications with no sensitive payload and default off. |
| A5 optional | [WP16](../packages/WP16-mobile-companion.md) [WP17](../packages/WP17-activity-office-achievements.md) | A1 A4 | Verify Office and achievement parity, signed APK build, accessibility, device smoke and CI. No Android support claim without device evidence. |
| O1 optional | [WP14](../packages/WP14-self-optimization.md) | U11 D8 | Version Suggest-only proposals with source, evidence and diff. Prevent auto-adoption and changes to instructions, security or isolation. |
| O2 optional | [WP14](../packages/WP14-self-optimization.md) | O1 | Compare suggestions on held-out tasks; test approve, reject, defer, disable, regression detection and rollback to the prior version. |
| O3 optional | [WP14](../packages/WP14-self-optimization.md) | O2 | Extend checks from skills to project instructions, knowledge and tool guidance. Reject untrusted promotions and demonstrate unchanged authority. |
| X1 optional | [WP09](../packages/WP09-extension-manager.md) | D3 | Stage Git/registry fetching and SDK compatibility tests. Reject unpinned updates, verify provenance and rollback before enabling distribution. |
| X2 optional | [WP11](../packages/WP11-adaptive-router.md) | D10 | Evaluate System 1 assistance against rules and history under identical budgets. Do not ship it on inconclusive results. |

## 6. Build and decide

Use the [release checks](development-release.md) and [WP15 brief](../packages/WP15-integration-release.md). Prepare R1 before parallel packaging or integration work. R1–R11 can prepare evidence; R12 is the beta decision, not final WP15 acceptance.

| ID | Packages (lead first) | Needs | Deliverable and exit test |
|---|---|---|---|
| R1 | [WP15](../packages/WP15-integration-release.md) | U11 A1 H4 | Version the release contract, freeze included routes/platforms and list exclusions. Map every Q185 check and Q186 document to an owner, evidence location and blocker. Define the prior upgrade source and resolve Q284 scope. |
| R2 | [WP15](../packages/WP15-integration-release.md) [WP04](../packages/WP04-runtime-tools.md) | R1 | Run coding, smart-home, SSH and browser end-to-end dry runs on disposable targets. Include denial, cancellation and uncertain-effect reconciliation; inventory required live checks separately. |
| R3 | [WP15](../packages/WP15-integration-release.md) [WP12](../packages/WP12-interface.md) | R1 | Build a locked Linux tarball, CLI, web assets and user systemd unit. Test foreground and user-service starts, clean removal and version mismatch refusal. |
| R4 | [WP15](../packages/WP15-integration-release.md) [WP02](../packages/WP02-security-vault.md) | R3 | Create a consistent encrypted database, artifact and configuration backup. Restore into an empty installation; reject corruption and test vault recovery with schedules off. |
| R5 | [WP15](../packages/WP15-integration-release.md) [WP01](../packages/WP01-foundation.md) | R4 | Upgrade the designated predecessor after backup. Verify migrations, replay and doctor, refuse unsupported downgrade and roll back using old binary plus restore. |
| R6 | [WP15](../packages/WP15-integration-release.md) [WP05](../packages/WP05-orchestrator.md) [WP06](../packages/WP06-quota-failover.md) | R4 | Simulate provider outage, locked vault, storage failure and UI loss. Verify wait/failover, credential wait, read-only refusal and continued headless work respectively under load. |
| R7 | [WP15](../packages/WP15-integration-release.md) [WP01](../packages/WP01-foundation.md) | R1 | Preview a disposable Hermes install read-only, select, validate, import or discard. Preserve provenance and coexistence; no source mutation, copied secrets, active schedules or inherited MCP grants. Bind setup skip. |
| R8 | [WP15](../packages/WP15-integration-release.md) | R2 R5 R6 R7 | Finish Q186 documentation, changelog, ADR links, support limits, risk register, notices, disclosure and contributor checks. Follow the quickstart on a clean host. |
| R9 V | [WP15](../packages/WP15-integration-release.md) [WP02](../packages/WP02-security-vault.md) | R8 | Independent security and architecture reviews of the frozen scope, including sandbox, vault, remote access, restore and migrations. Fix findings in owning packages and recheck affected paths. |
| R10 | [WP15](../packages/WP15-integration-release.md) | R9 | Freeze candidate SHA and prerelease version. Require green CI, license and secret gates, SBOM, provenance, signed artifacts and verified checksums. Reject a tampered copy. |
| R11 V | [WP15](../packages/WP15-integration-release.md) [WP18](../packages/WP18-conversations.md) [WP13](../packages/WP13-live-ui-dashboards.md) | R10 | Install the exact artifact on clean Linux. Repeat setup, chat, approval, isolation, restart, authorized failover and denial, second-device recovery and restore. Capture redacted traces and compare with uninterrupted execution. |
| R12 V | [WP15](../packages/WP15-integration-release.md) | R11 | Issue a dated Go or No-Go against the checklist below with candidate digest, reviewer, evidence links, accepted risks and next blocker owner. Stop before publishing. |

## Beta decision checklist

Use one matrix row per requirement: `ID / scope / owner / build or digest / evidence kind and link / result / residual risk / next action`. A missing, failed or stale required row means **No-Go**. A fix changes the candidate: rebuild and refresh affected evidence, not unrelated live tests.

1. **Scope:** reconcile each non-optional row and all applicable [Round 10](../round-10-decisions.md) checks. Record exclusions before freezing, including a negative test that the excluded path cannot run. Optional Android, optimization, remote extension distribution and assisted ranking are not silently dropped from stable. If included, all their dependencies and tests block beta. No waived core security, recovery or data-integrity checks.
2. **Evidence:** reconcile C8 and U11 findings, setup and chat runs, manual accessibility, release scenarios and live route coverage. A review of a gate can finish with the gate still open only for explicitly excluded scope. A required live check with no authorization blocks the claim, not a reason to run it. Do not equate fixture support with provider support.
3. **Safety:** no open critical/high security finding, critical flaky test, known data loss, project leak, unbounded spend or repeated effect. Independent reviews, migrations, backup and recovery must refer to the candidate or demonstrably unchanged components. Record lesser risks, mitigations and owners.
4. **Distribution:** R10 and R11 pass on the same artifact. Include all Q186 guides and notices, signing verification, rollback instructions and changelog. If there is no previous release, document the first-release decision and test a named predecessor build; that rehearsal is not previous-release proof. An unresolved baseline blocks Go.

## Scope decisions and later work

- **Q284 conflict:** [Round 22](../round-22-decisions.md) Q272/Q284 and the roadmap defer offline mode and portable bundles, while the WP15 brief and release checks list them. At R1 reconcile the documents against the binding decision; do not silently mark either check passed. If brought forward, add separate blocking WP15 tests for local-only operation with zero network and bundle round-trip without secrets or active leases, requiring fresh credentials. Fork/replay safety stays in C1 regardless.
- **After this cut:** finish excluded tracks before applicable full closures. WP15 follows the tarball with Debian/Ubuntu, Fedora/RPM and Arch packages in Q180 order, each with install, upgrade and restore checks; WP12 verifies packaged desktop installers. WP01 role templates need the deferred Q307 catalogue decision. WP18 attachments, branching and voice are outside Q354's first stage. Keep distributed execution, speculative work and remaining P2 items in the roadmap's Later phase.
- **Stable is separate:** close each full brief including WP16/17/18, finish the outstanding gate reviews in order, then complete WP15 and Gate E. A beta Go authorizes neither a stable claim nor publication.
