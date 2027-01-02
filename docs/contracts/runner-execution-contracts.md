# Runner contract — tool loop, safe points and usage evidence

Provider tool turn, citation verification, authority safe points, lease fencing, task controls and token usage evidence of the [runner contract](runner-contracts.md). The [field table](runner-contracts.md) states the version; history is in the [changelog](changelog/runner-contracts.md).

## Provider-compatible tool turn

- The runtime adds one system message to every report turn. It names the `read_test_report` argument `project` with the current project id and the exact citation format: one JSON object with the keys `test`, `file` and `line`. The goal and the checkpoint are unchanged.
- Since runner contract 41 the fresh runner exchange also offers one additive repository-confined read tool, `read_repository_file`, with the single string argument `path` (relative to the project root) beside `read_test_report` (first). The tool list, instructions and first-turn acceptance are unchanged for `run_report` callers without a repository hook. The runtime accepts at most one tool dispatch and one continuation provider turn per fresh exchange (`tool_turn_limit` refuses a further tool call before any path check or dispatch).
- The continuation turn replays the assistant tool call (with any text the model sent beside it) followed by the `tool` message carrying the same `tool_call_id`. A resumed or handed-over continuation has no original call; it uses the fixed id `synread01` (nine ASCII alphanumerics) with empty assistant text.
- The continuation turn declares no tools and requests JSON output mode (`response_format` `json_object`); the strict citation comparison is unchanged. For a repository read the continuation turn declares no tools, keeps plain-text output and requires one non-empty text answer from the replayed read result; a resumed repository continuation uses the same fixed id `synread01` and `read_repository_file` call.
- A tool conversation with a DeepSeek model (`model_id` prefix `deepseek-`) sends `"thinking": {"type": "disabled"}`; reasoning is never stored or replayed. The operator route file is unchanged.
- One turn accepts at most 64 structural events (tool call, usage, terminal). Text and reasoning fragments are bounded by their bytes (1 MiB per turn, an empty fragment counts one byte), not by their number; the answer text stays bounded by the report limit.

## Report worker citation verification

The `impkeeper-report-worker` verifies the citation before printing it.

- After the sandbox is applied and the bound report is read (at most `MAX_REPORT_BYTES`), the worker parses it with the runtime `Citation` rules, opens the cited `file` relative to the project root (safe relative name: non-empty components of ASCII alphanumerics, `_`, `.` or `-`, no `.`/`..`, at most 160 characters; the WP02 `read` Landlock profile refuses a symlink that leaves the root, an in-root symlink is followed), reads at most `MAX_SOURCE_BYTES = 262_144` bytes as UTF-8 and requires `impkeeper_runtime::citation_declared_in`: the 1-based cited line exists and, after leading whitespace and optional `pub`, `pub(crate)` or `async` qualifiers, starts with `fn <name>(`, where `<name>` is the last `::` segment of the cited test.
- Verification failures that return (unparseable report, unsafe or missing file, oversized or non-UTF-8 source, line past the end, declaration mismatch, kernel denial) exits with status 5 and prints nothing after the `started` handshake; the runtime maps the non-zero exit to `report_unavailable`, so the runner follows its pre-confirmation path (dispatched effect marked uncertain, task `reconciling`, no step-2 checkpoint, no continuation provider turn).
- This is a lexical line check, not Rust parsing: neither test attributes, comment or string context, nor module paths are verified.
- Hard-link provenance is not checked.
- An operation that does not return is still subject to the existing worker deadline.
- On success the worker prints the unchanged report bytes, so the `Citation`, receipt, checkpoint and continuation are unchanged.
- The in-repository fixture project `fixtures/mvp/project-a` (standalone crate, not a workspace member) declares the failing test `rejects_empty_name` on line 27 of `src/validation.rs` and binds `reports/test-report.json`; `fixtures/mvp/project-b` holds project-B canaries that a project-A task never reads.

## Runner dispatch authority safe points

