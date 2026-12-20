# Architectural decision records

| ADR | Decision |
|---|---|
| [0001](0001-independent-runtime.md) | Run SynapBench independently of agent CLIs and UI clients |
| [0002](0002-state-and-events.md) | Commit current state and event history together |
| [0003](0003-runtime-enforced-authority.md) | Enforce authority in the runtime, not in model instructions |
| [0004](0004-task-recovery.md) | Recover tasks independently of sessions and external effects |
| [0005](0005-context-authority.md) | Rebuild context from authoritative sources |
| [0006](0006-optimization-authority.md) | Separate runtime choices from persistent changes |
| [0007](0007-extension-lifecycle.md) | Separate extension installation, activation and execution |
| [0008](0008-workspace-presets.md) | One interface with selectable workspace presets |
| [0009](0009-experimental-harness-oauth.md) | Allow opt-in experimental harness-emulation OAuth with accepted terms risk |
| [0010](0010-worker-isolation-fail-closed.md) | Require fail-closed Linux worker isolation without a container dependency |
| [0011](0011-runtime-dependency-budget.md) | Keep mandatory runtime dependencies confined to Rust, SQLite and the desktop toolkit |
| [0012](0012-ui-resource-measurement.md) | Measure release UI resource use before claiming the desktop shell fits |
| [0013](0013-third-party-reuse-boundaries.md) | Bound third-party reuse to licence-clear, runtime-fit components |
| [0014](0014-wp02-vault-and-audit.md) | Use XChaCha20-Poly1305 with Argon2id and a hash-chained audit log for WP02 |
| [0015](0015-wp03-provider-contract.md) | Gate provider calls through fixture transports, persisted consent and advice-only decision routes |
| [0016](0016-wp04-dispatch-safety-boundary.md) | Gate WP04 tool dispatch on revalidated approval, credential grants and an injected-clock deadline |
| [0017](0017-wp04-process-worker-boundary.md) | Run the read-only report worker as a sandboxed child process with kill deadlines |
| [0018](0018-wp04-mcp-client-boundary.md) | Bound the WP04 MCP client to the recorded 2026-07-28 revision |
| [0019](0019-wp04-dry-run-workers.md) | Gate fixture-only dry runs through policy, approval and sandboxed workers |
| [0020](0020-wp04-wp05-handoff-boundary.md) | Agree a versioned WP04/WP05 handoff contract and exercise workflow semantics in the runtime fixture |
| [0021](0021-wp04-browser-tool-boundary.md) | Exercise the WP04 browser tool boundary with isolated profiles, brokered login and sandboxed page reads |
| [0022](0022-wp04-worker-pool-boundary.md) | Bound WP04 worker processes with a shared, admission-checked pool |
| [0023](0023-wp04-shell-tool-boundary.md) | Gate WP04 shell tools through a compiled allowlist, exact approvals and a sandboxed worker |
| [0024](0024-wp05-persistent-queue-and-lease-boundary.md) | Persist the WP05 task queue, fenced leases and versioned checkpoints before orchestration |
| [0025](0025-wp05-steering-and-authority-revalidation.md) | Record steering invalidations and revalidate authority against WP02 stores |
| [0026](0026-wp05-fixture-delegation-admission.md) | Verify local delegation admission and evidence before worker integration |
| [0027](0027-wp05-fenced-delegation-ledger.md) | Fence durable delegation slots to the active parent attempt and lease |
| [0028](0028-wp05-interrupted-delegation-reconciliation.md) | Reconcile interrupted delegation slots only from trusted host outcome |
| [0029](0029-wp05-delegation-join-blocking.md) | Block parent tasks on required delegation joins without settling slots |
| [0030](0030-wp05-delegation-dispatch-authority.md) | Revalidate live WP02 authority before durable delegation dispatch |
| [0031](0031-wp05-worker-budget-deadline-meter.md) | Enforce worker token, cost and deadline limits through a host-owned meter |
| [0032](0032-wp05-dispatch-denial-block.md) | Block a parent on denied host dispatch |
| [0033](0033-wp05-nested-delegation-slots.md) | Persist nested delegation slots under one parent fence |
| [0034](0034-wp05-verified-delegation-evidence.md) | Retain verified delegation evidence separately from checkpoint text |
| [0035](0035-wp12-shell-stack-and-editor-validation.md) | Validate the shared UI stack and choose CodeMirror 6 for editor and diff views |
| [0036](0036-wp05-competing-write-conflicts.md) | Persist competing-write conflict records and require explicit candidate promotion |
| [0037](0037-wp05-loop-detection.md) | Detect repeated step outcomes durably and enforce bounded loop stops |
| [0038](0038-mobile-companion-react-native.md) | Build the mobile companion as a separate React Native/Expo client |
| [0039](0039-mobile-passkey-reauth.md) | Use platform passkeys for mobile critical-action reauthentication |
| [0040](0040-wp05-triggers-scheduler.md) | Persist explicit triggers and evaluate due schedules deterministically |
| [0041](0041-wp05-emergency-stop.md) | Persist a global emergency stop with selective owner release |
| [0042](0042-wp05-session-handover.md) | Persist versioned session rotation and provider-change handover |
| [0043](0043-wp05-eta-values.md) | Derive and persist source-labelled ETA values from recorded bounds |
| [0044](0044-wp06-quota-failover-engine.md) | Persist a quota ledger, waiting-for-quota state and failover explanations over a deterministic fixture evaluator |
| [0045](0045-wp06-failover-integration.md) | Wire failover gates over live WP02 authority, durable quota state and atomic decision+action records |
| [0046](0046-wp06-route-policy-scopes.md) | Enforce route-scope policy, pinned-change approvals and stored consent/constraints with durable route explanations |
| [0047](0047-wp06-health-clock-gates.md) | Record persistent route faults, explicitly configured active health checks and forward-only clock/DST gates |
| [0048](0048-wp06-telemetry-boundary.md) | Emit labelled quota and cost telemetry evidence into the durable event stream |
| [0049](0049-wp07-context-engine.md) | Add deterministic context filters, retained redacted artifacts, budget pressure and the rotation engine |
| [0050](0050-wp07-context-continuation.md) | Wire provider-neutral context continuation and combined rotation-plus-handover through the session handover contract |
| [0051](0051-wp07-compression-profiles.md) | Add deterministic compression-candidate evaluation, local-only safety and four-scope context profiles with narrowing precedence |
| [0052](0052-wp07-cache-inspector.md) | Order stable context before volatile data, label provider cache controls, and expose the authorized read-only context inspector with manual-rotation visibility |
| [0053](0053-wp07-five-configuration-benchmark.md) | Run the five Q93 benchmark configurations over twelve labelled fixtures and refuse savings claims resting on token reduction alone |
| [0054](0054-wp08-project-knowledge-index.md) | Add project knowledge records, a project-scoped deterministic index and scope-first retrieval with exclusions, invalidation, flags and approval-bound preference promotion |
| [0055](0055-wp08-branch-worktree-scopes.md) | Key the derived project index, state and exclusions by branch/worktree scope, add on-demand freshness, scope listing and pruning, a sixth unresolved-contradiction flag and an injected deterministic semantic scorer boundary |
| [0056](0056-wp08-memory-lifecycle.md) | Add memory kinds, durable preference capture, approval-bound global promotion, sensitive-entry restriction with review resolution and quarantine review for WP08 scope item 3 |
| [0057](0057-wp08-retention-boundary.md) | Add per-project retention policies and purge, authorization-gated project deletion, redacted export with append-only audit, opt-out and one-sided consent settings and the aggregate-only cross-project boundary for WP08 scope item 4 |
| [0058](0058-wp08-telemetry-boundary.md) | Add append-only project-scoped index and retrieval telemetry observations, bounded listings, an uncapped checked summary, explicit pruning, the fixed semantic-backend status probe and parser/redaction fuzz and cross-project gates for WP08 scope item 5 |
| [0059](0059-wp12-design-system-shell.md) | Add the shared WP12 design system and shell structure with semantic palette tokens, custom-accent AA checks, permission-neutral layout presets, restored panel state, configurable shortcuts, typed WP01 fixture event binding and grouped activity |
| [0060](0060-wp12-fixture-replay-binding.md) | Add the WP01-backed read-only fixture replay binding with HMAC-SHA256 signed cursor verification, binding/future/retention checks, gap-free duplicate-free replay and visible fail-closed resync states for WP12 shell sub-slice 3 |
| [0061](0061-wp12-desktop-web-parity.md) | Add the WP12 Tauri 2 / WebKitGTK desktop wrapper over the shared UI bundle, the shared parity smoke driver for desktop and Chromium, the env-gated local smoke hook and the labelled release size, startup, memory and responsiveness measurements for WP12 shell sub-slice 4 |
| [0062](0062-wp12-accessibility-ci-hardening.md) | Add the WP12 control-boundary contrast token, rendered-DOM contrast and accessibility hardening checks (keyboard-only walkthrough, grouped announcements, 200 % zoom, status not colour alone) and the fail-closed flake quarantine policy and CI gate for WP12 shell sub-slice 5 |
| [0063](0063-wp12-shared-task-views.md) | Add the WP12 read-only shared task views (list, board with fixed status stages and explicit unknown column, timeline ordered by recorded events) and the shared task-detail inspector over the fixture task graph |
| [0064](0064-wp12-eta-presentation.md) | Add the WP12 source-labelled ETA presentation (one local clock time on the 5-minute grid with `ca.` wording, reasons instead of values while waiting/paused/stopped/blocked, separate known quota reset, inspector-only advisory agent hint, client-side countdown) over recorded `eta_updated` events and the Rust-generated golden payload file |
| [0065](0065-wp09-extension-registry.md) | Add the WP09 first slice: strict extension manifest and `SKILL.md` frontmatter validation, package integrity and permission-set digests, the install-disabled registry with permission reviews, scoped lazy activation of declarative skills with narrower-cannot-weaken resolution, the metadata-only catalog, instruction loader, exposure projection, append-only audit and project-scoped isolation over migration `0026_extensions.sql` |
| [0066](0066-wp09-lockfile-rollback.md) | Add the WP09 second slice: strict project lockfile and revision digest, offline package cache and cache-only reproduction, dependency closure refusals, host-recorded blocked versions, read-only upgrade preview with exact permission differences, explicit update notifications without installation and append-only rollback that cannot restore revoked access over migration `0027_extension_lockfile.sql` |
| [0067](0067-wp09-executable-workers-mcp.md) | Add the WP09 third slice: worker eligibility and strict worker-run/MCP registration validation in the pure extension crate, the WP04 supervised worker boundary with cleared environment, bounded input/output, sandbox probes and injected-clock timeout/cancellation, brokered credential checks without secret storage, lazy project-scoped MCP registration, health and tool calls through the WP04 MCP client with digest-only output records, audit extension and fail-closed schema gate over migration `0028_extension_workers.sql` |
| [0068](0068-wp09-hooks-templates-workflows.md) | Add the WP09 fourth slice: declarative `hook`, `agent_template` and `workflow_template` activation with matching entry points, deterministic restriction-only hook evaluation with timeout/failure/idempotency/budget/recursion/dry-run and append-only history, descriptor-only agent template instantiation without persistent workers or tasks, parameterized declarative workflows with bounded subworkflow expansion, parallel dispatch, retries, approval waits through WP05/WP02 and checkpoints over the existing orchestrator primitives with no duplicate dispatch after restart, audit extension and fail-closed schema gate over migration `0029_extension_hooks_workflows.sql` |
| [0069](0069-wp09-provenance-registry-telemetry.md) | Add the WP09 fifth slice: per-component compatibility assessments with worst-label aggregation and installed-digest binding, provenance and seven trust classes with revocations and advisories forcing quarantined denial, host-scoped offline registry catalog entries and SDK descriptors, project-scoped developer-mode sessions/validations with redacted export, and the default-off redacted WP10 telemetry boundary with fixed kinds/outcomes/labels, checked summaries and cutoff pruning over migration `0030_extension_provenance_telemetry.sql` |
| [0070](0070-wp05-wp06-wp07-handover.md) | Add the WP05 WP06/WP07 handover integration slice: factor the canonical-context builder into transaction-scoped helpers shared by `context_handover_task` and the WP06 `apply_failover`, add an explicit failover handover context source (`Existing { context_version }` or `Build` from authoritative records) with fixed `failover_handover_context` selection and fixed validation order, commit the canonical snapshot, one `provider_change` rotation and the failover handover in one immediate transaction with fixed event order, and add cross-package handover evidence (session rotation, provider change, failover, evidence links, pending approval, single-read-back reconciliation, retry/restart single-effect, revoked-grant revalidation) over schema 30 unchanged |
| [0071](0071-wp12-knowledge-management-view.md) | Add the WP12 knowledge management read-only view slice: strict fail-closed WP08/WP12 read-model contract, Knowledge view over the fixture read model (index status/freshness, layer entries with flags and quarantine, pending preference approvals, exclusions and authorization-gated deletion boundary), no write controls |
| [0072](0072-wp12-orchestrator-graph-agents-goals-views.md) | Add the WP12 Graph, Agents and Goals views slice: deterministic dependency graph over recorded dependencies only with cycle fail-closed, optional strictly validated fixture agent assignments with the Agents view and unassigned group, and a derived goal state (Failed > Blocked > Completed > In progress) over recorded tasks with no authority controls |
| [0073](0073-wp17-activity-office-achievements.md) | Add the WP17 first slice: deterministic activity office projection over recorded WP01 events and verified receipts, app-wide achievement reducer with the 17-goal catalogue and profile-wide unlock persistence, hidden-goal masking, bounded progress, profile app events and schema-31 migration `0031_activity_achievements.sql` |
| [0074](0074-wp17-workbench-office-view.md) | Add the WP17 Workbench Office view slice: optional project-scoped fixture-backed Office view over a pure TypeScript projector mirroring the WP17 activity-achievements contract v1 (four permanent desks and two shared seats, deterministic seat admission, drinks, waiting count, speech bubbles, completed-task whiteboard, verified deliveries, ambient flags), optional strictly validated fixture delegation slots, Rust golden projection parity, no authority or achievement controls |
| [0075](0075-wp17-office-controls-worker-inspector.md) | Add the WP17 Office controls and worker inspector slice: pure recorded-point replay slicing helpers over recorded facts, view-only motion and earlier-recorded-point replay controls with jump-to-live, reduced-motion-started-paused state and no speed control, and shared-inspector worker detail (role, status, activity, explicit `Tool: Not recorded`) with scoped no-authority checks |
