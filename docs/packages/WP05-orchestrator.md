# WP05 — Orchestrator

- Status: In progress. Open remainder: a production caller for Q275 reversible file changes; Goal ETA (Q253), attempt and slot history; closure and Gate C. Status history and per-slice evidence are in the [slice evidence](evidence/WP05-orchestrator-slices.md#status-history).
- Cross-package slice: [effective autonomy and persistent overrides](WP01-foundation.md#slice-14--effective-projectprofile-autonomy-and-persistent-overrides-beta-s4) (beta S4) is recorded in the WP01 brief.
- Dependencies: WP01 [foundation contracts](../contracts/foundation-contracts.md), WP02 [security contracts](../contracts/security-contracts.md), WP03 [provider contracts](../contracts/provider-contracts.md) and WP04 [runtime contract](../contracts/runtime-contracts.md) plus [handoff contract](../contracts/handover-contracts.md) (all complete)
- Reviewer: owner for scope and close-out; independent review of the queue/lease boundary, recovery eligibility and control transitions before close-out

## Objective and non-goals

Build the persistent orchestrator described by the [project brief](../agent-harness-project-brief.md), [Round 5](../round-5-decisions.md) and the [work plan](../work-plan.md): a durable task queue and task state machine, checkpoints paired with the effect journal, leases with fencing, restart recovery that resumes only eligible work, task controls (pause, resume, stop, cancel, steer, retry and restart), bounded delegation with separate context budgets, triggers and scheduling, evidence-gated completion, bounded loop detection and a persistent emergency stop.

The package acceptance scenario is: kill the process mid-task, restart and resume without duplicate effects; test pause, cancel and steer. Every slice is exercised with deterministic fixtures, injected clocks and local SQLite databases only.

This brief does not authorize live model calls, real accounts or credentials, production or physical device access, remote deployment, spending, or activation of schedules, triggers or monitoring. Real provider selection and quota/failover remain WP06, context compression/rotation remains WP07, retrieval remains WP08, extensions WP09, telemetry WP10, adaptive routing WP11, interface WP12/WP13, optimization WP14 and release WP15. WP04's in-memory fixtures are not durable recovery evidence; WP05 must exercise the cross-package checks at its own boundary before gate C.

## Scope

- Proposed implementation paths: a `crates/impkeeper-orchestrator/` crate holding the task state machine, queue/lease flow, recovery pass and controls; minimal contract additions in `impkeeper-core` (lifecycle states, wait reasons, resume policies); durable schema and queries in `impkeeper-storage` (new migration `0004_orchestrator.sql` and later migrations only when separately scoped); fixture wiring in `impkeeper-cli` and synthetic data under `fixtures/`. Do not weaken existing policies, migrations or completed package result records.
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

Proposed cap: up to 12 agent-hours for the first durable-lifecycle/recovery slice and 28 agent-hours total, including implementation, fixtures and review. €0 external spend; no live calls, accounts or schedule activation. Stop for owner review before exceeding either cap or widening access. Record wall time and any available token usage separately from this estimxternal spend (€0); token usage unavailable.

## Slice history

- [Accepted slice — policy and impact-budget gate for file changes](#accepted-slice--policy-and-impact-budget-gate-for-file-changes) (ADR 0183, orchestrator contract 47; fixture-backed, CI 52143164709)
- [Accepted slice — reversible worktree file changes](#accepted-slice--reversible-worktree-file-changes) (ADR 0182, orchestrator contract 46, schema 41; fixture-backed, CI 52136460340)
- [Accepted slice — autonomous read and resume on a granted approval](evidence/WP05-orchestrator-slices.md#accepted-slice--autonomous-read-and-resume-on-a-granted-approval) (ADR 0171, runner contract 34, interface contract 45, accepted 2026-12-26 under the standing owner approval, implementation [CI 51982861269](https://github.com/Andre1Becker/ImpKeeper/actions/runs/51982861269) on `f0f1759` passed all four jobs)
- [Investigation slice — failover target quota wait](#investigation-slice--failover-target-quota-wait) (WP15 live-path finding 2; not reproduced on `b573803` in the tested scope)
- [Accepted slice — cancel an in-flight provider call](evidence/WP05-orchestrator-slices.md#accepted-slice--cancel-an-in-flight-provider-call) (ADR 0168, runner contract 33, provider contract 7, interface contract 42, accepted 2026-12-26 under the standing owner approval, implementation [CI 51962523333](https://github.com/Andre1Becker/ImpKeeper/actions/runs/51962523333) on `5db30ef` passed all four jobs)
- [Accepted slice — emergency-stop watermark gate on pre-stop approvals](evidence/WP05-orchestrator-slices.md#accepted-slice--emergency-stop-watermark-gate-on-pre-stop-approvals) (ADR 0160, product API contract 16, interface contract 40, accepted 2026-12-26 under the standing owner approval, implementation CI [51883264313](https://github.com/Andre1Becker/ImpKeeper/actions/runs/51883264313) on `eae5e58` passed all four jobs)
- [Accepted slice — per-task impact budget](evidence/WP05-orchestrator-slices.md#accepted-slice--per-task-impact-budget-fixture-backed)
- [Accepted slice — resource arbitration: fenced leases on named resources](evidence/WP05-orchestrator-slices.md#accepted-slice--resource-arbitration-fenced-leases-on-named-resources-fixture-backed)
- [Accepted slice — quota-wait primary-route retry](evidence/WP05-orchestrator-slices.md#accepted-slice--quota-wait-primary-route-retry-fixture-backed)
- [Accepted slice — documented live quota injection at the adapter boundary](evidence/WP05-orchestrator-slices.md#accepted-slice--documented-live-quota-injection-at-the-adapter-boundary-fixture-backed)
- [Accepted slice — provider-compatible runner tool loop](evidence/WP05-orchestrator-slices.md#accepted-slice--provider-compatible-runner-tool-loop-fixture-backed)
- [Accepted slice — lease-fenced continuation dispatch and wait mutation](evidence/WP05-orchestrator-slices.md#accepted-slice--lease-fenced-continuation-dispatch-and-wait-mutation-fixture-backed)
- [Accepted slice — runner dispatch authority safe points](evidence/WP05-orchestrator-slices.md#accepted-slice--runner-dispatch-authority-safe-points-steering-invalidation-and-emergency-stop)
- [Live evidence — second LAN device over TLS (2026-12-23)](evidence/WP05-orchestrator-slices.md#live-evidence--second-lan-device-over-tls-2026-12-23)
- [Accepted slice — certificate-generation command and durable service enrollment-token store](evidence/WP05-orchestrator-slices.md#accepted-slice--certificate-generation-command-and-durable-service-enrollment-token-store)
- [Accepted slice — impkeeper-owned enrollment-token issuance, retrieval and reissue](evidence/WP05-orchestrator-slices.md#accepted-slice--synapbench-owned-enrollment-token-issuance-retrieval-and-reissue)
Accepted slice proposals are recorded in the [WP05 slice evidence](evidence/WP05-orchestrator-slices.md).

- [Accepted slice — reverse-proxy and Unix-socket service modes in `impkeeper serve`](evidence/WP05-orchestrator-slices.md#accepted-slice--reverse-proxy-and-unix-socket-service-modes-in-synapbench-serve)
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

## Accepted slice — reversible worktree file changes

- **Status:** accepted under the standing owner approval, fixture-backed; independent review fixes applied (not re-reviewed); [CI run 52136460340](https://github.com/Andre1Becker/ImpKeeper/actions/runs/52136460340) on `bb48bd9` passed all four jobs. [ADR 0182](../adr/0182-wp05-reversible-file-changes.md), [result](evidence/WP05-orchestrator-slices.md#accepted-slice--reversible-worktree-file-changes-fixture-backed).
- **Objective:** Round 22 Q275 reversible operations: apply one worktree file change with a durably recorded inverse and revert it without overwriting later edits.
- **Non-goals:** generic or external-effect undo, re-execution of journalled effects, WP09/WP14 rollback, runner, service, CLI or UI wiring.
- **Allowed files:** storage, orchestrator, `impkeeper-security` path confinement, schema and contract constants, migration 0041, their tests and version literals, this brief, its evidence, the orchestrator contract, ADR 0182 and the affected roadmap rows.
- **Budget:** at most 2 agent-hours, €0; temporary worktrees and databases only.
- **Acceptance tests:** apply and revert round-trip for create, replace and delete; revert refused after a later edit; repeated revert writes nothing; foreign project or task and path escapes refused with zero bytes written; emergency stop refused; crash windows; upgrade from schema 40.

## Accepted slice — policy and impact-budget gate for file changes

- **Status:** accepted under the standing owner approval, fixture-backed; review findings addressed (not re-reviewed); [CI run 52143164709](https://github.com/Andre1Becker/ImpKeeper/actions/runs/52143164709) on `0591507` passed all four jobs. `95e5f09` lacked the DCO trailer; `446f6ce` reverts it and `0591507` re-applies it signed, without a force push. [ADR 0183](../adr/0183-wp05-file-change-authority.md), orchestrator contract 47, schema 41 unchanged.
- **Objective:** meet the two ADR 0182 preconditions for a caller: WP02 policy decision and Q279 impact budget.
- **Non-goals:** runner, service, CLI or UI wiring; an approval flow for `Ask`.
- **Allowed files:** orchestrator file changes, a read-only storage precheck, contract constant and literals, their tests, this brief, orchestrator contract, ADR 0183, roadmap.
- **Budget:** at most 1 agent-hour, €0.
- **Acceptance tests:** only `Allow` writes in both directions; over budget parks the task with no intent and no write; existing file-change tests stay green.
- **Evidence:** 10 reversible file-change tests passed, including denial in both directions and refusal of an invalid intent before a budget wait. Workspace Clippy passed with warnings denied. The independent review found validation after admission, the path grammar limit and two documentation gaps; intent validation now runs before admission, and the ADR, contract and changelog record the remaining limits.

## Implemented slice — historical ETA from completed work

- **Status:** accepted under the standing owner approval; fixture evidence only. Independent review found no blocker; its important finding (value shown for a delayed retry) is fixed with a test and was not re-reviewed. [CI 52150465233](https://github.com/Andre1Becker/ImpKeeper/actions/runs/52150465233) on `962178d` passed. [ADR 0184](../adr/0184-wp05-historical-eta.md), ETA contract 2, orchestrator contract 48, schema 41 unchanged.
- **Objective:** Round 18 Q252 at task scope.
- **Non-goals:** attempt or slot history, Goal ETA (Q253), activity-office inspector, UI behaviour, live calls.
- **Allowed files:** storage ETA code, contract constants and literals, ETA tests and golden fixture, ETA and orchestrator contracts, ADR 0184, this brief, its evidence and the roadmap row.
- **Budget:** at most 2 agent-hours, €0; temporary databases only.
- **Acceptance tests:** five samples against four; waits excluded; failed, cancelled and paused excluded; project and template isolation; bound priority; exhausted estimate unknown; skewed or pruned timeline dropped; Rust payload accepted by the UI rules.
- [Evidence](evidence/WP05-orchestrator-slices.md#implemented-slice--historical-eta-from-completed-work-fixture-backed)

## Accepted slice — ETA in the Activity office inspector

- **Status:** accepted under the standing owner approval; fixture evidence only; no independent review (read-only presentation).
- **Objective:** Round 18 Q248, the office inspector as the remaining desktop/web ETA surface.
- **Non-goals:** Goal ETA, attempt or slot history, ETA on desk cards or speech bubbles, live binding, schema or contract version change.
- **Allowed files:** design-system ETA, Office view and shell, their tests, ETA contract, this brief and the roadmap row.
- **Budget:** at most 1 agent-hour, €0.
- **Evidence:** format, lint and typecheck passed; vitest 523 passed; Playwright 112 passed. `d30874d` also picked up unfinished settings-dialog work of a parallel session (a directory-wide `git add`), so its [CI run 52153798834](https://github.com/Andre1Becker/ImpKeeper/actions/runs/52153798834) failed; `714b815` completes that work and [CI run 52154611557](https://github.com/Andre1Becker/ImpKeeper/actions/runs/52154611557), which contains both, passed all four jobs. The fixtures record no slot-scope value, so the slot line with a value is covered by a unit test only.

## Investigation slice — failover target quota wait

- **Status:** Fixture coverage accepted under the standing owner approval. Production change not justified; the historical finding remains open. Independent review fixes applied. [Implementation CI 51904773231](https://github.com/Andre1Becker/ImpKeeper/actions/runs/51904773231) on `d5064ad` passed checks, UI, commit policy and desktop.
- **Proposal:** Reproduce [WP15 finding 2](evidence/WP15-integration-release-slices.md#mvp-live-evidence-preparation-result-fixture-backed-2026-12-25) first. If a target quota response creates an invalid third attempt, prefer a fenced manual wait with the existing handover, checkpoint and confirmed effect intact. Keep [ADR 0159](../adr/0159-wp05-quota-wake-retry.md), the [runner's one-switch contract](../contracts/runner-failover-contracts.md#runner-quota-failure-failover), and current dispatch-time authorization. Do not change general retry/restart or rate-limit semantics.
- **Scope and budget:** Runner used by `impkeeper run`/`serve`, CLI loopback fixtures, this brief and any directly affected runner contract. Local Rust/Git, disposable SQLite and loopback TLS only; 20 minutes, zero provider spend. No credential changes, WP15 edits, remote writes or merge.
- **Result:** The initial fixture was already green on `b573803`: the adapter ignores `Retry-After` for quota exhaustion, so the existing wait is manual. An authoritative `X-RateLimit-Reset-At` creates an automatic wait instead; the extended fixture verifies idle before the deadline, then forces the persisted time due and verifies `waiting_due`. Both the explicit and automatic resume preserve attempt 2 and its handover. The initial execution makes two A requests and one B request and keeps a single confirmed read, its checkpoint and no active lease while waiting. After restart, continued billing authorization allows exactly one B continuation request; withdrawn authorization blocks it with zero dispatches. Neither path adds an attempt, handover, decision or confirmed effect.
- **Local gates:** `cargo fmt --all --check` and `git diff --check` exited 0. `cargo test --locked -p impkeeper-cli --test provider_route_failover` passed 25, `cargo test --locked -p impkeeper-orchestrator --test runner_failover` passed 33, and `cargo test --locked -p impkeeper-core --test docs_links` passed 1; each exited 0.
- **Independent review fixes:** After wake, the fixture reopens the store and checks the same single handover, attempt 2's binding to it, and persisted `completed` or `blocked` status according to billing authorization. Each matrix case stops and joins both TLS fixtures without consuming the unused reply on revocation. After these fixes, the focused CLI target passed 25 tests (exit 0); format and diff checks also exited 0.
- **Disposition:** Keep the fixture as regression coverage. No runner behavior or contract change. The wait/requeue paths keep the current attempt and the existing one-switch guard prevents another failover once a handover exists; the reported third attempt and `resume_binding_mismatch` did not occur. Leave the live-path finding open for review or a concrete reproduction; no live evidence or package/gate closure claimed.

## Result

- [Agent arbitration result (fixture-backed, independently reviewed, owner accepted)](evidence/WP05-orchestrator-slices.md#accepted-slice--agent-arbitration-fixture-backed)
- [Recorded execution replay view result (fixture-backed, owner accepted)](evidence/WP05-orchestrator-slices.md#accepted-slice--recorded-execution-replay-view-fixture-backed)
- [Checkpoint fork result (fixture-backed, independently reviewed, owner accepted)](evidence/WP05-orchestrator-slices.md#accepted-slice--checkpoint-fork-fixture-backed)
- [Automatic impact-budget admission result (fixture-backed, independently reviewed, owner accepted)](evidence/WP05-orchestrator-slices.md#accepted-slice--automatic-impact-budget-admission-fixture-backed)
- [Per-task impact budget result (fixture-backed, independently reviewed, owner accepted)](evidence/WP05-orchestrator-slices.md#per-task-impact-budget-result-fixture-backed-independently-reviewed-owner-accepted)
- [Certificate-generation command and durable service enrollment-token store result (fixture-backed, owner accepted)](evidence/WP05-orchestrator-slices.md#certificate-generation-command-and-durable-enrollment-token-store-result-fixture-backed-owner-accepted)
- [Enrollment-token command result (fixture-backed, independently reviewed, owner accepted)](evidence/WP05-orchestrator-slices.md#synapbench-owned-enrollment-token-issuance-retrieval-and-reissue-result-fixture-backed-independently-reviewed-owner-accepted)
Per-slice results are in the [slice evidence](evidence/WP05-orchestrator-slices.md#result):

- [Reverse-proxy and Unix-socket service modes in `impkeeper serve` result (fixture-backed, independently reviewed, owner accepted)](evidence/WP05-orchestrator-slices.md#reverse-proxy-and-unix-socket-service-modes-in-synapbench-serve-result-fixture-backed-independently-reviewed-owner-accepted)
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
