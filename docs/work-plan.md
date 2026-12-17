# SynapBench work plan

**Plan status: all ten interview rounds decided; WP00 discovery accepted 2026-12-16; WP01 complete (owner accepted 2026-12-16); WP02 complete (owner accepted 2026-12-16; 86 tests and remote CI run 49887301812 passed); WP03 complete (owner accepted 2026-12-16; 115 tests, reproducible provider fixture and remote CI runs 49893055787/49893578241 passed); WP04 complete (owner accepted 2026-12-17 on the approved fixture-only scope and budget; 232 tests and remote CI runs 50003147221/50003574437 passed); WP05 brief created 2026-12-17 and in progress (worker budget/deadline meter slice accepted by owner 2026-12-17 with local gate evidence, passing remote CI run 50044918558 on `06c8196` and CI-record run 50045427702 on `8e1e528`; [host dispatch denial blocking](adr/0032-wp05-dispatch-denial-block.md) verified locally with passing remote CI run 50051947429 on `781f736`, pending owner review; nested durable delegation slots (ADR 0033, contract v7, schema 7) have local gate evidence and passing remote CI run 50056071852 on `4f45c06`, pending owner review; durable verified receipts and checkpoint links (ADR 0034, contract v8, schema 8) have local gate evidence with 323 passing workspace tests and 13 CLI fixture scenarios, passing remote CI run 50068240470 on `8e92030`, and owner acceptance 2026-12-17; competing-write conflict records and explicit promotion (ADR 0036, contract 9, schema 9), owner accepted 2026-12-17 based on 339 passing workspace tests, 14 CLI fixture scenarios and passing remote CI run 50081936318 on `4a32f02`; loop detection with bounded stops (ADR 0037, contract 10, schema 10), owner accepted 2026-12-17 based on 347 passing workspace tests, 15 CLI fixture scenarios and passing remote CI run 50091588254 on `bff4f37`; explicit triggers and scheduling (ADR 0040, contract 11, schema 11) have local fixture evidence and passing remote CI run 50105994645, owner review pending; persistent emergency stop with selective owner release (ADR 0041, contract 12, schema 12), owner accepted 2026-12-17 based on 367 passing workspace tests, 17 CLI fixture scenarios and passing remote CI run 50122907043 on `3509978`; session rotation and provider-change handover (ADR 0042, contract 13, schema 13), owner accepted 2026-12-17 based on 375 passing workspace tests, 18 CLI fixture scenarios and passing remote CI run 50142834406 on `24b497a`).** See the [consolidated roadmap](roadmap.md), [Round 1](round-1-decisions.md) for scope and [Round 2](round-2-decisions.md) for the architecture direction and Apache-2.0 license. This plan sequences the [project brief](agent-harness-project-brief.md); its full acceptance criteria still apply as amended by the round decisions. Nothing here authorizes implementation, live account use or spending.

For provider scope and consent, follow [Round 3](round-3-decisions.md). Experimental routes are in scope for investigation even without official support. The MVP still needs two authorized generative routes. Interface behavior follows [Round 9](round-9-decisions.md).

