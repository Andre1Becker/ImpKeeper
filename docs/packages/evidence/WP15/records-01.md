# WP15 · Records 01

[Brief](../../WP15-integration-release.md)

## Proposed batch — MVP live-evidence preparation

Proposed 2026-12-25 under the standing owner approval. Objective: turn the open owner-executed live evidence of the [MVP task list](../../../mvp-task-list.md) into repository scripts that are proven against the loopback rule-enforcing fixture provider, so that each owner run is one command with printed `ok`/`FAIL` checks.

1. Project isolation and canary proof (item 4): `scripts/mvp/live-isolation.sh`.
2. Redacted trace, usage report and comparison with an uninterrupted run (item 9): `scripts/mvp/live-report.sh`.
3. UI-attached close/restart and second-device TLS access on a provider route (items 2 and 3): `scripts/mvp/live-remote.sh`.
4. Write/control route evidence (item 5): `scripts/mvp/live-controls.sh`.
5. Independent pre-demonstration review of the live path (item 11, review part only).

Allowed paths: `scripts/mvp/`, `crates/impkeeper-cli/tests/`, `docs/runbooks/mvp-demo.md`, this brief and its evidence file, the MVP task list. No production Rust, schema, contract or dependency change; findings that need one are recorded and carried forward. Budget: 4 agent-hours, no live provider call, no real credential. Acceptance: each script runs unchanged in a Rust test over loopback TLS, fails closed in at least one negative case, never prints a secret and never modifies the source route or stores. Fixture results are not live evidence and close no MVP item.

## Current slice — independent pre-demo review

Objective: review the documented MVP path at `4e50dc4` (including the follow-up fixes in `ce85c3c`), resolve demo-relevant findings, stabilize the in-flight pause/resume test and classify existing live evidence without sending a request. Scope: the demo scripts, runbooks, MVP status and owning implementation/tests only where a specific finding requires a fix. Use read-only GitHub CI and live-artifact inspection, local Rust/Node/loopback fixtures and independent reviewers. Budget: one review/fix slice, €0 provider spend, zero agent live provider requests, no credential retrieval; retained owner run directories are read-only.

Acceptance: record the base CI result, independent findings and dispositions; reproduce or explicitly exercise the failing test ordering and run adjacent fixtures; distinguish retained live evidence from local verification; give the owner the bounded two-provider run and comparison commands. The owner executes the demonstration; no package closure or gate exit is in scope.

## Accepted slice — single-task MVP sequence

Proposed 2026-12-26 under the standing owner approval. Objective: one owner command drives one task ([work plan](../../../work-plan/mvp.md#mvp-acceptance-scenario--recover-a-coding-task-remotely) steps 1–5) through the approved read, a client disconnect observed while the task is `running`, the injected quota error after the confirmed read, a service restart, the handover to provider B and a TLS client reconnect that replays from a cursor persisted on disk, then anonymous and revoked denial and a canary-checked export. The fallback denial is a step of the main run (service 1), not a separate variant.

Already covered separately (not rebuilt): the injected 429 with handover and denial in one invocation ([runbook section 7](../../../runbooks/mvp-demo.md#7-quota-error-injection-at-the-adapter-boundary-provider-b-handover-and-fallback-denial)); restart with primary-route retry after a parked wait; `scripts/mvp/live-remote.sh` and its client (restart and replay, primary route only, approval checkpoint before the read); `scripts/mvp/live-browser-remote.mjs` (browser closed before the task runs). Missing: these on one task, and a disconnect observed during `running`.

Allowed paths: `scripts/mvp/`, `crates/impkeeper-cli/tests/`, `docs/runbooks/mvp-demo.md`, this brief and its evidence file, the MVP task list; `crates/impkeeper-security/src/remote.rs` only for `Cache-Control: no-store` on the administrator enrollment-token issue and reissue responses. No schema, contract or dependency change. Budget: 3 agent-hours, no live provider call, no real credential. Acceptance: the unchanged script passes end to end over loopback TLS against fixture providers (same task id, one confirmed read, cited answer, disconnect during `running`, lossless replay, denials, canary absent from the export and from fixture-observed model input), fails closed on a repeated live step, and the browser disconnect is checked locally outside CI. MVP items 9 and 11 stay open until the owner runs it.

## Slice history

Accepted slice proposals and their results are recorded verbatim in the [WP15 slice evidence](../WP15-integration-release-slices.md). New accepted slices add one line here and their detail there.

- [Accepted slice — reproducible MVP demo fixture and runbook (fixture-backed)](evidence-01.md#accepted-slice--reproducible-mvp-demo-fixture-and-runbook-fixture-backed)

## Result

Per-slice results are in the [slice evidence](evidence-02.md#result):

- [Owner live run — single-task sequence over LAN TLS, 2026-12-27](evidence-04.md#owner-live-run--single-task-sequence-over-lan-tls-2026-12-27)
- [Single-task MVP sequence result (fixture-backed; accepted under the standing owner approval)](evidence-03.md#single-task-mvp-sequence-result-fixture-backed-2026-12-26)
- [Independent pre-demo review](evidence-03.md#independent-pre-demo-review)
- [MVP live-evidence preparation result (fixture-backed; open live-path findings listed)](evidence-02.md#mvp-live-evidence-preparation-result-fixture-backed-2026-12-25)
- [Reproducible MVP demo fixture and runbook result (fixture-backed, independently reviewed, accepted under the standing owner approval)](evidence-02.md#reproducible-mvp-demo-fixture-and-runbook-result-fixture-backed-independently-reviewed-accepted-under-the-standing-owner-approval)