- **Safe-point order and labels.** A shared read-only safe-point check first reads the durable emergency-stop task gate (`emergency_stop_active` while active, `emergency_stop_not_released` for a halted task not selected by a release), then the durable steering records: a listed invalidated approval id matching the runner's bound `read_test_report` approval yields `approval_invalidated`, and an invalidated checkpoint step the safe point relies on or produces yields the new fixed label `steering_invalidated`. The check writes nothing and calls no provider or tool.
- **Fresh phase.** The runner checks the stop and steps 1–2 before the initial goal checkpoint, and after resolving or reusing the approval and before the first provider turn (including the bound approval-id invalidation check). A refusal blocks the task with the fixed label before any provider request, tool dispatch or journal row; the initial checkpoint saved before the second check is retained.
- **Dispatch gate.** The existing dispatch gate rechecks the stop, step 1–2 invalidations and the bound approval invalidation before the lease heartbeat, journal payload redaction check and journal preparation. A mid-turn steering record or stop blocks the tool dispatch before any journal row is written; the gate reports the fixed label.
- **Pre-continuation gate.** The runtime gains one optional fail-closed `DispatchControls::continuation_gate: Option<ContinuationGate<'a>>` (`pub type ContinuationGate<'a> = Box<dyn FnMut() -> Result<(), &'static str> + 'a>`), invoked once after the `report_read` hook and before the continuation provider turn.
  - `Ok(())` appends the fixed `continuation_gate_allowed` event and continues; `Err(label)` ends the run as `Outcome::HookFailed` with that fixed label and runs no continuation provider turn.
  - The runner's continuation gate checks the stop and step 2–3 invalidations: a refusal on a confirmed effect blocks the task with the fixed label, keeps the step-2 checkpoint and confirmed journal receipt, and reports outcome `failed`, status `blocked` and `journal_state = confirmed`; a pre-confirmation hook failure keeps its accepted behaviour.
- **Completion safe points.** The fresh and `run_continue` completion paths check step 2–3 steering invalidations again immediately before saving the completion checkpoint and finishing, so a steering record that lands during the continuation provider turn blocks completion and retains the step-2 checkpoint and confirmed receipt (emergency-stop activation during that turn remains stop-safe: finish records observed already-finished work).
  - `run_continue` checks the stop and step 2–3 invalidations before its continuation provider turn; `finalize_from_checkpoint` checks step 2–3 invalidations before completion and leaves the stop-safe finish path available for already-finished work.
  - A refusal blocks the task with the fixed label, retains the confirmed receipt and all checkpoints and performs no provider turn or completion.
- **Blocking semantics and sticky invalidations.** Steering refusals block through the lease-fenced `block_delegation_parent` path pairing the refreshed current task version with the claim's lease and attempt (a stale, expired or foreign lease cannot block); stop refusals block through the stop-allowed `Orchestrator::block` path with the observed current version.
  - Both clear the lease, never erase a checkpoint, journal row or event, and report `outcome = failed`, `status = blocked`, `reason = label`, the blocked `task_version` and the retained `journal_state`.
  - `StorageError::Emergency(label)` maps to its fixed label in the runner error labels instead of `storage_error`.
  - The append-only steering invalidation record is sticky: an explicit operator resume or retry of a task blocked by `steering_invalidated` or `approval_invalidated` reaches the same safe point and blocks again (no automatic invalidation clearing exists in this slice; a new task or a future explicit invalidation-resolution slice is required).
  - A narrow concurrent task-version or emergency transition between the read-only safe point and the block/mutation transaction fails closed with the storage error label instead of the blocked outcome.

## Lease-fenced continuation dispatch and wait mutation

- **Continuation re-fence.** The fresh pre-continuation gate and `run_continue` renew the lease with `heartbeat` immediately before the continuation provider turn after the authority safe-point checks; a missing, stale or expired lease returns outcome `failed` with fixed reason `lease_lost`, the observed status and `task_version`, the retained `journal_state`, no further provider turn and no further write.
  - `finish_failover` renews the lease immediately before invoking the provider-failure handler and returns the heartbeat's fixed storage label (`stale_lease`, `lease_expired` or `lease_not_found`) with the observed status, observed `task_version` and retained journal state without calling the handler.
  - A hook denial with label `lease_lost` on a confirmed report read keeps the accepted hook-failure path (no safe-point block).
- **Fenced waiting transition.** `Database::mark_waiting_fenced(request, proof, clock, redactor)` and `Orchestrator::wait_fenced` validate the task version and the supplied lease proof (owner, epoch, expiry) inside the same IMMEDIATE transaction as the waiting transition, returning `lease_not_found`, `stale_lease` or `lease_expired` with no task, lease, event, checkpoint, journal or wait mutation on failure; existing `mark_waiting`/`wait` keep their unfenced behaviour.
  - `finish_waiting` uses `wait_fenced` with the claim's lease proof and maps a lease refusal to outcome `failed` with the storage label, observed status, observed `task_version` and retained journal state.
