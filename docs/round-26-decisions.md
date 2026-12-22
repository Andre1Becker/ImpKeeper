# Round 26 — Compression-compatibility detection and per-action compression opt-out

On 2026-12-22 the owner asked for detection of whether models have problems with input/output compression: when a model recognizes that output was compressed and therefore cannot use the result, the action must run without compression in future. Search across `docs/roadmap.md`, `docs/work-plan.md`, the work-plan sections, the package briefs, the round records and ADRs found existing coverage: [Round 6](round-6-decisions.md) Q77–Q83 (deterministic filters, semantic compression only when justified with fixed skip conditions, fourth-request rotation and protected-context floors), Q92 (inspector exposes compression state) and Q93 (benchmark configurations and validated quality); [Round 7](round-7-decisions.md) Q102/Q103 (verified completion and failure attribution) and Q110 (tool selection from observed outcomes); [Round 22](round-22-decisions.md) Q281 (`experience` records); [Round 12](round-12-decisions.md) Q207 (provider-neutral context). The [context-engine contract](contracts/context-engine-contracts.md) records local skip labels (`local_only_external_blocked`, `profile_external_processing_blocked`, `compression_route_unauthorized`, `compression_sensitivity_blocked`, `compression_insufficient_benefit`, `compression_latency_exceeded`, `compression_cost_exceeded`, `compression_loss_risk_too_high`) but no path for a model to report that compressed content is unusable and no rule to suppress compression for that action afterwards. Gap: compression decisions are one-way (runtime to model) with no feedback, and the inspector shows compression state but no compatibility signal.

| Question | Source | Decision |
|---|---|---|
| Q312 | Accepted owner amendment (owner addition, 2026-12-22) | SynapBench detects when a model cannot work with compressed input or output: a model report that a result was delivered compressed and could not be used is recorded as a compression-compatibility signal naming the model and the affected action, distinct from a generic task failure, so it is observable in telemetry and the context inspector and usable as later evidence. A signal is recorded evidence and never authority. |
| Q313 | Accepted owner amendment (owner addition, 2026-12-22) | When a compression-compatibility signal exists for a model and action, subsequent executions of that action for that model apply no compression to the affected input or output and deliver the uncompressed content. Existing protected-context, privacy, isolation and size rules still apply; if the uncompressed content cannot fit, the existing rotate, change-model, restructure or ask path (Q76) is used instead of silently re-compressing. |

## Amendments and boundaries

- **Q312–Q313** extend Round 6 Q77–Q83: deterministic filters and semantic compression gates stay the default decision path; the owner addition adds a model-reported signal as an additional skip trigger that is recorded evidence, not a new authority.
- They extend Round 6 Q92 and Q93: compression state and compatibility signals are visible read-only; benchmark configurations still label estimates and validated quality separately.
- Round 7 Q105 and Q112 boundary: the per-action compression opt-out changes a runtime strategy, not instructions, skills, memory, security rules, grants, budgets, model activation, isolation, credentials, permissions or external processing; the owner can override or clear the suppression.
- Unchanged: local-only projects issue zero external compression requests (Q80); protected context is never silently truncated (Q76); the fourth semantic compression request still triggers rotation (Q83); secrets and hidden reasoning stay excluded.

This round authorizes no implementation, slice scope or budget.

## Open implementation points

- How the model reports the signal (dedicated structured field or tool call, marked response text, or a post-run usability check), which component validates it, and how repeated false signals and model attempts to suppress compression by manipulative output are bounded.
- Suppression scope: per model, per model and provider route, per action/tool, per task, or persisted across tasks and projects; whether it covers deterministic tool-output filtering only or also semantic context compression and handover summaries.
- What clears the suppression (a verified successful uncompressed run, owner action, expiry) and whether clearing follows the Q101 evidence classes.
- Whether the action stays uncompressed on other routes or providers or only where the signal was recorded.
- Where the signal is displayed and how it is retained and pruned (WP10/WP13, retention rules).

## Planned acceptance checks (not results)

- WP07 (Round 26): record a model report that compressed tool output could not be used; verify the signal is stored with model and action identity, is distinct from a generic task failure, and that the next execution of the same action for that model applies no compression and delivers uncompressed content.
- WP07/WP10: verify the signal is visible read-only in telemetry and the context inspector without secrets or hidden reasoning; when uncompressed content cannot fit, rotation, change-model, restructuring or asking (Q76) is used instead of silent re-compression; local-only and protected-context floors stay unchanged.
