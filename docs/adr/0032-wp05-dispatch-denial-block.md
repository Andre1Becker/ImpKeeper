# ADR 0032 — Block a parent on denied host dispatch

Status: accepted; owner accepted 2026-12-18 under the standing owner approval based on local fixture/gate evidence and passing remote CI run 50051947429 on `781f736`.

## Decision

`Scope::dispatch_durable` calls `run_durable` and, only on `DurableError::Authority`, blocks the parent for both required and optional requests. It returns the original denial only after commit. In one immediate transaction, validate the original delegation fence, release the lease, clear eligibility, increment the task version and append a status event with the fixed denial reason. A stale fence or write failure returns a storage error without a partial transition. No denied dispatch consumes admission budget or reserves a slot. The low-level `run_durable` remains non-mutating on denial.

## Trade-off

[ADR 0030](0030-wp05-delegation-dispatch-authority.md) leaves disposition to the host. Require explicit intervention rather than a timed wait: no retry time or checkpoint is guaranteed. A pre-admission denial is not an optional worker failure. Blocking interrupts other outstanding slots under the old fence; existing reconciliation rules apply. This is not a transaction across WP02 and SQLite. No schema change.