- **Fenced failover application.** `Database::apply_failover_fenced(draft, proof, clock, redactor)` validates the lease proof inside the same IMMEDIATE transaction as the failover decision and action before any decision/action persistence; `Database::apply_failover` keeps its unfenced behaviour.
  - `Orchestrator::handle_provider_failure_fenced(draft, proof, clock, random, redactor)` validates the proof before breaker/requirements writes and passes it to every application branch; existing handle-provider-failure entry points keep their accepted behaviour.
  - The runner calls the fenced handler for the executing-state attempt and keeps the accepted unfenced second handler call after a failed finish for `handover_task_state`.
  - A lease refusal returns outcome `failed` with the storage label, observed status, observed `task_version` and retained journal state and persists no decision, wait or handover row.
  - The pre-transaction proof check precedes breaker/requirements writes; a lease expiry or steal in the narrow window between that read-only check and the failover transaction still leaves only the breaker failure or health-clock observation of the refused attempt while the in-transaction proof check prevents any decision, wait or handover write (and any task/attempt/lease/event mutation).
- The fenced wait and failover APIs are additive and the unfenced APIs keep their accepted validation order and behaviour.

## Task controls during an invocation

A task control (`pause`, `stop` or `cancel`) can release the lease while an invocation runs ([ADR 0158](../adr/0158-wp13-pause-at-retained-checkpoint.md)).

