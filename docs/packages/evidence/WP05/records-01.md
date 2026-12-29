# WP05 · Records 01

[Index](../../WP05-orchestrator.md) · [Next](records-02.md)

## Slice history

- [Accepted slice — policy and impact-budget gate for file changes](#accepted-slice--policy-and-impact-budget-gate-for-file-changes) (ADR 0183, orchestrator contract 47; fixture-backed, CI 52143164709)
- [Accepted slice — reversible worktree file changes](#accepted-slice--reversible-worktree-file-changes) (ADR 0182, orchestrator contract 46, schema 41; fixture-backed, CI 52136460340)
- [Accepted slice — autonomous read and resume on a granted approval](evidence-35.md#accepted-slice--autonomous-read-and-resume-on-a-granted-approval) (ADR 0171, runner contract 34, interface contract 45, accepted 2026-12-26 under the standing owner approval, implementation [CI 51982861269](https://github.com/Andre1Becker/ImpKeeper/actions/runs/51982861269) on `f0f1759` passed all four jobs)
- [Investigation slice — failover target quota wait](records-02.md#investigation-slice--failover-target-quota-wait) (WP15 live-path finding 2; not reproduced on `b573803` in the tested scope)
- [Accepted slice — cancel an in-flight provider call](evidence-35.md#accepted-slice--cancel-an-in-flight-provider-call) (ADR 0168, runner contract 33, provider contract 7, interface contract 42, accepted 2026-12-26 under the standing owner approval, implementation [CI 51962523333](https://github.com/Andre1Becker/ImpKeeper/actions/runs/51962523333) on `5db30ef` passed all four jobs)
- [Accepted slice — emergency-stop watermark gate on pre-stop approvals](evidence-02.md#accepted-slice--emergency-stop-watermark-gate-on-pre-stop-approvals) (ADR 0160, product API contract 16, interface contract 40, accepted 2026-12-26 under the standing owner approval, implementation CI [51883264313](https://github.com/Andre1Becker/ImpKeeper/actions/runs/51883264313) on `eae5e58` passed all four jobs)
- [Accepted slice — per-task impact budget](evidence-04.md#accepted-slice--per-task-impact-budget-fixture-backed)
- [Accepted slice — resource arbitration: fenced leases on named resources](evidence-05.md#accepted-slice--resource-arbitration-fenced-leases-on-named-resources-fixture-backed)
- [Accepted slice — quota-wait primary-route retry](evidence-05.md#accepted-slice--quota-wait-primary-route-retry-fixture-backed)
- [Accepted slice — documented live quota injection at the adapter boundary](evidence-07.md#accepted-slice--documented-live-quota-injection-at-the-adapter-boundary-fixture-backed)
- [Accepted slice — provider-compatible runner tool loop](evidence-07.md#accepted-slice--provider-compatible-runner-tool-loop-fixture-backed)
- [Accepted slice — lease-fenced continuation dispatch and wait mutation](evidence-08.md#accepted-slice--lease-fenced-continuation-dispatch-and-wait-mutation-fixture-backed)
- [Accepted slice — runner dispatch authority safe points](evidence-09.md#accepted-slice--runner-dispatch-authority-safe-points-steering-invalidation-and-emergency-stop)
- [Live evidence — second LAN device over TLS (2026-12-23)](evidence-06.md#live-evidence--second-lan-device-over-tls-2026-12-23)
- [Accepted slice — certificate-generation command and durable service enrollment-token store](evidence-09.md#accepted-slice--certificate-generation-command-and-durable-service-enrollment-token-store)
- [Accepted slice — impkeeper-owned enrollment-token issuance, retrieval and reissue](evidence-10.md#accepted-slice--synapbench-owned-enrollment-token-issuance-retrieval-and-reissue)
Accepted slice proposals are recorded in the [WP05 slice evidence](../WP05-orchestrator-slices.md).

- [Accepted slice — reverse-proxy and Unix-socket service modes in `impkeeper serve`](evidence-11.md#accepted-slice--reverse-proxy-and-unix-socket-service-modes-in-synapbench-serve)
- [Accepted slice — operator failover route in the headless CLI](evidence-12.md#accepted-slice--operator-failover-route-in-the-headless-cli)
- [Accepted slice — operator provider route file with vault/broker credentials in the headless CLI](evidence-13.md#accepted-slice--operator-provider-route-file-with-vaultbroker-credentials-in-the-headless-cli)
- [Accepted slice — LAN TLS product-API exposure in the service](evidence-14.md#accepted-slice--lan-tls-product-api-exposure-in-the-service)
- [Accepted slice — shared approval source for the write-capable service](evidence-15.md#accepted-slice--shared-approval-source-for-the-write-capable-service)
- [Accepted slice — write-capable product API exposure in the service](evidence-16.md#accepted-slice--write-capable-product-api-exposure-in-the-service)
- [Accepted slice — project isolation and canary proof over the production HTTPS flow](evidence-16.md#accepted-slice--project-isolation-and-canary-proof-over-the-production-https-flow)
- [Accepted slice — production HTTPS route](evidence-17.md#accepted-slice--production-https-route)
- [Accepted slice — brokered runner over loopback HTTPS](evidence-17.md#accepted-slice--brokered-runner-over-loopback-https)
- [Accepted slice — service wake of due `waiting_for_quota` tasks](evidence-18.md#accepted-slice--service-wake-of-due-waiting_for_quota-tasks)
- [Accepted slice — runner quota-failure failover](evidence-19.md#accepted-slice--runner-quota-failure-failover)
- [Accepted slice — WP02 broker provider credential and WP03 consent gate for the runner route](evidence-20.md#accepted-slice--wp02-broker-provider-credential-and-wp03-consent-gate-for-the-runner-route)
- [Accepted slice — real fixture project and verified source-line citation for the report tool](evidence-20.md#accepted-slice--real-fixture-project-and-verified-source-line-citation-for-the-report-tool)
- [Accepted slice — quota waiting-task due-time wake-up in the service](evidence-21.md#accepted-slice--quota-waiting-task-due-time-wake-up-in-the-service)
- [Accepted slice — product API read exposure in the service](evidence-22.md#accepted-slice--product-api-read-exposure-in-the-service)
- [Accepted slice — service loop worker over the durable queue](evidence-23.md#accepted-slice--service-loop-worker-over-the-durable-queue)
- [Accepted slice — restart recovery in the headless runner](evidence-24.md#accepted-slice--restart-recovery-in-the-headless-runner)
- [Accepted slice — headless task runner (durable single-task execution)](evidence-25.md#accepted-slice--headless-task-runner-durable-single-task-execution)
- [Accepted slice — checkpoint drift and stagnation detection](evidence-25.md#accepted-slice--checkpoint-drift-and-stagnation-detection)
- [Accepted slice — WP06/WP07 handover integration](evidence-26.md#accepted-slice--wp06wp07-handover-integration)
- [Accepted slice — source-labelled ETA values (with WP12)](evidence-26.md#accepted-slice--source-labelled-eta-values-with-wp12)
- [Accepted slice — session rotation and provider-change handover](evidence-27.md#accepted-slice--session-rotation-and-provider-change-handover)
- [Accepted slice — persistent emergency stop with selective owner release](evidence-27.md#accepted-slice--persistent-emergency-stop-with-selective-owner-release)
- [Accepted slice — explicit triggers and scheduling](evidence-28.md#accepted-slice--explicit-triggers-and-scheduling)
- [Accepted slice — loop detection with bounded stops](evidence-28.md#accepted-slice--loop-detection-with-bounded-stops)
- [Accepted slice — competing-write conflict records and explicit promotion](evidence-28.md#accepted-slice--competing-write-conflict-records-and-explicit-promotion)
- [Accepted slice — durable verified receipts and checkpoint links](evidence-29.md#accepted-slice--durable-verified-receipts-and-checkpoint-links)
- [Accepted slice — nested durable delegation slots](evidence-29.md#accepted-slice--nested-durable-delegation-slots)

## Accepted slice — reversible worktree file changes

- **Status:** accepted under the standing owner approval, fixture-backed; independent review fixes applied (not re-reviewed); [CI run 52136460340](https://github.com/Andre1Becker/ImpKeeper/actions/runs/52136460340) on `bb48bd9` passed all four jobs. [ADR 0182](../../../adr/0182-wp05-reversible-file-changes.md), [result](evidence-38.md#accepted-slice--reversible-worktree-file-changes-fixture-backed).
- **Objective:** Round 22 Q275 reversible operations: apply one worktree file change with a durably recorded inverse and revert it without overwriting later edits.
- **Non-goals:** generic or external-effect undo, re-execution of journalled effects, WP09/WP14 rollback, runner, service, CLI or UI wiring.
- **Allowed files:** storage, orchestrator, `impkeeper-security` path confinement, schema and contract constants, migration 0041, their tests and version literals, this brief, its evidence, the orchestrator contract, ADR 0182 and the affected roadmap rows.
- **Budget:** at most 2 agent-hours, €0; temporary worktrees and databases only.
- **Acceptance tests:** apply and revert round-trip for create, replace and delete; revert refused after a later edit; repeated revert writes nothing; foreign project or task and path escapes refused with zero bytes written; emergency stop refused; crash windows; upgrade from schema 40.

## Accepted slice — policy and impact-budget gate for file changes

- **Status:** accepted under the standing owner approval, fixture-backed; review findings addressed (not re-reviewed); [CI run 52143164709](https://github.com/Andre1Becker/ImpKeeper/actions/runs/52143164709) on `0591507` passed all four jobs. `95e5f09` lacked the DCO trailer; `446f6ce` reverts it and `0591507` re-applies it signed, without a force push. [ADR 0183](../../../adr/0183-wp05-file-change-authority.md), orchestrator contract 47, schema 41 unchanged.
- **Objective:** meet the two ADR 0182 preconditions for a caller: WP02 policy decision and Q279 impact budget.
- **Non-goals:** runner, service, CLI or UI wiring; an approval flow for `Ask`.
- **Allowed files:** orchestrator file changes, a read-only storage precheck, contract constant and literals, their tests, this brief, orchestrator contract, ADR 0183, roadmap.
- **Budget:** at most 1 agent-hour, €0.
- **Acceptance tests:** only `Allow` writes in both directions; over budget parks the task with no intent and no write; existing file-change tests stay green.
- **Evidence:** 10 reversible file-change tests passed, including denial in both directions and refusal of an invalid intent before a budget wait. Workspace Clippy passed with warnings denied. The independent review found validation after admission, the path grammar limit and two documentation gaps; intent validation now runs before admission, and the ADR, contract and changelog record the remaining limits.
