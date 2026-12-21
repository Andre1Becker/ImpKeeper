# ADR 0092 — Service loop worker over the durable queue

- Status: accepted under the standing owner approval with local fixture and gate evidence, independent review fixes and remote CI run [50855290070](https://github.com/Andre1Becker/SynapBench/actions/runs/50855290070) on `99271b9`
- Decision scope: WP05 service-loop module (`synapbench_orchestrator::service`), read-only claim-head peek `Database::peek_claimable_task` in `synapbench-storage`, `synapbench serve` command in `synapbench-cli`; orchestrator contract 37, provider contract 3 and SQLite schema 32 unchanged, no migration and no new event type; [runner contract](../contracts/runner-contracts.md) version 3 (`RUNNER_CONTRACT_VERSION = 3`)

## Context

The accepted headless runner executes exactly one invocation and requires the operator to pass the task id and goal on every call. Nothing kept watching the durable queue: a restarted service could not pick up an interrupted task on its own without being given the same arguments again, queued work was never served automatically and a running worker had no graceful stop between tasks (MVP task list items 2 and 4; the restart-recovery slice carried a service loop forward). The durable goal of a task already lives in its step-1 checkpoint and the claimable queue head is selected by one SQL query, so a worker loop could be built over the existing runner without a new table, event type or schema.

## Decision

- Add `synapbench_orchestrator::service` with `ServeRequest`, `ServeSeed`, `ServeTick`, `ServeSummary`, `validate_serve_request`, `serve_tick` and `serve_loop`. Each tick performs a read-only queue discovery and then at most one `run_next_task` invocation; the loop validates once, checks the stop file and the tick bound before every tick, sleeps the poll interval only after `idle` or `busy` ticks and stops on a stop condition.
- Extract the claim-head guard SQL and queue order of `claim_next_task` into one shared internal selection helper and expose `Database::peek_claimable_task(project_id, now)`: a read-only peek with the same guards (`task_leases`, uncertain journal, required started delegation slots, open write conflicts, halted emergency-stop tasks, escalated stagnation stops), the same emergency-stop refusal and the same `ORDER BY rowid ASC LIMIT 1`, without claiming, leasing, writing, bumping a version or emitting an event. Sharing one selection helper keeps the peek and the claim from drifting apart for any guard.
- Discovery reads the project's tasks in insertion order (`Database::list_tasks`) and the claimable head; the earliest task in insertion order that is the claimable head or a crashed-worker task (`planning`, `running`, `verifying`) decides the tick. A queued claimable head or a crashed candidate with an expired or missing lease is runnable; a due `retrying` claimable head is skipped with `retrying_head` only when it is the earliest candidate; a crashed candidate with an active lease never hides a later runnable candidate and is reported as `busy`/`lease_active` when no later runnable candidate exists, taking precedence over a later due `retrying` head instead of turning into a `head_skipped` stop. Tasks in every other non-terminal state are never candidates and never hide a later runnable candidate, matching the claim selection.
- A runnable candidate takes its goal from the `goal` string of its latest retained checkpoint; a candidate without a durable goal string is never run, yields `skipped`/`goal_missing` and stops the loop with `head_skipped`. A configured seed (`task_id`, `goal`) is submitted once only when the queue has no runnable or active-leased candidate and the seed task does not exist yet; an existing seed task runs through the ordinary discovery and uses the seed goal only while it has no retained goal checkpoint.
- Fail closed instead of spinning or skipping a stuck head: `skipped` and `error` ticks stop the loop (`head_skipped`, `runner_error`), a storage error during discovery and a runner error become an `error` tick with the fixed `RunnerError::label()`, and `serve` exits 1 after printing the summary for those stops while `tick_limit` and `stop_requested` exit 0, and exits non-zero without tick or summary lines for validation and storage errors (exit 1) or usage errors (clap exit 2). `serve_loop` validates once and runs an internal unvalidated tick, so a mid-loop refusal becomes an `error` tick and the loop still ends with a summary; the poll sleep is skipped when a stop condition is already met, so a tick bound or an existing stop file never waits through the poll interval. `ServeTick` and `ServeSummary` have fixed key sets and order, both reporting `contract_version = 3`.

## Consequences

- A restarted `synapbench serve` invocation without `--task`/`--goal` discovers an interrupted task from the durable queue, reads its goal from the retained checkpoint and resumes it through the accepted restart-recovery path without repeating the completed tool call or asking for an approval.
- A bounded loop submits a fresh seed task once, completes it and then idles until the tick limit; a stop file requests a graceful stop between ticks; queued tasks with durable goals are served in the same insertion order the queue claim uses.
- A head without a durable goal or a due `retrying` head is never silently skipped: the loop stops with `head_skipped` and leaves every task, lease and event untouched, so an operator can fix the condition.
- Waiting tasks stay `waiting` (no auto-resume and no quota due-time wake-up in this slice); the loop keeps polling for other work.
- The service loop binds no HTTP server and reaches no live route, credential or failover; a concurrent external claim between discovery and the runner's claim keeps the existing `queue_head_mismatch` behaviour.

## Alternatives rejected

- Let the loop pass the task id and goal from CLI flags only (no discovery): a restarted service could not resume an interrupted task on its own, which is exactly the MVP restart check.
- Duplicate the claim selection SQL in a read-only query: two copies of the guard SQL drift apart on the next guard change; one shared internal helper keeps peek and claim identical by construction.
- Add a `goal` column or a submission table (schema migration): the durable goal already lives in the retained checkpoint, and tasks without one fail closed instead of needing a new durable record in this slice.
- Mark a skipped head blocked or requeue it automatically: the service owns no authority to change task control state; stopping fail-closed keeps the operator in control.
- Keep polling past a skipped head or a runner error: that would spin on the same condition and hide it from the operator.

## Follow-ups

Product-API read exposure from the service, live HTTPS route with vault/broker credentials and consent store, waiting-task auto-resume and quota due-time wake-up in the service, WP13 write/control routes, quota failover and route switch to provider B, project-B fixture isolation proof, trace/usage report, WP05 closure, Gate C and live evidence remain open.
