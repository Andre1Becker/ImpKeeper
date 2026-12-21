# ADR 0090 — Headless single-task runner and durable dispatch gate

- Status: accepted with local fixture/gate evidence, independent review fixes and remote CI run [50832498870](https://github.com/Andre1Becker/SynapBench/actions/runs/50832498870) on `d28b9ab` under the standing owner approval
- Decision scope: WP05 headless runner module (`synapbench_orchestrator::runner`), new `run` CLI command, one optional `dispatch_gate` field on the WP04 `DispatchControls`; orchestrator contract 37, provider contract 3 and SQLite schema 32 unchanged, no migration and no new event type; new [runner contract](../contracts/runner-contracts.md) version 1

## Context

Every layer of the task path existed separately: WP02 policy and the in-memory approval store, WP03 provider adapters with a loopback fixture transport and provider client, WP04's read-only report loop with the sandboxed `synapbench-report-worker`, and WP05 durable tasks, leases, checkpoints, journal and recovery. No executable service joined them, so the MVP path could not start a task, dispatch the approved read-only tool under a durable lease and journal record, and persist a verified completion. The runtime loop also had no seam where a trusted host could claim the journaled effect immediately before the single tool dispatch, because `DispatchControls` only covered policy, approval, credential, deadline and clock.

## Decision

- Add `DispatchControls::dispatch_gate`, an optional fail-closed callback invoked after policy, approval and credential checks and immediately before the single tool dispatch. `Ok(())` records the fixed `dispatch_gate_allowed` event; `Err(label)` ends the run as `tool_denied` with the fixed label and no tool I/O. Existing callers that omit the gate keep their event order and outcomes.
- Add the headless runner module and the `synapbench run` command: create the task when absent or require it `queued`, claim the project FIFO head with an owner/epoch lease, save a goal checkpoint, and run the WP04 read-only report loop through a WP03 `ProviderClient` on an explicit loopback `http://` openai-compatible route with the loopback-only fixture transport, a synthetic fixture credential and a fixed consent gate. The runner always binds a one-time `R0Observe` approval for the exact `read_test_report` scope, including the canonical absolute project root whose directory basename must equal the project id (`project_root` validation fails before any write); without the explicit owner approval flag the task waits and no journal row or report I/O exists.
- The dispatch gate renews the lease with `heartbeat`, prepares the journal effect (idempotency key and effect id `{project}:{task}:attempt{attempt}:read_test_report`) and claims dispatch with `try_mark_dispatched`. A stale or expired lease fails with `lease_lost`, a non-claiming caller with `journal_conflict`; no tool I/O happens without both. Because heartbeat before dispatch readmits nothing and does not change the task version, the version sequence is claim → initial checkpoint → completion checkpoint → finish.
- Completed runs renew the lease with `heartbeat` immediately before confirmation (a stale or expired lease writes nothing and reports `lease_expired`/`stale_lease`), confirm the effect with the verified answer receipt checked exactly against the redactor, save a fixed-token completion checkpoint and finish `completed`; an empty answer becomes `missing_evidence` uncertain and a confirm storage error `journal_confirm_failed` uncertain. Waiting outcomes persist `ResumePolicy::Manual` wait reasons `approval`, `credential` or `quota` (quota carries a next eligible time from reset or retry-after). Denials and pre-dispatch failures finish `failed` with fixed labels. A dispatched but unconfirmed effect goes through `mark_effect_uncertain`, which leaves the task `reconciling` with wait reason `reconciliation_required` for the existing recovery path instead of a failed finish. Redaction is fail-closed before the first write (goal) and before confirmation (verified answer).
- A requested task that is not the FIFO head, a non-queued requested task, a terminal task and a stale lease all fail closed before provider or tool activity; the wrongly claimed head is blocked with `queue_head_mismatch` rather than left running with a dangling lease. Runner tokens are restricted to `[A-Za-z0-9_-]` so journal keys cannot collide across components and project ids pass the runtime tool-target parser; unexpected post-claim errors block the claimed task with reason `runner_error`.

## Consequences

- The MVP path gains one executable step that exercises WP02, WP03, WP04 and WP05 together with real SQLite durability, lease fencing, journal ordering, checkpoints and replay-visible events, while CI remains live-call-free and loopback-only.
- The runner is single-shot and explicit: long-running service polling, product-API write/control routes, live HTTPS routes with vault/broker provider credentials, consent-store handling, failover, restart recovery of uncertain effects and mid-run control enforcement remain carried forward.
- The loopback route uses a synthetic fixture credential value and an account id that cannot satisfy the live-call policy; no live provider path is reachable from the runner.

## Alternatives rejected

- Letting the runner call the provider and the report worker itself instead of reusing `run_report`: would duplicate the safety loop and bypass WP02 policy/approval checks.
- Journaling only after the tool completes: would lose the dispatched-but-unconfirmed record that recovery needs when the process dies mid-dispatch.
- Marking an uncertain effect as failed immediately: would hide the reconciling state from restart recovery and contradict the existing `mark_effect_uncertain` transition.
- A new migration or event type for the runner: the existing task, lease, checkpoint, journal, replay and product-API read paths already carry the evidence; none was needed.

## Follow-ups

`serve`/service loop, live HTTPS route and vault/broker credential resolution, WP13 write/control routes, restart recovery after a killed process, quota failover, project-B fixture isolation proof, trace/usage report, WP05 closure, Gate C and live evidence remain open.
