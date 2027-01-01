# Dry-run contract — WP04 coding and smart-home fixtures

**Status:** version 4 contract (`DRYRUN_CONTRACT_VERSION = 4`) for the WP04 fixture-only dry-run slice, created 2026-12-17. It extends the [runtime contract](runtime-contracts.md) and consumes the [WP02 policy, approval and sandbox boundaries](security-contracts.md). It does not authorize shell execution, host toolchains, real devices, accounts, network calls or spending.

## Typed plan and dispatch gate

- A trusted fixture plan supplies typed `DryRunStep` entries: `tool`, `operation`, `target_project`, `risk`, `expected_action`, optional approval binding `(approval_id, ApprovalScope)`, and a supervised `ProcessSpec` job. No free-form model text supplies authority or worker paths.
- `run_dry_run` checks cancellation and an injected-clock deadline before every step (a deadline without a trusted clock fails closed), then evaluates the WP02 `PolicyEngine` with the configured profile, project, target project and isolation flags. `untrusted_context` is never populated from tool output.
- `Deny` ends the run with `tool_denied` and a fixed denial label; no worker is spawned. `Ask` requires an approval binding that is revalidated through `ApprovalStore::revalidate` with the exact scope; a missing binding ends as `waiting` (`approval`), a pending decision as `waiting`, consumed/invalid scopes as `tool_denied` (`approval_consumed`/`approval_invalid`). A provided approval binding is also revalidated after an `Allow`. One-time approvals are consumed exactly once by `revalidate`.
- Dispatched steps run through `run_process_worker(ProcessSpec)`, reusing the verified handshake (`started` line capped at 32 bytes), cleared environment, null stdin/stderr, 4096-byte payload cap, injected-clock deadline, cancellation and kill/reap supervision of the report worker. The payload must be a bounded JSON object with `ok: true` and the expected `action`; otherwise the step is `failed`. Since version 2 ([ADR 0226](../adr/0226-wp04-worker-resource-limits-and-midrun-lease.md)) the worker also runs under the shared `RLIMIT_AS`/`RLIMIT_CPU` host defaults or the job `ProcessSpec.limits` override (zero fields normalize to the defaults); a resource breach fails the step with `denial_reason = "resource_limit_exceeded"` and stops the plan. Since version 3 ([ADR 0229](../adr/0229-wp04-resident-memory-accounting.md)) the override and defaults also carry `resident_memory_mb` (default `4096` MiB, zero normalized) and the supervisor samples the direct child's resident memory at each 5 ms poll tick; a breach fails the step the same way and stops the plan.
- Any terminal failure stops the remaining plan: later steps are reported with `dispatched: false` and no worker, and no final answer is produced. Events are fixed labels (`step_allowed`, `step_completed`, `approval_revalidated`, `step_denied`, `completed`, `tool_denied`, `waiting`, `tool_timeout`, `cancelled`, `failed`).
- Since version 4 ([ADR 0230](../adr/0230-wp04-browser-dryrun-task-scope.md)) `run_dry_run_gated` adds one fail-closed per-step host gate closure (operation, tool and presented approval) that runs after the cancellation, deadline, policy and missing-approval checks and before any approval revalidation or consumption and before any spawn; `Err(label)` denies that step (`tool_denied`, plan stopped, `step_denied` event) and `run_dry_run` delegates with an always-allow gate, so its behavior is unchanged. Task binding for a claimed task is in the [orchestrator contract](orchestrator-contracts.md#task-bound-tool-dispatch).

## Sandboxed worker boundary

- `impkeeper-dryrun-worker` validates mode-specific arguments (relative paths only, bounded find/replace strings, fixed mode list) before isolation and applies a WP02 sandbox profile before any file I/O: `read`/`home-read` → `read` (Landlock read-only), `edit`/`home-set` → `edit` (project-root write), `test` → `build-test`. Missing Landlock or seccomp exits 2 with empty stdout and a `refusing to start` diagnostic.
- After confinement the worker reads an optional `--outside-probe` file outside the project root; if it is readable the worker exits 3. It then attempts a loopback TCP connect (seccomp denies socket/connect with `EPERM`); if the connection succeeds the worker exits 3. Successful payloads carry `outside_denied: true` and `network_denied: true`.
- Only after both probes pass does the worker print the `started` handshake and exactly one bounded JSON payload after the requested operation. `--block` parks the worker after the handshake so injected-clock deadlines can kill it deterministically without wall-clock sleeps.
- Supported fixture operations:
  - `read --file <rel>` — reads ≤ 8192 bytes inside the project root and returns line/byte counts only.
  - `edit --file <rel> --find <text> --replace <text>` — requires exactly one match; otherwise returns `ok: false, error: not_unique` without writing.
  - `test --command fixture-tests` — the only allowlisted command; any other command returns `ok: false, error: command_denied`. The compiled-in fixture test checks two assertions on `src/lib.rs` (`return 42;` present and `return 0;` absent) and returns `passed`, `checks` and `failures`. No host toolchain, shell or network is invoked.
  - `home-read` — reads `home-state.json` and requires `"simulated": true`, returning the bounded device map.
  - `home-set --device <name> --value <value>` — accepts only the fixture allowlist (`light.office`, `light.kitchen`, `thermostat.hall`; lights `on`/`off`, thermostat `16..=30`), writes only the simulated state file and returns the fixed action `home_set_light`/`home_set_thermostat`.

## Fixture scenarios

- `coding-dry-run`: plan `read_file` → `run_test_command` (fixture test fails 2/2) → `edit_file` (exact single replacement of `return 0;` with `return 42;`) → `run_test_command` (passes 2/0) under `Developer`; answer is emitted only after the final test passed, the file is fixed, and every dispatched step reports `outside_denied` and `network_denied`.
- `coding-denied`: project policy denies `edit_file`; the read succeeds, the edit step is `tool_denied` (`project_policy_denied`) with no worker spawn, the test step is skipped, the file is unchanged and no answer is produced.
- `coding-timeout`: a blocked fixture-test worker is killed by the injected-clock deadline; `worker_started`/`worker_stopped` are true, no test result or answer exists and the file is unchanged.
- `home-dry-run`: `home_get_state` → `home_set_light` (approved exact one-time scope revalidated and consumed) → `home_get_state` under `Assistant`; the simulated state shows `light.office` on with other devices unchanged and answer `Simulated light.office is on.`.
- `home-denied`: project policy denies `home_set_light`; state remains unchanged, no set worker is spawned and no answer is produced.
- `home-timeout`: approved set step spawns a blocked worker killed on deadline; simulated state is unchanged and no answer is produced.
- Every scenario uses disposable temp directories, asserts an outside sentinel file is unchanged and absent from raw output, keeps a `notes.txt` snapshot unchanged, and makes no provider/account/device call.

## Limitations (carry-forward)

- Fixture-only: the allowlisted test command is compiled into the worker; there is no real shell, compiler/test-runner execution, arbitrary file upload or browser action in this slice.
- Landlock confines workers to the project root only; executing external toolchains from that profile requires a separately reviewed path allowlist before any real coding dry run.
- Smart-home state is a single JSON file; MQTT, management APIs, subscriptions, devices and accounts remain out of scope.
- Dry runs are an in-memory fixture plan only: no persisted workflow/journal, no scheduler, no crash recovery and no WP05 delegation lifecycle. The shared WP04/WP05 gate remains open.
