# ADR 0163 — WP10 provider-reported token usage as cost evidence

- Status: proposed 2026-12-26 under the standing owner approval; local fixture evidence only, no CI run yet; one independent review, findings fixed, not re-reviewed ([brief](../packages/evidence/WP10/records-02.md#accepted-slice--provider-reported-token-usage-evidence))
- Decision scope: recording the token usage of the headless runner's provider turns ([runner contract](../contracts/runner-execution-contracts.md#provider-token-usage-evidence) version 32, [provider contract](../contracts/provider-contracts.md) version 6). No migration, event type, route or dependency.

## Context

The adapters parse usage and the storage layer has `record_cost_evidence`, but the runtime discarded the usage event and nothing called the store in production, so `usage-report` showed no token records for real runs.

## Decision

- The runner records usage where it makes the provider request, not in the runtime and not from persisted state. A replayed, resumed or finalized invocation makes no request and so writes nothing; no idempotency key is needed.
- Label `provider_reported`, cost label `unknown`, no cost and no pricing snapshot. An adapter that derived only `total_tokens` marks the event `calculated`; the total is not stored, so the stored counts are still the reported ones.
- A turn without reported usage writes nothing. An `unknown` record would add a row that no consumer needs and that the report would count.
- Adapters emit reported usage before the error of a failed turn whose response body was received (provider error event, stream without terminator). Cancelled responses still carry none (ADR 0085). A transport failure while reading (reset, timeout, cut-off chunk, oversized response) drops the body, so nothing is recorded or counted as unrecorded.
- The event is stamped with the raw injected clock, like the runner's other events, and does not advance the clock watermark. A watermark-ahead stamp followed by raw-clock events made `usage-report` refuse the task permanently (`telemetry_payload`). This amends ADR 0048; the reader stays strict.
- The write is not lease-fenced. It changes no task state or authority, and tokens spent by a released claim must still be counted.
- A failed write is fail-open for the task and loud in the outcome: the turn and tool effect proceed, nothing is retried, `usage_unrecorded` counts the missing records and `usage_unrecorded_label` names the first write error. Failing the task would not recover the tokens and, after the report read, could only leave the effect for a resume that pays for another turn.

## Consequences

- Task event streams of `run` and `serve` gain `cost_evidence_recorded` events; event sequence numbers and telemetry traces shift accordingly. The UI event list already contains the type.
- The append follows the response and is a separate transaction: a process that dies in between loses that record, and nothing reports it. Closing this needs an intent row before each request.
- `usage_unrecorded` and its label appear in the outcome of this invocation only; they are not durable, and are lost when a later step of the same invocation (fresh or continuation) ends in a `RunnerError` instead of an outcome.
- Events other than cost evidence that are stamped with the effective clock (for example quota and failover records) can still precede raw-clock events while the wall clock is behind the watermark; this slice does not change them. A fixture probe confirmed that a route A to route B failover under a watermark 5 s ahead still ends in `telemetry_payload`; [ADR 0164](0164-wp10-out-of-order-clock-telemetry.md) resolved that open decision by keeping the writers on the gate clock and making the readers tolerant.
- Counts the telemetry rules refuse (for example reasoning above output) are not clamped; they are reported as unrecorded. The runner uses only the OpenAI-compatible adapter. Anthropic reports cache reads outside `input_tokens`, so routing that adapter through the runner needs a normalization decision first.

## Rejected alternatives

- A collector in the runtime: it would have to pass usage out of every turn, including failed ones, and the runtime has no storage access.
- Block the task on a write failure: it repeats a paid provider turn after the owner resumes.
- A price table: prices are not invented (quota and failover contract); pricing stays carried forward.
