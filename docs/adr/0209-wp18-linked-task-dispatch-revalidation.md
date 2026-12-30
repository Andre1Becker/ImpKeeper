# 0208 — Revalidate the chat route gate and configure the impact budget on the serve chat path

- Status: accepted under the standing owner approval for beta H2
- Work package: WP18 (beta H2 follow-up), WP05

## Context

Chat replies and the linked tasks they create pass the shared route gate (project preset, stored route scope and durable quota/breaker/fault state) when the task is created (`ChatService::admit_route`), but the serve loop runs the task later without re-checking it (ADR 0192). The runner already admits `read_test_report` against a configured impact budget before its provider turn (ADR 0178), but `serve` never configures a host policy, so a budget cannot exist on that path.

## Decision

- Move the chat route gate into one shared read-only helper (`route_gate` in `impkeeper-orchestrator/src/failover.rs`) used by `ChatService::admit_route` and by the runner: a conversation-linked task re-runs it once at phase entry (before any checkpoint, approval or journal write) and again before every provider turn of the fresh and continuation phases. Refusal ends the task through the runner's normal `finish_failed` path with the existing gate label (`provider_policy_denied`, `new_work_moved`, `no_eligible_route`) before the refused provider request; a store failure stays a runner error. Tasks without a conversation link keep the documented serve behavior.
- Add the optional `impkeeper serve --impact-budget <json>` input. It parses the existing `ImpactBudget` object, validates its bounds with the existing checks and sets the existing host `PolicyEngine` for the served project; no new budget evaluation or storage path is added.

## Consequences

- A quota or route-policy change between task creation and dispatch takes effect before the provider turn; a parked read task that wakes after the quota was exhausted fails with the gate label instead of dispatching.
- The per-turn re-check evaluates the task's active route only; a store failure inside a provider turn fails the task with `source_unavailable`, while a phase-entry store failure stays a runner error.
- `serve` can enforce per-project impact budgets; without the flag nothing is evaluated or written, as before.
- No schema, product API, event or UI change; runner contract 40 (new optional serve flag and revalidation).
- Only the `read_test_report` task path is covered by a fixture; plain API-submitted tasks keep their documented behavior.

## Rejected alternatives

- A second check inside `ChatService` at reply end only: it would not cover a task that waits for approval or restarts before its run.
- Applying the gate to every task: the plain task submit route documents that it ignores the registry preset; changing that is outside H2.
- A parallel budget store or task field: the existing host policy and `admit_host_action` already define the semantics and ledger.