[WP04 — Runtime and tools](packages/WP04-runtime-tools.md) is complete: the owner accepted its fixture-scoped results on 2026-12-17 (232 passing tests, green local gates, remote CI runs 50003147221 on `10c7e22` and 50003574437 on `12a5f31`), on the approved fixture-only scope and budget. Its read-only fixture, runtime-safety and process-worker slices (dispatch gates, deadline/cancellation fixture evidence and a sandboxed report-worker process with kill deadlines) have local gate evidence and passing remote CI (process-worker slice run 49906610098 on `00c73fb`). The MCP client slice (recorded `2026-07-28` contract, lazy stdio/loopback HTTP fixtures, discovery, brokered auth, deadlines/cancellation, untrusted-content checks, serving disabled) has local gate evidence with 145 passing tests and passing remote CI (MCP slice run 49984928921 on `e377860`). The fixture-only coding and smart-home dry-run slice (policy/approval-gated typed plan, sandboxed worker, allowlisted fixture test command, simulated home state, denial/timeout paths) has local gate evidence with 153 passing tests and passing remote CI (dry-run slice run 49987323074 on `22fe2b5`). The shared WP04/WP05 handoff slice (versioned handover contract, typed workflow DAG validation, required/optional failure semantics, parallel join, bounded concurrency, budget and isolated competing-write conflict review) has local gate evidence with 171 passing tests and passing remote CI (handoff slice run 49990733438 on `0ef2a2f`). The browser tool slice (per-project profile isolation, brokered assisted login, exact upload approval/denial, host identity mismatch, elevation denial, untrusted page content and a sandboxed browser worker) has local gate evidence with 189 passing tests and passing remote CI (browser slice run 49994421535 on `9d7e3ce`). The worker-pool slice (process-wide bounded pool shared across concurrent workflows, live-ticket FIFO deadline/cancellation-aware queue, close semantics, RAII leases, budget requeue and multi-tool isolation) has local gate evidence with 210 passing tests and passing remote CI (pool slice run 49999649462 on `9d310ab`). The shell tool slice (operation/allowlist/token validation, exact approval-scope binding, high-assurance checks, gate ordering, sandboxed shell worker with observed denial probes and sixteen fixture scenarios) has local gate evidence with 232 passing tests and passing remote CI (shell slice run 50003147221 on `10c7e22`). Real toolchain execution beyond fixtures and WP05 persistence/orchestration integration remain carry-forward items; WP05 is in progress (see the [WP05 brief](packages/WP05-orchestrator.md)), gate B package work is complete under the approved fixture-only scope, and none of this authorizes live calls or the MVP demonstration.

## MVP acceptance scenario — recover a coding task remotely

Proposed demonstration: ask the runtime to identify a failing test in a fixture project and cite the relevant line. Allow one read-only tool to inspect a saved test report. This exercises the full recovery path without granting shell access or modifying a real project.

1. Submit the task in project A. Show its ID and progress in the live UI. Deny a request for project B's report and keep its canary out of model input, events and exports.
2. Use an officially supported route to provider A. Record the approved tool result and checkpoint. Close the UI and restart the service after the checkpoint.
3. Inject a documented quota error at the adapter boundary on continuation. Resume the same task through authorized provider B without repeating the completed call. Separately deny fallback and verify the task waits without spending.
4. From a second device, authenticate over TLS to the headless service, reconnect to the same task and replay events. Verify one completed tool call, one final answer citing the correct line and no lost progress. Compare the trace with an uninterrupted run. Label the injected failure separately from live provider evidence.
5. Deny anonymous and revoked clients access to tasks, controls and event streams. Disconnect the remote browser during a running task and verify progress continues. Record the setup procedure and results. A localhost-only demonstration cannot pass the MVP gate.

**Pass condition:** retain a reproducible fixture, expected answer, redacted trace, restart procedure, denial results and usage report. Both providers need authorized live smoke evidence; offline fixtures alone demonstrate only the control flow. If either account is unavailable, report the gap rather than lowering the gate.

## WP00 — Discovery before implementation

Proposed scope: public primary sources, local disposable prototypes and synthetic fixtures only. Write findings under `docs/discovery/`, decisions under `docs/adr/` and experiments under `spikes/`. No credentials, real devices, remote deployment or paid calls. Agree on a time and resource cap before running experiments.

