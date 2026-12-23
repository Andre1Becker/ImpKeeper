# WP05 — Orchestrator

- Status: In progress. [Operator failover route in the headless cli](evidence/WP05-orchestrator-slices.md#accepted-slice--operator-failover-route-in-the-headless-cli) (runner contract 17, ADR 0126) is accepted fixture-backed under the standing owner approval. Open remainder: Round 22 P0 slices Q277 (resource arbitration), Q279 (impact budget), Q275 (checkpoint fork); ETA Q252 after WP10 and Q253 Goal aggregation; Android/product-API ETA surfaces; activity-office inspector; WP05 closure and Gate C. Cross-package: the [durable approval persistence across restart](evidence/WP13-live-ui-dashboards-slices.md#accepted-slice--durable-approval-persistence-across-restart) slice (runner contract 16, ADR 0118) is accepted 2026-12-23 under the standing owner approval with passing implementation CI runs [51216886322](https://github.com/Andre1Becker/SynapBench/actions/runs/51216886322) on `5d8eb74` and [51220942061](https://github.com/Andre1Becker/SynapBench/actions/runs/51220942061) on `9dff25b` under WP13, and wires the durable approval store into the write-capable service. See [slice evidence](evidence/WP05-orchestrator-slices.md#status-history).
- Dependencies: WP01 [foundation contracts](../contracts/foundation-contracts.md), WP02 [security contracts](../contracts/security-contracts.md), WP03 [provider contracts](../contracts/provider-contracts.md) and WP04 [runtime contract](../contracts/runtime-contracts.md) plus [handoff contract](../contracts/handover-contracts.md) (all complete)
- Reviewer: owner for scope and close-out; independent review of the queue/lease boundary, recovery eligibility and control transitions before close-out

## Objective and non-goals

Build the persistent orchestrator described by the [project brief](../agent-harness-project-brief.md), [Round 5](../round-5-decisions.md) and the [work plan](../work-plan.md): a durable task queue and task state machine, checkpoints paired with the effect journal, leases with fencing, restart recovery that resumes only eligible work, task controls (pause, resume, stop, cancel, steer, retry and restart), bounded delegation with separate context budgets, triggers and scheduling, evidence-gated completion, bounded loop detection and a persistent emergency stop.

The package acceptance scenario is: kill the process mid-task, restart and resume without duplicate effects; test pause, cancel and steer. Every slice is exercised with deterministic fixtures, injected clocks and local SQLite databases only.

This brief does not authorize live model calls, real accounts or credentials, production or physical device access, remote deployment, spending, or activation of schedules, triggers or monitoring. Real provider selection and quota/failover remain WP06, context compression/rotation remains WP07, retrieval remains WP08, extensions WP09, telemetry WP10, adaptive routing WP11, interface WP12/WP13, optimization WP14 and release WP15. WP04's in-memory fixtures are not durable recovery evidence; WP05 must exercise the cross-package checks at its own boundary before gate C.

## Scope

- Proposed implementation paths: a `crates/synapbench-orchestrator/` crate holding the task state machine, queue/lease flow, recovery pass and controls; minimal contract additions in `synapbench-core` (lifecycle states, wait reasons, resume policies); durable schema and queries in `synapbench-storage` (new migration `0004_orchestrator.sql` and later migrations only when separately scoped); fixture wiring in `synapbench-cli` and synthetic data under `fixtures/`. Do not weaken existing policies, migrations or completed package result records.
- Record agreed interfaces in `docs/contracts/orchestrator-contracts.md` before parallel implementation and record significant trade-offs under `docs/adr/`. Extend `scripts/` and `.github/workflows/ci.yml` only for reproducible WP05 gates; keep default CI live-call-free.
- Permitted tools after approval: local Rust/Git toolchain and existing CI gates; fake clocks; disposable SQLite databases and project roots; isolated subprocesses and loopback fixtures; public versioned specifications; pinned build dependencies subject to the existing license and dependency policy. No real credentials or devices, external transfers, live provider calls or elevated execution.

Agree these contracts before parallel implementation:

1. **Task lifecycle and queue:** persisted lifecycle states, explicit wait reasons with resume policies and optional next-eligible times, transition validation with optimistic versioning, durable FIFO queue order and leases with owner/epoch fencing and heartbeat expiry. A conversation is not an execution lease.
2. **Checkpoints and recovery:** versioned, redacted checkpoints (goal, progress, remaining work, decisions, dependencies, artifact references and integrity, verification, usage, pending approval references, external-effect references and next step) that never store authority or hidden reasoning; recovery validates schema, reclaims only expired leases, reconciles journaled effects before replay and resumes only eligible work, reporting resumed and blocked tasks with fixed reasons.
3. **Controls and steering:** explicit pause, resume, stop, cancel, steer, retry and restart semantics; steering is versioned and invalidates only affected steps and approvals; retry creates a new attempt using retained evidence and restart creates a fresh attempt under explicit settings; no control erases prior effects or evidence.
4. **Delegation, triggers and emergency stop:** bounded specialist assignments with separate token/cost/time budgets, depth/concurrency limits (four children per parent, depth two, two concurrent expensive reasoning agents) and structured evidence-only results; explicit triggers with time zones, daylight saving, missed runs, deduplication and no implicit activation; persistent emergency stop independent of task state with selective owner release.
5. **WP06/WP07 handover:** agree task identity, evidence, pending approvals and effects, attempt history and authority revalidation across session rotation, provider change and failover before those packages integrate; references to old grants or checkpoints never restore authority.

## Acceptance tests

| Slice | Requirement and observable fixture evidence |
|---|---|
| Durable lifecycle, queue/leases and recovery | Persist a task and attempt, claim it from a durable FIFO queue with an owner/epoch lease, renew by heartbeat and reject stale owner/epoch callers. Persist versioned checkpoints. Kill a fixture process after an external effect is applied but before local confirmation; after restart, validate schema, reclaim only the expired lease, reconcile the journaled effect through authoritative read-back without a second dispatch, resume the eligible task and complete it with verified evidence. Show the uninterrupted run has the same effect count and no duplicate dispatch ([Round 5](../round-5-decisions.md) Q55–Q58, Q66–Q68, Q73; [work plan](../work-plan.md) WP05/WP06 restart and WP00/WP01 single-effect checks). |
| Controls, wait reasons and authority revalidation | Exercise pause at a safe point, resume only after validating retained state, stop, cancel, retry (new attempt with retained evidence) and restart (fresh attempt with changed explicit settings); cancel/stop/paused/blocked work never resumes automatically. Test restart with eligible, paused, stopped, cancelled and blocked tasks, each wait reason, stale leases, expired approvals and revoked grants; only eligible work resumes and blocked tasks report fixed reasons. Steer during a running task with version increments and verify only affected steps and approvals are invalidated while unaffected evidence remains ([Round 5](../round-5-decisions.md) Q57, Q62, Q66–Q69; [work plan](../work-plan.md) WP05/WP06 and WP05/WP10 rows). |
| Delegation and evidence-gated completion | Exercise typed specialist assignments with separate token/cost/time budgets, depth and concurrency limits enforced before spawn, relevant inputs only (no transcript or secrets) and structured evidence references. Treat child reports as claims and reject success claims without matching evidence; propagate required/optional failure semantics from the WP04 handover contract at the durable boundary and retain isolated competing-write candidates for conflict review. Detect two identical failures and enforce a bounded stop with evidence instead of idle repetition; distinguish a slow healthy job ([Round 5](../round-5-decisions.md) Q61–Q65, Q72–Q73; [work plan](../work-plan.md) WP04/WP05 and orchestration checks). |
| Triggers and scheduler | Use a simulated clock and synthetic events to test duplicate triggers, daylight-saving transitions, missed runs, deadlines and cancellation, one-time, interval and recurring triggers, windows, budgets, permissions, history and dry runs. Verify no implicit activation, no idle model calls, no automatic permission from timers and a healthy long build is not stopped as a loop ([Round 5](../round-5-decisions.md) Q70, Q72; [work plan](../work-plan.md) WP05/WP10 row). |
| Emergency stop and selective release | With emergency stop active, restart the service and host state and verify no task, schedule, trigger or model call starts, recovery blocks, temporary grants are invalidated and interrupted work/uncertain effects are reported. Release as owner, select one eligible task and verify all others remain halted; never auto-resume everything ([Round 5](../round-5-decisions.md) Q74; [work plan](../work-plan.md) WP05/WP06 and WP13/WP15 emergency-stop checks). |
| WP06/WP07 handover | Rotate sessions and change providers mid-task with retained checkpoints/effects; verify task identity, evidence, pending approvals and uncertain effects survive, a replacement provider/session never inherits stale authority, a retry or fresh attempt does not repeat confirmed operations, and a grant revoked between sessions cannot be restored by the handover ([Round 5](../round-5-decisions.md) Q55, Q66–Q69; [work plan](../work-plan.md) WP05/WP06 and WP05/WP07 rows). Agree the versioned handover contract with those packages before integration. |

Before close-out, record the exact test commands and results per row and run the existing local gates plus remote CI for the proposed revision. Report accepted, blocked and carried-forward checks explicitly; neither local fixture evidence nor green CI alone closes WP05 or gate C.

## Budget

Proposed cap: up to 12 agent-hours for the first durable-lifecycle/recovery slice and 28 agent-hours total, including implementation, fixtures and review. €0 external spend; no live calls, accounts or schedule activation. Stop for owner review before exceeding either cap or widening access. Record wall time and any available token usage separately from this estimate; report unavailable usage as unmeasured.

## Slice history

Accepted slice proposals are recorded in the [WP05 slice evidence](evidence/WP05-orchestrator-slices.md).

- [Accepted slice — operator failover route in the headless CLI](evidence/WP05-orchestrator-slices.md#accepted-slice--operator-failover-route-in-the-headless-cli)
- [Accepted slice — operator provider route file with vault/broker credentials in the headless CLI](evidence/WP05-orchestrator-slices.md#accepted-slice--operator-provider-route-file-with-vaultbroker-credentials-in-the-headless-cli)
- [Accepted slice — LAN TLS product-API exposure in the service](evidence/WP05-orchestrator-slices.md#accepted-slice--lan-tls-product-api-exposure-in-the-service)
- [Accepted slice — shared approval source for the write-capable service](evidence/WP05-orchestrator-slices.md#accepted-slice--shared-approval-source-for-the-write-capable-service)
- [Accepted slice — write-capable product API exposure in the service](evidence/WP05-orchestrator-slices.md#accepted-slice--write-capable-product-api-exposure-in-the-service)
- [Accepted slice — project isolation and canary proof over the production HTTPS flow](evidence/WP05-orchestrator-slices.md#accepted-slice--project-isolation-and-canary-proof-over-the-production-https-flow)
- [Accepted slice — production HTTPS route](evidence/WP05-orchestrator-slices.md#accepted-slice--production-https-route)
- [Accepted slice — brokered runner over loopback HTTPS](evidence/WP05-orchestrator-slices.md#accepted-slice--brokered-runner-over-loopback-https)
- [Accepted slice — service wake of due `waiting_for_quota` tasks](evidence/WP05-orchestrator-slices.md#accepted-slice--service-wake-of-due-waiting_for_quota-tasks)
- [Accepted slice — runner quota-failure failover](evidence/WP05-orchestrator-slices.md#accepted-slice--runner-quota-failure-failover)
- [Accepted slice — WP02 broker provider credential and WP03 consent gate for the runner route](evidence/WP05-orchestrator-slices.md#accepted-slice--wp02-broker-provider-credential-and-wp03-consent-gate-for-the-runner-route)
- [Accepted slice — real fixture project and verified source-line citation for the report tool](evidence/WP05-orchestrator-slices.md#accepted-slice--real-fixture-project-and-verified-source-line-citation-for-the-report-tool)
- [Accepted slice — quota waiting-task due-time wake-up in the service](evidence/WP05-orchestrator-slices.md#accepted-slice--quota-waiting-task-due-time-wake-up-in-the-service)
- [Accepted slice — product API read exposure in the service](evidence/WP05-orchestrator-slices.md#accepted-slice--product-api-read-exposure-in-the-service)
- [Accepted slice — service loop worker over the durable queue](evidence/WP05-orchestrator-slices.md#accepted-slice--service-loop-worker-over-the-durable-queue)
- [Accepted slice — restart recovery in the headless runner](evidence/WP05-orchestrator-slices.md#accepted-slice--restart-recovery-in-the-headless-runner)
- [Accepted slice — headless task runner (durable single-task execution)](evidence/WP05-orchestrator-slices.md#accepted-slice--headless-task-runner-durable-single-task-execution)
- [Accepted slice — checkpoint drift and stagnation detection](evidence/WP05-orchestrator-slices.md#accepted-slice--checkpoint-drift-and-stagnation-detection)
- [Accepted slice — WP06/WP07 handover integration](evidence/WP05-orchestrator-slices.md#accepted-slice--wp06wp07-handover-integration)
- [Accepted slice — source-labelled ETA values (with WP12)](evidence/WP05-orchestrator-slices.md#accepted-slice--source-labelled-eta-values-with-wp12)
- [Accepted slice — session rotation and provider-change handover](evidence/WP05-orchestrator-slices.md#accepted-slice--session-rotation-and-provider-change-handover)
- [Accepted slice — persistent emergency stop with selective owner release](evidence/WP05-orchestrator-slices.md#accepted-slice--persistent-emergency-stop-with-selective-owner-release)
- [Accepted slice — explicit triggers and scheduling](evidence/WP05-orchestrator-slices.md#accepted-slice--explicit-triggers-and-scheduling)
- [Accepted slice — loop detection with bounded stops](evidence/WP05-orchestrator-slices.md#accepted-slice--loop-detection-with-bounded-stops)
- [Accepted slice — competing-write conflict records and explicit promotion](evidence/WP05-orchestrator-slices.md#accepted-slice--competing-write-conflict-records-and-explicit-promotion)
- [Accepted slice — durable verified receipts and checkpoint links](evidence/WP05-orchestrator-slices.md#accepted-slice--durable-verified-receipts-and-checkpoint-links)
- [Accepted slice — nested durable delegation slots](evidence/WP05-orchestrator-slices.md#accepted-slice--nested-durable-delegation-slots)

## Result

Per-slice results are in the [slice evidence](evidence/WP05-orchestrator-slices.md#result):

- [Operator failover route in the headless CLI result (fixture-backed, independently reviewed, owner accepted)](evidence/WP05-orchestrator-slices.md#operator-failover-route-in-the-headless-cli-result-fixture-backed-independently-reviewed-owner-accepted)
- [Operator provider route file with vault/broker credentials in the headless CLI result (fixture-backed, independently reviewed, owner accepted)](evidence/WP05-orchestrator-slices.md#operator-provider-route-file-with-vaultbroker-credentials-in-the-headless-cli-result-fixture-backed-independently-reviewed-owner-accepted)
- [Quota waiting-task due-time wake-up in the service result (fixture-backed, owner accepted)](evidence/WP05-orchestrator-slices.md#quota-waiting-task-due-time-wake-up-in-the-service-result-fixture-backed-owner-accepted)
- [Product API read exposure in the service result (fixture-backed, owner accepted)](evidence/WP05-orchestrator-slices.md#product-api-read-exposure-in-the-service-result-fixture-backed-owner-accepted)
- [Service loop worker over the durable queue result (fixture-backed, owner accepted)](evidence/WP05-orchestrator-slices.md#service-loop-worker-over-the-durable-queue-result-fixture-backed-owner-accepted)
- [Restart recovery in the headless runner result (fixture-backed, owner accepted)](evidence/WP05-orchestrator-slices.md#restart-recovery-in-the-headless-runner-result-fixture-backed-owner-accepted)
- [Headless task runner result (fixture-backed, owner accepted)](evidence/WP05-orchestrator-slices.md#headless-task-runner-result-fixture-backed-owner-accepted)
- [Checkpoint drift and stagnation result (fixture-backed, owner accepted)](evidence/WP05-orchestrator-slices.md#checkpoint-drift-and-stagnation-result-fixture-backed-owner-accepted)
- [Durable lifecycle, queue/leases and restart recovery slice — local fixture and CI evidence](evidence/WP05-orchestrator-slices.md#durable-lifecycle-queueleases-and-restart-recovery-slice--local-fixture-and-ci-evidence)
- [Steering, authority revalidation and waiting recovery slice — local fixture, review and CI evidence](evidence/WP05-orchestrator-slices.md#steering-authority-revalidation-and-waiting-recovery-slice--local-fixture-review-and-ci-evidence)
- [Delegation admission — local fixture evidence](evidence/WP05-orchestrator-slices.md#delegation-admission--local-fixture-evidence)
- [Durable root delegation slots — local fixture evidence](evidence/WP05-orchestrator-slices.md#durable-root-delegation-slots--local-fixture-evidence)
- [Interrupted delegation slot listing and reconciliation — local fixture evidence](evidence/WP05-orchestrator-slices.md#interrupted-delegation-slot-listing-and-reconciliation--local-fixture-evidence)
- [Delegation join blocking and required/optional propagation — local fixture evidence](evidence/WP05-orchestrator-slices.md#delegation-join-blocking-and-requiredoptional-propagation--local-fixture-evidence)
- [Delegation dispatch authority — local fixture evidence](evidence/WP05-orchestrator-slices.md#delegation-dispatch-authority--local-fixture-evidence)
- [Worker budget/deadline meter — local fixture evidence](evidence/WP05-orchestrator-slices.md#worker-budgetdeadline-meter--local-fixture-evidence)
- [Host dispatch denial blocking — 2026-12-17, local fixture, review and CI evidence, owner accepted](evidence/WP05-orchestrator-slices.md#host-dispatch-denial-blocking--2026-12-17-local-fixture-review-and-ci-evidence-owner-accepted)
- [Durable nested delegation slots — 2026-12-17, local fixture, review and CI evidence, owner accepted](evidence/WP05-orchestrator-slices.md#durable-nested-delegation-slots--2026-12-17-local-fixture-review-and-ci-evidence-owner-accepted)
- [Durable verified receipts and checkpoint links — 2026-12-17, local fixture, review and CI evidence, owner accepted](evidence/WP05-orchestrator-slices.md#durable-verified-receipts-and-checkpoint-links--2026-12-17-local-fixture-review-and-ci-evidence-owner-accepted)
- [Competing-write conflict records and explicit promotion — 2026-12-17, local fixture and review evidence, pending CI and owner review](evidence/WP05-orchestrator-slices.md#competing-write-conflict-records-and-explicit-promotion--2026-12-17-local-fixture-and-review-evidence-pending-ci-and-owner-review)
- [Loop detection with bounded stops — 2026-12-17, local fixture, review and CI evidence, owner accepted](evidence/WP05-orchestrator-slices.md#loop-detection-with-bounded-stops--2026-12-17-local-fixture-review-and-ci-evidence-owner-accepted)
- [Explicit triggers and scheduling — 2026-12-17, local fixture, review and CI evidence, owner accepted](evidence/WP05-orchestrator-slices.md#explicit-triggers-and-scheduling--2026-12-17-local-fixture-review-and-ci-evidence-owner-accepted)
- [Persistent emergency stop with selective owner release — 2026-12-17, local fixture, review and CI evidence, owner accepted](evidence/WP05-orchestrator-slices.md#persistent-emergency-stop-with-selective-owner-release--2026-12-17-local-fixture-review-and-ci-evidence-owner-accepted)
- [Session rotation and provider-change handover — 2026-12-17, local fixture, gate and CI evidence, owner accepted](evidence/WP05-orchestrator-slices.md#session-rotation-and-provider-change-handover--2026-12-17-local-fixture-gate-and-ci-evidence-owner-accepted)
- [Owner decision — ETA slice approved, 2026-12-17](evidence/WP05-orchestrator-slices.md#owner-decision--eta-slice-approved-2026-12-17)
- [Source-labelled ETA values — 2026-12-17, local fixture, review, gate and CI evidence, owner accepted](evidence/WP05-orchestrator-slices.md#source-labelled-eta-values--2026-12-17-local-fixture-review-gate-and-ci-evidence-owner-accepted)
- [Handover integration result — 2026-12-19 (local fixture and gate evidence and remote CI run 50514813100; accepted)](evidence/WP05-orchestrator-slices.md#handover-integration-result--2026-12-19-local-fixture-and-gate-evidence-and-remote-ci-run-50514813100-accepted)
