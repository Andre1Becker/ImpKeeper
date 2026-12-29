# ADR 0200 — Deliver the canonical handover context to the target model through the compression-compatibility gate

- Status: accepted 2026-12-29 for beta C6 (WP07/WP10); implementation `dd79e7e4` with CI run [52621489279](https://github.com/Andre1Becker/ImpKeeper/actions/runs/52621489279) green on all four jobs and fixture evidence ([WP07 records-02](../packages/evidence/WP07/records-02.md#slice--compression-compatibility-wiring-in-runner-and-telemetry-beta-c6)); runner contract 39, telemetry contract 5
- Decision scope: WP07/WP10 beta C6; runner contract 39, telemetry contract 5. No migration (schema 49 unchanged), no event type, no new crate, no UI.

## Context

[ADR 0181](0181-wp07-compression-compatibility.md) recorded typed compression-compatibility signals and saturation markers with the gated calls `compress_action_output`, `request_semantic_compression` and `report_compression_incompatibility` ([context engine contracts](../contracts/context-engine-contracts.md) v7), but noted that no production path compresses content or produces reports. The WP07 continuation contract ([ADR 0050](0050-wp07-context-continuation.md), v2) builds and serves a canonical provider-neutral snapshot at a rotation+handover and requires the target capacity to hold its protected-context floor, yet the runner's continuation phase still sends only the goal message and never loads that snapshot.

Round 26 Q312/Q313 and beta row C6 ask that a known incompatible model/action skip compression and receive the uncompressed content, that the signal be observable in telemetry, and that protected context survive rotation and handover.

The report loop's only model-facing content is the goal (bounded 512 single-line characters, resume-bound) and the tool result citation (protocol JSON parsed verbatim by the runtime); neither can be compressed. The retained canonical handover snapshot is the one context the runner can deliver.

## Decision

- **Runner continuation delivery.** On a failover handover continuation the runner loads the retained canonical snapshot with `context_continuation` (using the failover `target_context_tokens` as the host capacity) and prepends the rendered entries to the single user goal message (keeping the report exchange's pinned role sequence and avoiding consecutive user messages). The snapshot entries are redacted stored entries and stay intact.
- **Gate before delivering.** The rendered context goes through `compress_action_output` with a fixed action token `handover_context`, the handover target model, `detect_category` and the filter maximum `MAX_FILTER_BYTES`, so no bound can truncate the bounded snapshot. `Compressed` delivers the filtered text and records one `compression` step outcome (fingerprint `handover_context:<handover_seq>`, step 2) under the claim; an existing outcome for the same attempt and handover sequence is kept and nothing is recorded again, so repeated resumes of the same handover attempt record it once. `Uncompressed` (active signal or saturation marker) delivers the content unchanged and records nothing; `DoesNotFit` is the Q76 path and fails closed with the fixed label `handover_context_too_large`. Because the bounded single-line entries cannot fold, the deterministic filter passes them through unchanged; the gate's runner effect is the decision and the recorded step outcome.
- **Fail closed.** A refusal from the snapshot load or the gate (`context_compression_signal_schema`, `context_schema`, `session_handover_schema`, `handover_context_missing`, `handover_context_too_small`, `context_continuation_*` or the propagation of their fixed labels) finishes the attempt `failed` with that label before any provider turn; the runner never silently compresses or skips the gate.
- **Q312 report stays explicit.** `report_compression_incompatibility` remains the only report path; no model-text parsing or provider field is invented (ADR 0181 rejected parsing model text).
- **Telemetry.** `UsageReport` gains `compression_signals` (`LabelledCount`, `calculated`): the count of active compression-compatibility signals in the task's project plus active saturation markers applying to the task (project scope and the task's own scope). The two signal tables join the shared telemetry schema guard and the CLI prints the count; no model, action, content or canary text is copied.
- **Versions.** Runner contract 38 to 39 and telemetry contract 4 to 5; schema 49, context engine 7, orchestrator 51 and provider 8 unchanged; no migration, event type or UI change.

## Consequences

- A handover continuation now carries the protected canonical context to the target model; a model that reported compressed content unusable receives it uncompressed and the owner can clear the signal.
- The positive control still proves deterministic filtering on the action-output path; in the runner the filter is a pass-through for the bounded snapshot, so a future compressible runner context must reuse the same gate call.
- Signals are project-wide evidence in telemetry (a count), not a per-model claim; the context inspector keeps the per-model detail.
- Automatic report production, runner semantic-compression requests and live evidence remain open.