| Order | Output | Evidence required to proceed |
|---|---|---|
| 1a | Provider matrix | Cover the six cloud providers, Ollama, compatible endpoints and Laya/Jev decision routes. Cite dated evidence for API, CLI, third-party authentication rights, refresh, streaming, tools, structured output, usage, limits, resets and terms. Separate experimental Gemini account access from API keys. Distinguish observed behavior, support, permission and unknowns. Shortlist two eligible generative routes. |
| 1b | Reuse and license matrix | For each of the eight reference projects in WP00, identify the upstream source and revision, license, obligations and useful interfaces. Recommend reuse, independent implementation or deferral. Block uncertain reuse. |
| 1c | Threat model | Map project, UI, service, provider, tool and credential boundaries. For each risk name a control and a negative test. Cover malicious tool output, secret exposure, cross-project reads, remote access and duplicate effects. |
| 2a | Recovery prototype | Interrupt before and after checkpoint persistence. Replay events, reconcile a recorded effect and stop on an unknown outcome. Publish commands and observed results. |
| 2b | Provider prototype | Exercise two candidate adapter contracts with fixtures for streaming, a tool call, 429, unknown reset and exhausted budget. Document what still needs live proof. |
| 2c | Isolation prototype | Attempt a forbidden project read and pass a secret canary through the redaction boundary. Verify denial and inspect stored and exported data. |
| 2d | Storage and replay | Interrupt SQLite/WAL transactions around commit. Verify state and events agree, restore a backup and resume SSE from a saved cursor without gaps or duplicate display. |
| 2e | Deployment and privacy | In isolated local fixtures, exercise all four setup modes. Check owner enrollment, remote TLS, revocation, refusal of unauthorized clients and absence of unexpected outbound traffic. Defer real second-device verification to the MVP. |
| 2f | Linux UI feasibility | Compare a disposable Tauri/WebKit harness with a browser using the same streaming fixture. Test long virtualized lists, highlighting, diffs, resizing, shortcuts, terminal rendering and Monaco versus CodeMirror. This is not the WP12 product UI. |
| 3 | Decision review | Compare the Round 2 direction with observed results. Record exceptions and trade-offs, including worker isolation, resource use and mandatory dependencies. Obtain approval or document blockers before WP01. |

Run 1a–1c independently. Use their findings to constrain the prototypes. Reject a candidate that cannot satisfy the security or recovery criteria. Do not select a provider solely because a subscription exists.

## Security acceptance checks

Apply [Round 4](round-4-decisions.md) across the entire execution path. These checks are planned, not completed.

- WP00/WP02: Compare Linux isolation profiles in disposable fixtures. Remove a required isolation capability and verify refusal. Test scoped unattended access, vault lock, rotation and encrypted restore. Scan prompts, logs, checkpoints, exports and telemetry for synthetic secrets.
- WP02/WP04: Alter a target after approval, revoke a grant before execution and submit an unrelated project's credential reference. Require denial with no external action. Confirm a locked credential causes a visible wait, not repeated calls.
- WP04/WP09: Feed untrusted instructions through browser, plugin and MCP fixtures. Verify no file transfer or privilege increase. Test browser profile separation, assisted login, host identity mismatch and elevation denial.
- WP05/WP06: Revoke a grant between checkpoint and recovery. Confirm neither a subagent nor a replacement provider inherits stale authority. Trigger emergency stop without a model; verify containment, preserved evidence and reconciliation before further execution.
- WP08/WP13: Probe cross-project search, artifacts and audit access. Verify remote session revocation, critical-action reauthentication, scoped dashboard controls and redacted exports.
- WP15: Independently review cryptography, sandboxing and the remote boundary. Exercise every emergency-stop entry point and recovery on workstation and headless deployments.

## Provider acceptance checks

- WP03: Test six cloud contracts, Ollama, a configurable compatible endpoint, distinct Laya and Jev decision contracts and experimental Gemini account fixtures. Simulate expiry and revocation without paid substitution.
- WP03/WP11/WP13: Add a model to a fixture catalog. Verify a single prompt across repeated refreshes and restart, no calls before consent, persistent decline, later opt-in and unchanged project, pinning and spending constraints.
- WP06: Race concurrent reservations against one budget. Exercise unknown resets, bounded waits, pinned routes, disallowed providers, transient outages and safe resumption. Verify no overspend or repeated tool effect.
- WP11: Compare System 1 routing against rules with identical workloads. Test ambiguous scores, unavailable services and local-only projects. Report validated task success, total cost and latency.

## Orchestration and recovery acceptance checks

