# ADR 0163 — WP10 provider-reported token usage as cost evidence

- Status: proposed 2026-12-26 under the standing owner approval; local fixture evidence only, no CI run or independent review yet ([brief](../packages/WP10-telemetry-analytics.md#current-slice--provider-reported-token-usage-evidence))
- Decision scope: recording the token usage of the headless runner's provider turns ([runner contract](../contracts/runner-contracts.md#provider-token-usage-evidence-version-32) version 32, [provider contract](../contracts/provider-contracts.md) version 6). No migration, event type, route or dependency.

## Context

The adapters parse usage and the storage layer has `record_cost_evidence`, but the runtime discarded the usage event and nothing called the store in production, so `usage-report` showed no token records for real runs.

## Decision

- The runner records usage where it makes the provider request, not in the runtime and not from persisted state. A replayed, resumed or finalized invocation makes no request and so writes nothing; no idempotency key is needed.
- Label `provider_reported`, cost label `unknown`, no cost and no pricing snapshot. An adapter that derived only `total_tokens` marks the event `calculated`; the total is not stored, so the stored counts are still the reported ones.
- A turn without reported usage writes nothing. An `unknown` record would add a row that no consumer needs and that the report would count.
- Adapters emit reported usage before the error of a failed or broken turn. Cancelled responses still carry none (ADR 0085).
- The write is not lease-fenced. It changes no task state or authority, and tokens spent by a released claim must still be counted.
- A failed write is fail-open for the task and loud in the outcome: the turn and tool effect proceed, nothing is retried, and `usage_unrecorded` counts the missing records. Failing the task would not recover the tokens and, after the report read, could only leave the effect for a resume that pays for another turn.

## Consequences

- Task event streams of `run` and `serve` gain `cost_evidence_recorded` events; event sequence numbers and telemetry traces shift accordingly. The UI event list already contains the type.
- The append follows the response and is a separate transaction: a process that dies in between loses that record, and nothing reports it. Closing this needs an intent row before each request.
- `usage_unrecorded` appears in the outcome of this invocation only; it is not durable.
- Counts the telemetry rules refuse (for example reasoning above output) are not clamped; they are reported as unrecorded. The runner uses only the OpenAI-compatible adapter. Anthropic reports cache reads outside `input_tokens`, so routing that adapter through the runner needs a normalization decision first.

## Rejected alternatives

- A collector in the runtime: it would have to pass usage out of every turn, including failed ones, and the runtime has no storage access.
- Block the task on a write failure: it repeats a paid provider turn after the owner resumes.
- A price table: prices are not invented (quota and failover contract); pricing stays carried forward.