- The in-flight provider call is cancelled ([Cancelling an in-flight provider call](#cancelling-an-in-flight-provider-call)).
- A control that lands after the last signal check is caught when the call returns: the fresh path checks the lease and drops the answer of a released claim, so it consumes no approval and starts no tool step.
- On a resumed continuation, which has neither, the next lease heartbeat refuses the answer and the outcome is `failed` with reason `invalid_transition`.
- When a later `finish`, `wait`, fenced failover or safe-point block is refused (`invalid_transition`, `version_conflict`, a delegation fence, or `lease_not_found` on a task that is no longer active) and the invocation no longer holds its lease, the outcome is `failed` with reason `lease_lost`, the current `status` and `task_version`, and the counters of the work already done.
- A heartbeat refusal before that keeps its own storage label.
- The claim takes the task only while it is still `queued`, so a control landing just before it cannot hand the invocation the next task.
- The service loop keeps running.
- A task that a control moved out of the queue between discovery and the run (`task_not_queued`) is an `idle` tick.

## Cancelling an in-flight provider call

Decisions are in [ADR 0168](../adr/0168-wp05-cancel-in-flight-provider-call.md).

- **Signal.** Every provider call of `run` and `serve` carries a cancellation signal read from durable state on the runner's connection, at most once per 100 ms: the claim's lease is gone or has another epoch (pause, stop, cancel, pause and resume), or the emergency stop blocks the task. A failed read cancels nothing.
- **Reach.** It is consulted before the transport is called, again after connection setup and before the request is written, during blocked and stalled reads of the response (headers and body), between body chunks and between stream lines. Name resolution, TCP connect, TLS handshake and the request write are not interrupted: connect, handshake reads and writes and request writes are each bounded by the request timeout per operation, and name resolution is not bounded by it at all.
- **Outcome.** A released claim ends as `failed`/`lease_lost` with the owner's current status. The emergency stop blocks the task with its safe-point label (`emergency_stop_active` or `emergency_stop_not_released`), only while the claim still holds the task, checked in the same transaction; a control that released the claim first wins and ends as `failed`/`lease_lost`.
- **No failure handling.** A cancelled call records no breaker, quota or failover state, is not retried and stores no answer. Confirmed and uncertain effects are untouched.
- **Usage.** A cancelled call records no usage, including usage it had already reported. The provider may still have charged for it.
- **Broker audit.** A credential broker sees the abandoned exchange as a failed worker and audits it as credential use with outcome `worker_failed`.
- **Scope.** Steering invalidations, running tools and delegation workers are not interrupted.

## Provider token usage evidence

Decisions are in [ADR 0163](../adr/0163-wp10-provider-token-usage-evidence.md).

- **Recording.** After each provider turn of `run` and `serve` (fresh, continuation, resumed and failover route) whose events carry usage with a source other than `unknown`, the runner appends one `cost_evidence_recorded` event with `token_label = provider_reported`, the reported input, output, reasoning, cache-read and cache-write counts, `cost_label = unknown` and no cost, pricing snapshot or note. The [quota and failover contract](quota-failover-contracts.md) owns the record.
- **Once per turn.** The record is written where the request is made. Replay, approval resume, restart and checkpoint finalization make no request and write nothing; a turn that is made again after a resume is a new request with its own record.
- **No usage.** A turn without reported usage writes no record, never zeros and no `unknown` placeholder.
- **Failed turns.** When the response body is received, usage it reported is kept even if the turn then fails (a provider error event or a stream that ends without its terminator), as is the usage of an answer dropped because a control released the claim. A cancelled response carries no usage. A transport failure while reading (connection reset, read timeout, cut-off chunk or oversized response) discards the body received so far: nothing is recorded and `usage_unrecorded` does not count it.
- **Timestamp.** The event is stamped with the raw injected clock, like the neighbouring task events, and does not advance the clock watermark.
- **No lease fence.** The append changes no task status, version, lease, approval, grant, budget or authority, so it is written even when the claim was released during the call.
- **Write failure.** A refused or failed write (redaction, schema, database, counts the telemetry rules refuse) neither fails nor repeats the turn or the tool effect.
  - `RunnerOutcome` then carries the additive key `usage_unrecorded` (number of turns of this invocation whose reported usage is not stored), present only when non-zero, followed as the last key by `usage_unrecorded_label` (the fixed, secret-free error label of the first failed write, for example `storage_error` or `telemetry_tokens`).
  - Both are lost when a later step of the same invocation ends in an error instead of an outcome, fresh and continuation turns alike.
  - The append follows the response, so a process that dies in between loses that turn's record without a report.
- **Compatibility.** No new outcome value, label, event type, route, migration, schema or dependency; the only new outcome keys are the two above. `run` and `serve` task event streams gain `cost_evidence_recorded` events. Outcome, tick, summary and ready line report the runner `contract_version`.

## Impact-budget admission

With a configured impact budget, a fresh run admits the report tool after the first checkpoint and read-approval binding and before any provider turn; see the [per-task impact budget](orchestrator-contracts.md#per-task-impact-budget). A refusal fails the task with its fixed `impact_*` label and no dispatch.

Carried forward: an over-budget admission in the same second as an emergency-stop activation is refused with `impact_approval_invalidated` ([ADR 0160](../adr/0160-wp05-emergency-stop-watermark-approval-gate.md)), so the task fails instead of parking in a manual wait.

## Repository-confined read tool loop (FT-01, runner contract 41)

- `read_repository_file` is an in-process bounded runtime read of one regular UTF-8 file inside the canonical project root. Before the dispatch gate the requested `path` must be a relative `/`-separated path of at most 160 bytes with non-empty segments of ASCII alphanumerics, `_`, `.` or `-` and no `.` or `..` segment; the resolved path is canonicalized under the project root (a symlink leaving the root is refused), must be a regular file and must have metadata length at most `MAX_REPOSITORY_READ_BYTES = 4096`. Refusals are the fixed labels `read_path_invalid`, `read_path_outside_root`, `read_file_missing`, `read_file_unavailable`, `read_not_a_file` and `read_file_too_large` with no journal row and no bytes read.
- Policy is evaluated with operation `read_repository_file` and the trusted project as target, followed by the existing approval, credential, cancellation and dispatch gates in the existing order (the fresh attempt keeps its one-time read approval scope and `read_test_report` impact admission). After the gate the bounded bytes are read; NUL or non-UTF-8 content is refused `read_file_binary`, and a race-level oversize or I/O error keeps its fixed label, with the dispatched effect left unconfirmed so the runner marks it uncertain and returns no content or continuation turn.
- The confirmed read is retained as the receipt `{"repository_read": {"path", "content"}}` with step-2/step-3 checkpoint progress `repository_read` and `path_confined`, verification `path_confined` and external effect `read_repository_file`. The assistant tool call and its matching `tool_call_id` `Role::Tool` result `{"path", "content"}` are replayed to one continuation provider turn with no tools and plain-text output; a further tool call refuses `tool_turn_limit` before any path check or dispatch (at most one tool dispatch and one continuation turn per fresh exchange). A resumed repository continuation replays the retained read under the fixed call id `synread01` and makes no new dispatch or read; a restart therefore never repeats a confirmed dispatch.
- Limits: one regular file of at most 4096 bytes inside the root; in-root symlinks are followed and hard-link provenance is not checked; no file edit, command, isolated worktree or Git diff; per-tool approval scope, per-tool impact declaration and budget-overrun refusal plumbing stay open (FT-03/FT-04).