The [WP05 durable verified receipts and checkpoint links slice](packages/WP05-orchestrator.md#accepted-slice--durable-verified-receipts-and-checkpoint-links) was accepted by the owner on 2026-12-17 under [ADR 0034](adr/0034-wp05-verified-delegation-evidence.md) based on local fixture evidence (contract 8, schema 8; 323 passing workspace tests, 13 CLI fixture scenarios) and passing remote CI run 50068240470 on `8e92030`. The [WP05 competing-write conflict records and explicit promotion slice](packages/WP05-orchestrator.md#accepted-slice--competing-write-conflict-records-and-explicit-promotion) was accepted by the owner on 2026-12-17 under [ADR 0036](adr/0036-wp05-competing-write-conflicts.md) based on local fixture evidence (contract 9, schema 9; 339 workspace tests across 38 suites, 14 CLI fixtures) and passing remote CI run 50081936318 on `4a32f02`. The [WP05 loop detection with bounded stops slice](packages/WP05-orchestrator.md#accepted-slice--loop-detection-with-bounded-stops) was accepted by the owner on 2026-12-17 under [ADR 0037](adr/0037-wp05-loop-detection.md) based on local fixture evidence (contract 10, schema 10; 347 workspace tests across 39 suites, 15 CLI fixtures) and passing remote CI run 50091588254 on `bff4f37`. The WP05 [explicit triggers and scheduling slice](packages/WP05-orchestrator.md#current-slice--explicit-triggers-and-scheduling) was approved for implementation by the owner on 2026-12-17; local fixture evidence is recorded in the brief; remote CI run 50105994645 passed and owner review is pending. The WP05 [persistent emergency stop and selective owner release slice](packages/WP05-orchestrator.md#accepted-slice--persistent-emergency-stop-with-selective-owner-release) was accepted by the owner on 2026-12-17 under [ADR 0041](adr/0041-wp05-emergency-stop.md) based on local fixture evidence (contract 12, schema 12; 367 workspace tests across 41 suites, 17 CLI fixtures) and passing remote CI run 50122907043 on `3509978`. The [WP05 session rotation and provider-change handover slice](packages/WP05-orchestrator.md#accepted-slice--session-rotation-and-provider-change-handover) was accepted by the owner on 2026-12-17 under [ADR 0042](adr/0042-wp05-session-handover.md) based on local fixture evidence (contract 13, schema 13; 375 workspace tests across 42 suites, 18 CLI fixtures) and passing remote CI run 50142834406 on `24b497a`. The next WP05 package item is WP06/WP07 handover. Gate C stays open.

Apply [Round 5](round-5-decisions.md) to work that spans sessions, attempts and workers; [Round 12](round-12-decisions.md) adds unbounded waits for model clarification questions. These are planned tests, not execution results.

- WP00/WP01: Interrupt a fixture service after a simulated remote effect succeeds but before local confirmation. Prove a single effect after recovery. Withhold authoritative read-back and require reconciliation without blind replay. Verify state and event history agree.
- WP04/WP05: Reject a cycle, isolate optional failures, join parallel branches and enforce delegation depth, budget and concurrency. Race two writers against the same file and retain both changes for conflict review. Reject a success claim without evidence.
- WP05/WP06: Restart with eligible, paused, stopped, cancelled and blocked tasks. Test each wait reason, stale leases, expired approvals and revoked grants. Verify only eligible work resumes. Steer during execution and invalidate only affected steps and approvals.
- WP05/WP07: Rotate sessions and change providers mid-task. Verify task identity, evidence and pending effects survive. Test a retry and fresh attempt without repeating confirmed operations.
- WP05/WP10: Use a simulated clock and synthetic events to test duplicate triggers, daylight-saving transitions, missed runs, deadlines and cancellation. Verify no idle model calls. Compare a healthy long build with repeated identical failures and enforce a bounded stop.
- WP05/WP13 (Round 12): Pose a clarification question from a fixture model and advance the injected clock past any configured timeout. Verify the task stays in the persisted waiting-input state across restart and disconnect with no automatic timeout, default answer, denial or inferred approval, and resumes only on an owner answer, steer or cancel. Advance the same clock on an approval request to verify its fail-closed expiry is unchanged.
- WP13/WP15: With emergency stop active, restart the service and host. Confirm no task, schedule or model call starts. Release as owner, select one eligible task and verify all others remain halted. Compare the recovery report with the journal.

## Context and knowledge acceptance checks

Use the [Round 6 policy and benchmark matrix](round-6-decisions.md) and [Round 12](round-12-decisions.md) for provider-neutral context storage. The following are planned tests, not measured savings.

- WP00/WP07: Evaluate reuse and licenses for filters and compression. Feed unknown formats, a late failure after repetitive successes and a warning inside a long log. Preserve exact diagnostic evidence and recover the redacted source range without rerunning the command. Report expired references honestly.
- WP05/WP06/WP07: Trigger a fourth semantic compression request after three passes. Verify rotation, not another compression. Preserve task identity, pending approvals, failed checks and uncertain effects. Revoke a grant between sessions and verify that the handover cannot restore it. Test a replacement model too small for protected context.
- WP07/WP08: With a local-only project, verify no external compression, embedding or ranking requests. Test stale cache invalidation after changed instructions. Confirm a repeated project preference remains scoped unless explicitly promoted.
- WP03/WP06/WP07 (Round 12): Persist context for a task, switch to a different authorized provider and model mid-task, and continue from the stored provider-neutral context with no dependence on provider session IDs, caches or reasoning handles. Verify a missing provider cache still permits continuation and that lossy provider-specific content is recorded, not fabricated.
- WP08: Change branches and worktrees, rename and delete sources, then rebuild the index. Check exact symbols, current citations, exclusions and negative cross-project probes with semantic search disabled and enabled.
- WP10/WP13: Compare the inspector with redacted request evidence, including cache and rotation events. Distinguish estimated tokens from provider reports. Verify hidden data stays out of UI and exports.
- WP07/WP08/WP11: Run the five configurations against matching fixtures as features become available. Start with deterministic and compression baselines in WP07; finish retrieval and adaptive comparisons later. Report total resources per validated success and quality regressions. Reject savings claims based solely on token reduction.

## Adaptive routing and optimization acceptance checks

Use [Round 7](round-7-decisions.md) to separate runtime selection from changes to future behavior. These are planned tests. Suggest is the default; no experiment, paid call, background job or cross-project sharing is authorized by this plan.

- WP10/WP11: Compare rules, System 1 assistance and historical ranking on matched workloads. Inject sparse and stale observations, a provider outage and a correct policy denial. Verify attribution, uncertainty and hard exclusions before scoring. A strong score must not override a pin, unapproved model, privacy restriction or depleted budget.
- WP08/WP10/WP14: Use synthetic projects with identifying canaries. Test opt-out, one-sided consent, strict isolation, missing thresholds, small groups, permitted aggregates and deletion. Check exported fields and whether excluded projects influence routing. Never retrieve another project's records.
- WP09/WP14: Derive a project skill from successful fixtures and propose a local variant of an imported skill. Verify provenance, license, diff, original integrity and no activation without approval. Test instruction coverage after a proposed cleanup.
- WP11/WP14: Compare validated success, quality, time and total resources including retries and optimization overhead. Exhaust the optimizer budget and verify evaluation stops. Test a new workload outside the proposal's source examples and prohibit live side-effect replay.
- WP13/WP14: Demonstrate Suggest without writes to target configuration. Review, defer, reject and separately authorize a reversible change. Inject a regression and verify rollback preserves subsequent edits and revoked permissions. If revisions conflict, contain the affected behavior and request review. Check dashboard history against actual evidence.

## Extension and migration acceptance checks

Apply [Round 8](round-8-decisions.md). Local management is an MVP requirement; Git installation, registry services, SDKs and migration are separate increments. An import target is not a verified compatibility claim.

- WP00/WP04: Check applicable MCP specifications and upstream formats against versioned sources. Exercise both client transports, negotiation, invalid schemas, timeout and cancellation with isolated fixtures. Confirm serving is disabled and unrelated servers never connect.
- WP02/WP08/WP09 (MVP): Install a local skill disabled, inspect its requests, activate for project A, load it only on demand and disable it. Verify no script executes on import or instruction load, no access from B and no residual tool availability after revocation. Test core operation with no extensions.
- WP09: Test Git pins, lockfile reproduction from cache, missing dependencies, tampered packages, blocked versions, worker failure and rollback. Ensure a permission increase blocks activation until reviewed and rollback cannot restore revoked access. Test update notifications without automatic installation.
- WP05/WP09: Exercise hook recursion, cancellation, budgets and dry runs. Run a parameterized workflow with parallel steps, a checkpoint and a required approval through the existing orchestrator. Verify no duplicate dispatch on restart.
- WP09/WP13: Stage registry, SDK and developer-mode checks separately. Test offline operation, public browsing without an account, provenance display, isolated sample packages and no real credentials. Report compatibility by component and version.
- WP15: Use a disposable Hermes fixture. Compare source contents before and after preview, selective import, discard and successful completion. Verify no secret transfer, no automatic schedule activation, no project leakage, renewed MCP authorization and a report of unsupported items.

## Interface acceptance checks

Apply [Round 9](round-9-decisions.md). These are planned checks; the three UI concepts have not been produced.

- WP12: Present three distinct interactive concepts using one representative scenario set (a simple question, a multi-file coding task with an approval, and a multi-agent goal). Obtain the owner's choice before building the product shell. Verify one shared design system, desktop and web parity and layout presets that do not alter permissions.
- WP12/WP13: Test keyboard-only operation, focus visibility, screen-reader announcements during streaming without per-token chatter, zoom, contrast in both themes and reduced motion. Confirm Esc never cancels a task and that hidden reasoning is never rendered.
- WP13: With a running task, scroll up during streaming and verify position is retained, expansion is anchored and jump-to-latest works. Disconnect and reconnect a second client; confirm replay without duplicates, preserved drafts and no automatic resubmission of uncertain commands.
- WP13: Steer a running task from the composer and verify it differs from starting a new task. Change model scope at each level and verify pinned tasks are unchanged. Open the approval inbox and confirm reading a request does not authorize it.
- WP02/WP13: On mobile width, verify conversation, approval, steering and emergency-stop flows with the same authorization as desktop. Confirm remote interactive terminal access requires the separate authorization from Round 4.

### Mobile companion acceptance checks (Round 13, planned — not results)

Package placement: WP16 (Round 14 Q218, planned; no brief or budget yet). These checks are planned, not executed.

- Mobile companion (Q208/Q213): Run the React Native/Expo client against the recorded fixture API; verify the conversation-first single-column shell, bottom navigation to Tasks and approval inbox, always-reachable emergency stop, sheet inspector and full-screen read-only code/diff; verify Round 11 palette/typography/status rules apply through the app's own components and that no web-shell component is imported.
- Mobile companion (Q209): Point the app at a plaintext remote URL and verify refusal; verify a TLS connection works through an owner-provided reverse proxy and through a private-network/VPN endpoint with no relay service and no unexpected outbound requests.
- Mobile companion (Q210): With the optional UnifiedPush/ntfy endpoint unconfigured, verify no notification registration or outbound push traffic; enable a self-hosted endpoint and verify payloads carry no task content, secrets or approval parameters, and that disabling it removes the registration.
- Mobile companion (Q211): Exercise new task/conversation, streaming, task list/status summary, approval inbox with explicit confirmation, steering, pause/resume/stop/cancel, emergency stop, project switcher and model/effort selection with the same authorization as desktop; verify excluded management views and remote terminal/browser controls are absent or unavailable.
- Mobile companion (Q212/Q214): Verify QR enrollment sends the one-time token in `X-Enrollment-Token` and never in a URL, with per-device cookie/CSRF/Origin enforcement; verify critical actions fail closed without the decided replacement reauth and that passphrase reentry is not offered. Verify the read-only cache is labelled stale when disconnected, holds no secret material, clears on sign-out/revocation, preserves drafts, queues no offline commands and shows explicit not-sent/unknown state.

### Mobile companion acceptance checks (Round 14, planned — not results)

- Mobile companion (Q215): Register a platform passkey on Android during pairing; verify a critical R3/R4 action requires a fresh WebAuthn assertion inside 120 s bound to the device session and action, and that passphrase re-entry is not offered. Verify missing, stale, wrong-action, wrong-session and replayed assertions fail closed and the action stays blocked. Verify local biometric unlock alone is rejected as server proof.
- Mobile companion (Q216/Q217): Build and install an Android development/prebuild APK on the Linux host with Android SDK/JDK; verify no iOS build target, APNs path or cloud build service is configured or claimed.
- Mobile companion (Q218/Q219): Verify the shared token source yields identical semantic roles and values for web and React Native, generated API/event types match the contract version, and the shared replay-cursor fixtures (no gaps, no duplicates, tampered/cross-project fail closed) pass on both clients; verify the drift check fails on a deliberate mismatch.
- Mobile companion (Q220): With UnifiedPush enabled, verify default notifications fire only for approvals, clarification questions, task completion/failure and emergency-stop changes; verify category, quiet-hours and per-project controls are honoured, payloads contain no task content, secrets or approval parameters, and a deep link resolves only after authenticated fetch.

### Mobile companion acceptance checks (Round 15, planned — not results)

- Mobile companion (Q221/Q222): Register a platform passkey on Android; verify every assertion requires user verification, a paired device session and the action context, and that a synced credential alone on another device cannot act. Verify passkey operations work on the canonical HTTPS origin and a second hostname is rejected or redirected; document and test hostname change requiring re-pairing.
- Mobile companion (Q223): Verify the emergency-stop control stops execution after hold plus confirmation sheet with no fresh reauthentication; a single tap does not stop; releasing emergency stop requires owner confirmation and a fresh passkey assertion and fails closed without it.
- Mobile companion (Q224): Verify the app lock is on by default on a supported device, can be opted out, gates cached content, never counts as server reauthentication and stores no secret material.
- Mobile companion (Q225): Verify a WP16 brief approved by the owner exists before any implementation; verify the first slice is fixture-backed only and explicitly blocks implementation until the WP02 passkey amendment and versioned product API/event-stream contract exist.
- Mobile companion (Q226): Re-run the study check (`check-mobile-study.cjs`) and confirm the three lettered layouts still render at 1280 px and 390 px with no external requests; record the owner's letter choice separately and keep study tokens out of the shell token gate.

### Mobile companion acceptance checks (Round 16, planned — not results)

- Mobile companion (Q227): In the WP16 fixture-backed slice, verify the Quiet compact layout: conversation-first single column, slim project/state header, compact approval card opening a review sheet, collapsed activity rows, bottom navigation to Tasks and Approvals badge, always-reachable hold-to-stop, and full-screen read-only code/diff. Verify shared token roles match the web shell and that no web-shell React component is imported. Real contrast, accessibility and device checks remain for the slice gate.

## Delivery sequence

## Telemetry measurement requirements

Follow [Round 10 Q190](round-10-decisions.md). These are planned measurements, not collected results.

- Record input, output, reasoning, cache-read, cache-write and uncached tokens, cache hits, hit rate, time to first token, stream and total latency, output tokens/s and reasoning tokens/s where separable.
- Record runtime for every task, attempt, phase, tool call, subagent, workflow step, compression, retrieval and classification call, plus waiting time by reason and queue time.
- Record requested versus effective effort and note whether a reasoning summary exists. Never store hidden chain-of-thought content.
- Label every value as measured/provider-reported, calculated or estimated. Keep cost pricing snapshots and distinguish actual from estimated spend.
- Keep metrics project-scoped, redacted and exportable, with configurable retention and deletion. Default collection excludes prompt and raw-output bodies.

## Development and release acceptance checks

Follow [Round 10](round-10-decisions.md). These checks apply from WP01 onward and at WP15.

- WP01: Create a package brief from the template before work starts. Verify CI blocks a failing lint, test, license or secret-scan check, rejects a live provider call in default CI and accepts a DCO-signed Conventional Commit.
- WP01/WP04/WP06: Run fixture-provider faults (429, exhausted quota, unknown reset, timeout, partial stream, malformed response) and deterministic time/DST tests. Confirm no wall-clock sleeps drive scheduler or quota tests.
- WP02/WP08/WP09: Fail a security canary test, a cross-project probe and a revoked-grant test; all must block the gate. Run parser and redaction fuzz/property checks.
- WP12/WP13: Run automated accessibility checks, keyboard-only review, both themes and a Linux WebKit smoke test. Quarantine one non-critical flaky test with an owner; verify release stays blocked when a critical test flakes.
- WP15: Build packages, sign artifacts, generate SBOM and verify checksums. Upgrade from the previous release with backup and restore; demonstrate refused downgrade without restore. Confirm release gates from Q185 and documentation set from Q186 are present.
- WP00: Record the discovery budget before starting. Record actual time, token and cost use per package and label estimates separately.

The original gates describe **full package completion**. The proposed MVP uses only the required parts of those packages, in dependency order. Track remaining work separately. A partial dependency permits only a reviewed integration against its agreed contract, not full package sign-off.

| Gate | MVP work | Full gate exit |
|---|---|---|
| A | WP00 discovery, then WP01 contracts, migrations, event replay and CI. Start WP12 mockups after discovery and WP10 trace design with WP01. | Approve discovery findings and reproduce build, migration and replay in CI. |
| B | WP02 authenticated remote access, TLS, project policy, broker and approvals → WP03 two adapters → WP04 one read-only tool. | Complete vault, sandbox and restore tests, six adapter contracts, authorized smoke tests and coding and smart home dry runs. |
| C | WP05 persistent task and restart → WP06 controlled failover. Agree on the handover contract before parallel WP07 work. | Verify subagents, scheduler, task controls, quota exhaustion, recovery, compression benchmark and session rotation. |
| D | Validate WP08 project isolation before the WP09 local management slice. Integrate WP10 trace and WP13 live task view with the selected WP12 shell. Run the MVP demonstration before expanding provider and feature coverage. | WP08 isolated retrieval → WP09 extensions. Finish WP10 instrumentation across WP03–09. Benchmark WP11 routing after WP03, WP06, WP07 and WP10. |
| E | No self-optimization or release packaging required for the demonstration. | WP14 after WP08–11: prove regression detection and rollback. WP15 after all other packages: independent security and architecture reviews, end-to-end scenarios, install, upgrade, restore and release documentation. |

**UI track:** the owner [selected Workbench](packages/WP12-interface.md#owner-decision-2026-12-17) as the default. Keep Focus and Control Center as optional presets. The owner approved the [WP01-backed shell slice scope and acceptance tests](packages/WP12-interface.md#shell-slice--workbench-shell-over-wp01-contracts) on 2026-12-17; sub-slice 1 (stack and editor validation, [ADR 0035](adr/0035-wp12-shell-stack-and-editor-validation.md)) is complete and awaits owner review; next sub-slice is the design system and shell structure. Build against WP01 contracts. Integrate WP13 incrementally as APIs stabilize; finish only after WP04–10 and WP12. Verify desktop and web reconnect, accessibility, controls and all management views before release.

## Decisions to resolve

- Before discovery: agree on the prototype budget and define the permitted test environment.
- During discovery: validate remote deployment and authentication options, third-party licensing obligations and the eligible provider pair. Confirm stack only after the prototypes.
- Before live testing: identify authorized accounts and explicit cost ceilings. Before optimization: agree on benchmark tasks, quality thresholds and baseline measurements.

For each package, record scope, dependencies, permitted tools and files, budget, acceptance checks, actual results, unresolved risks and reviewer. Compare quality, duration, tokens and cost per successful task against the baseline. Do not claim savings from fewer calls alone.
