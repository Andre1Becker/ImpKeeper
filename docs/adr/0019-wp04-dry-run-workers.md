# ADR 0019 — Gate fixture-only dry runs through policy, approval and sandboxed workers

- Status: accepted (WP04 dry-run slice, 2026-12-17)
- Context: the [WP04 brief](../packages/WP04-runtime-tools.md) requires reproducible coding and smart-home dry runs with fixture-only file operations, an allowlisted test command, permission-denied and timeout paths, exact actions/evidence, and no host, account or physical-device effects. WP02 provides the policy engine, approval store and Linux Landlock/seccomp profiles; WP04 already provides supervised `ProcessSpec` workers with deterministic deadlines.

## Decision

- Represent a dry run as a trusted, typed `DryRunStep` plan evaluated through `run_dry_run`: cancellation/deadline check, WP02 policy decision, exact approval revalidation (one-time consumption), then supervised worker dispatch with bounded JSON evidence. Any terminal failure skips the rest of the plan and produces no answer.
- Reuse the existing process-worker supervisor through `run_process_worker`; keep the fixed payload cap and kill/reap guarantees rather than adding a parallel supervisor.
- Run fixture operations in `synapbench-dryrun-worker` after applying a WP02 sandbox profile (`read`, `edit` or `build-test`), with fail-closed capability refusal, an outside-read probe and a loopback network probe before emitting evidence. File operations are relative-path bounded, and the allowlisted test command (`fixture-tests`) is compiled into the worker: no shell, host toolchain, network or device access.
- Model smart-home state as a disposable JSON file with `"simulated": true`; require exact approval for the R2 light change under `Assistant`, verify the resulting state with a read step, and fail closed on missing policy permission or timeout.
- Format the final answer only from verified evidence (final test passed, expected state reached, outside/network denials observed); never from a free-form model claim.

## Consequences

- The slice proves the end-to-end gate order, exact actions, evidence checks, denied and timeout paths, and non-effects deterministically in local fixtures.
- Real toolchain execution inside the project-root-only Landlock profile, browser/shell tools, MQTT/device adapters, persisted journals/schedulers and WP05 handoff remain separate slices.
