# ADR 0159 — WP05 bounded quota-wake retry and non-fatal refused wake

- Status: accepted 2026-12-25 under the standing owner approval with local fixture/real-process evidence and passing implementation CI run [51852250136](https://github.com/Andre1Becker/ImpKeeper/actions/runs/51852250136) on `4a06b41` ([result](../packages/evidence/WP05-orchestrator-slices.md#accepted-slice--bounded-quota-wake-retry)).
- Decision scope: the durable wait attempt of the runner failover path, what happens when the attempts are used up, and what the service loop does when a wake is refused ([runner contract](../contracts/runner-contracts.md) version 31). No migration, event type, route or dependency.

## Context

The [WP15 live-path review](../packages/evidence/WP15-integration-release-slices.md) (finding 1) blocks the denial demonstration. Both claims were reproduced with a real `impkeeper serve` process and a loopback TLS fixture:

- The command line passes `wait_attempt = 0` on every invocation, so the backoff of [ADR 0157](0157-wp05-quota-wait-default-base-10s.md) stayed at its base delay and `max_attempts` was never reached. A quota failure does not count against the circuit breaker, so nothing else limited the primary retries of [ADR 0146](0146-wp05-quota-wake-primary-retry.md).
- A refused wake (for example `quota_still_exhausted`) ended the service with `head_skipped`, which also closed the product API.

## Decision

- The runner takes the wait attempt from durable state: the number of the task's failover decisions of class `quota` without a selected route. Each such decision is written in the same transaction as its wait, so the count survives a restart. A host-supplied `wait_attempt` stays as a lower bound.
- A reported reset that is not strictly in the future is ignored and the backoff applies. Once the attempts are used up, a reported reset is ignored as well.
- An exhausted wait plan no longer fails the task. The runner parks it as `waiting` with wait reason `quota`, resume policy `manual` and no due time, through the lease-fenced waiting transition, and reports `quota_wait_exhausted`. The owner decides: resume (one more request) or cancel.
- A refused wake of any waiting task does not stop the service loop. The loop defers that task for 5 seconds (in memory only), so later tasks still run and the refusal repeats at most once per 5 seconds. `retrying_head` still stops with `head_skipped`.

## Consequences

- With the default policy a quota that stays exhausted costs at most five automatic primary requests after the first failure.
- A primary retry is still a real request when nothing durable says that the quota is exhausted; it is the only way to learn that the quota came back. A demonstration that must not spend uses a long `failover.wait` or stops the service.
- `--inject-quota-at-request` keeps counting per invocation. A wake invocation makes one request, so `N = 2` does not inject into it.
- The count covers the whole task. An owner resume after exhaustion does not reset it.
- Waits outside the failover path (rate limit, first turn, handover target, version-1 route) keep their behaviour: they follow only a reported reset and have no attempt limit.

## Rejected alternatives

- A wait-attempt column: it needs a migration, and the decision records already hold the number.
- Keeping the exhausted task in `waiting_for_quota`: that needs a new lease-fenced storage write or a change of the quota-failover handler contract.
- Sleeping on the refused candidate: later tasks would never run while the earlier wait is refused.
