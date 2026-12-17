# Round 12 — Owner amendments: unbounded clarification waits and provider-neutral context storage

On 2026-12-17 the owner added two requirements to the harness behavior. This round records them as owner amendments; Q206–Q207 extend [Round 3](round-3-decisions.md), [Round 4](round-4-decisions.md), [Round 6](round-6-decisions.md) and [Round 9](round-9-decisions.md). No implementation, package scope or budget is authorized by this round; the affected packages add their own acceptance checks when their slices are scoped.

| Question | Source | Decision |
|---|---|---|
| Q206 | Accepted owner amendment (owner addition, 2026-12-17) | Clarification questions asked by a model to the user have no time limit. The waiting task stays persisted across restarts and disconnects until the owner answers, steers or cancels it; there is no automatic timeout, expiry, default answer or denial based on elapsed time, and silence never counts as consent. This applies to clarification questions only: approval, credential and other fail-closed requests keep their expiry and revalidation rules from Round 4 and Round 5. |
| Q207 | Accepted owner amendment (owner addition, 2026-12-17) | Store task, session and conversation context in a provider-neutral local form owned by the context engine, so any authorized model or provider can continue the same task or conversation where possible. Provider-native caches, session IDs and reasoning handles are optional ephemeral accelerators and never authoritative; a context switch must not depend on them. Lossy provider-specific content is kept only as the normalized canonical record with an optional redacted provider reference, never reconstructed or fabricated. Hidden chain-of-thought stays excluded per Round 10. |

## Amendments and boundaries

- **Q206** refines the Round 5 `waiting` state for the input reason: the reason and the pending question are persisted with no deadline, and a timer cannot expire, answer or deny the question. Owner answers, steering and cancellation remain the only transitions out of that wait. Approval expiry and grant revocation stay fail-closed per [Round 4](round-4-decisions.md).
- **Q207** extends the provider-neutral handover in Q31 and Q84 from failure recovery to routine persistence: the canonical context is stored provider-neutrally and is the source for every model and provider, not a provider-specific transcript. Round 6 Q85 context layers and Round 4 redaction and project isolation still apply. "Where possible" acknowledges provider formats that cannot be represented losslessly; the gap is recorded rather than hidden.
- Per Round 9 Q147/Q163, switching model or provider must not silently discard or duplicate task context, and disconnects preserve the same durable context.

## Open implementation points

- How task deadlines and budgets account for an unbounded clarification wait (for example, whether waiting time consumes a task deadline) is not decided here and must be fixed in the implementing slice. Fixed by the owner on 2026-12-17 in [Round 18](round-18-decisions.md): Active-work time budgets exclude all waits, pauses, stops, reconciling and queued gaps; an absolute configured deadline stays wall-clock and is not paused by waits, with the wait or pause reason shown instead of an ETA and the stored value `unknown` for the whole wait, recomputed against the remaining clock after resume; a known quota reset stays separate on `next_eligible_at`.
- Which canonical context fields and provider references are persisted, and their retention, belong to WP07 and the WP05/WP06 handover contracts.

## Planned acceptance checks (not results)

- WP05/WP13: Pose a clarification question from a fixture model and advance the injected clock past any configured timeout; verify the task stays in the persisted waiting-input state across restart and disconnect with no automatic timeout, default answer, denial or inferred approval, and resumes only on an owner answer, steer or cancel. Advance the same clock on an approval request to verify its fail-closed expiry is unchanged.
- WP03/WP06/WP07: Persist context for a task, switch to a different authorized provider and model mid-task, and continue from the stored provider-neutral context with no dependence on provider session IDs, caches or reasoning handles. Verify a missing provider cache still permits continuation and that lossy provider-specific content is recorded, not fabricated.
