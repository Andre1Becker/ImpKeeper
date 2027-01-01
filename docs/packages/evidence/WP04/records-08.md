# WP04 · Records 08

[Brief](../../WP04-runtime-tools.md) · [Previous](records-07.md)

## Slice proposal — isolated real host toolchain path (beta B3 remainder, slice 5)

Proposed under the standing owner approval for beta B3 (slice 1 of batch 23), before implementation; accepted as a partial slice with fixture evidence under that approval on 2027-01-01 (implementation `66875f83`, CI run 53172707219; see Result). Predecessors: [records-02](records-02.md) (task-bound gate, `RLIMIT_AS`/`RLIMIT_CPU`), [records-05](records-05.md) (headless CLI caller), [records-06](records-06.md) (steering/impact gating on remaining paths) and [records-07](records-07.md) (worker limits and mid-run lease expiry; "No host toolchain was added"). Lead brief [WP04](../../WP04-runtime-tools.md). See [ADR 0227](../../../adr/0227-wp04-isolated-real-host-toolchain.md).

### Gap analysis (at `f1b21ce6`; `rt` = `crates/impkeeper-runtime/src`, `sec` = `crates/impkeeper-security/src`, `cli` = `crates/impkeeper-cli`)

| Item | State before | Evidence (`file:line`) | Gap and what this slice builds |
|---|---|---|---|
| 1. Sandbox capability today | **partial** (project-root only) | Profiles and write policy (`sec/sandbox.rs:8-16`, `:46-48`), capability probes (`sec/sandbox.rs:102-131`), `require_isolation` (`:133-142`), `apply_landlock` adds exactly one rule beneath the canonical project root (`:144-219`, rule `:172-180`), seccomp deny-list including `socket`/`connect`/`bind`/`listen`/`accept`/`accept4`, `ptrace`, mount and module syscalls (`:246-314`), `apply_sandbox` (`:363-368`), minimal cleared-environment launch (`:372-387`). | `build-test` already allows project write, but a real toolchain executable and its runtime libraries live outside the project root and are denied `EXECUTE`/`READ_FILE`. Add a reviewed helper that grants read+execute (never write) beneath explicit existing toolchain/runtime roots in addition to the project root; the default `apply_sandbox` stays unchanged. |
| 2. Existing worker/process machinery | **present** | `ShellStep`/`ShellConfig`/`ShellReport` (`rt/shell.rs:37-83`), `validate_command` (`:96-124`), `validated_evidence` fresh allowlist rebuild (`:128-184`), `run_shell_gated` policy/approval/gate/pool/deadline/kill-reap supervision (`:236-435`), `ProcessSpec` and `WorkerLimits` (`rt/lib.rs:100-107`, `:589-653`), limited supervisor (`rt/lib.rs:578`, `execute_process`). Worker handshake and bounded payload cap (`rt/lib.rs` `MAX_HANDSHAKE_BYTES = 32`, `MAX_REPORT_BYTES = 4096`). | Reuse the existing shell dispatcher, approval revalidation, pool/lease watch and `RLIMIT_AS`/`RLIMIT_CPU` supervisor for the toolchain command; no new worker protocol, crate or dependency. |
| 3. No host toolchain today | **missing** | Compiled-in fixture allowlist in runtime (`rt/shell.rs:21`) and worker (`cli/src/bin/shell_worker.rs:18`), worker doc and handler (`cli/src/bin/shell_worker.rs:1-5`, `:163-213`), sandbox applied before any file I/O (`cli/src/bin/shell_worker.rs:239`), outside-read and loopback probes (`:215-230`), dry-run fixture-only commands (`rt/dryrun.rs:16`, `:125`), shell contract limitation "no real shell, `sh -c`, compiler or test-runner execution" and "confines file access to the project root only" (`docs/contracts/shell-contracts.md:8`, `:34`), records-07 open item (`records-07.md:61`, `:93`). | Add one argv-only allowlisted command `toolchain-run <relative-source.rs>` to the runtime and worker allowlist that compiles and runs the dependency-free Rust file with the real host `rustc` inside the `build-test` Landlock+seccomp sandbox, with bounded compile/run time and bounded sanitized output, and fixed refusal labels for missing toolchain and failures. |
| 4. Real local toolchain available | **present** (host disposition) | `rustc` 1.98.1 under `$HOME/.rustup/toolchains/<default>/bin/rustc` resolved from `settings.toml`; invoked directly (no `rustup` proxy env), `--edition=2021 <source> -o <out>` links via system `cc`/`ld`; empirically a tiny dependency-free program compiled by the real `rustc` and ran under the read+execute Landlock roots in this environment (offline, no registry). | Resolve `rustc` from the passwd home (`~/.rustup/settings.toml` default toolchain, single installed toolchain, or `/usr/bin/rustc`), fail closed with `toolchain_unavailable` when absent; grant read+execute only on the resolved toolchain root plus existing system runtime roots (`/usr`, `/lib`, `/lib64`, `/bin`), never write and never an arbitrary caller path. |
| 5. Scope the honest slice | **partial** | Items 1–4 | Extend the shell allowlist with `toolchain-run`: compile and execute one relative `.rs` source with real `rustc` in the project root, bounded output (256-byte sanitized excerpt), worker-side compile/run wall bounds, inherited supervisor `RLIMIT_AS`/`RLIMIT_CPU`, deadline and lease-watch cancellation, and fixed labels `command_denied`/`argument_invalid`/`toolchain_unavailable`/`compile_failed`/`program_failed`/`toolchain_timeout`. Record multi-file build systems, offline `cargo` dependency builds, third-party toolchains and live coding runs honestly open. |

### Objective

Add and exercise an isolated real local host-toolchain path: the allowlisted argv-only `toolchain-run <relative-source.rs>` shell command compiles and runs a tiny dependency-free Rust file with the real host `rustc` inside the WP02 Landlock+seccomp `build-test` sandbox under the existing worker CPU/RAM limits and bounded output/time/deadline/cancellation; outside reads/writes and a loopback connect are observed denied by the kernel, and off-allowlist commands, metacharacters, absolute/traversal paths and a missing toolchain refuse closed with fixed labels — fixture/loopback evidence only, no live calls.

### Non-goals

Arbitrary host shell execution, `sh -c`, a general host command allowlist, network access, offline `cargo` dependency builds or a multi-command build system, third-party toolchains, live provider calls/credentials/paid services, a real external MCP server (slice 2), resident-memory accounting (slice 3), task-scoping of browser/dry-run/unbound callers (slice 4), product API/UI routes, live LAN/TLS evidence (U9), packaged installers, WP04/WP05 closure and Gate C, new crates or dependencies.

### Contracts

- [Shell contract](../../../contracts/shell-contracts.md) version 2 to 3 (`SHELL_CONTRACT_VERSION` 2 to 3) under [ADR 0227](../../../adr/0227-wp04-isolated-real-host-toolchain.md): adds the `toolchain-run <relative-source.rs>` allowlisted argv-only command, its verified evidence shape, the fixed worker refusal labels (`toolchain_unavailable`, `compile_failed`, `program_failed`, `toolchain_timeout`) mapped to `failed` with that `denial_reason`, and the reviewed read+execute-only toolchain roots inside the `build-test` sandbox; no new crate, dependency or schema change.
- [Runtime contract](../../../contracts/runtime-contracts.md): new paragraph describing the isolated real host toolchain path, its allowlist, sandbox roots, bounded sanitized output, inherited worker limits/deadline/cancellation and fixed refusal labels; current shell literal updated to 3.
- [Security contract](../../../contracts/security-contracts.md): records the `apply_sandbox_with_read_exec` helper that grants read+execute only beneath explicit existing toolchain/runtime roots in addition to the project root; the default `apply_sandbox` rule set is unchanged.
- No orchestrator contract bump; task-bound shell dispatch already delegates to the shell contract constant, so its reported `contract_version` follows 3. No changelog file exists for the shell or security contract.

### Allowed files

`crates/impkeeper-security/src/sandbox.rs`; `crates/impkeeper-runtime/src/shell.rs`; `crates/impkeeper-cli/src/bin/shell_worker.rs`; `crates/impkeeper-cli/tests/` fixtures/tests and shell contract-version literals; `docs/contracts/{shell-contracts.md,runtime-contracts.md,security-contracts.md}`; `docs/adr/{0227-wp04-isolated-real-host-toolchain.md,README.md}`; `docs/packages/{WP04-runtime-tools.md,evidence/WP04/records-08.md}`; `docs/work-plan/{beta-dispatch.md,beta-release-ready.md}`; `docs/mvp-task-list.md`.

### Acceptance checks

- Per-item gap analysis table in this proposal and in the result with honest accepted/partial/open status.
- Non-vacuous tests: an allowlisted `toolchain-run src/main.rs` compiles and runs a tiny dependency-free Rust program with the real `rustc` inside the sandbox, returns bounded sanitized output and reports `outside_denied`/`network_denied`/`env_isolated`; the compiled program observes kernel denial for reading and modifying an outside sentinel and for a loopback connect, and the sentinel, `notes.txt` and the parent directory are unchanged; an off-allowlist command, `sh -c`, metacharacters, an absolute path, a traversal path and a non-`.rs` argument each refuse closed with a fixed label and zero effects; a missing toolchain refuses closed with `toolchain_unavailable` and no fallback to unsandboxed execution; worker-side compile/run failures refuse with fixed labels; an injected-clock deadline over a long-running toolchain program stops and reaps the worker and its child with `tool_timeout`; within-limit positive control succeeds.
- Rust gates: `cargo fmt --all --check`, focused tests, strict clippy (`cargo clippy --locked --workspace --all-targets --all-features -- -D warnings`), `cargo test --locked -p impkeeper-core --test docs_links`, `git diff --check`, `scripts/check-commits.sh origin/master..HEAD`, `scripts/pre-push.sh --base origin/master`; remote CI recorded.

### Budget

One implementation session (cap 4 agent-hours); fixtures and loopback only; one independent review; no live calls, no paid services, €0 external spend.

## Result

Accepted as a partial slice (fixture/loopback evidence) under the standing owner approval 2026-12-18 for beta B3 remainder on 2027-01-01: proposal `ba153b0c` (`docs(wp04): propose isolated real host toolchain path`), implementation `66875f83` (`feat(wp04): add isolated real host toolchain path`, implementation-head CI run [53172707219](https://github.com/Andre1Becker/ImpKeeper/actions/runs/53172707219) on `66875f83`: checks, commit-policy, desktop and ui all success), PR #71.

Built: the compiled shell allowlist gains one argv-only command `toolchain-run <relative-source.rs>` that compiles a single dependency-free Rust source with the real host `rustc` and runs the resulting binary inside the project root, executed in the WP02 `build-test` Landlock+seccomp sandbox extended by the new `apply_sandbox_with_read_exec` helper that grants read+execute (never write) only beneath the resolved toolchain root plus `/usr`, `/lib`, `/lib64` and `/bin`; fixture commands keep the project-root-only ruleset. `rustc` is resolved by the worker itself (rustup `settings.toml` default, single installed toolchain or `/usr/bin/rustc`) and a missing toolchain refuses closed with `toolchain_unavailable` and no unsandboxed fallback. Compile/run wall bounds are 30 s / 10 s, stdout capture is bounded to 257 bytes with continued pipe draining and a 256-byte sanitized printable-ASCII excerpt, and fixed labels `toolchain_unavailable`/`compile_failed`/`program_failed`/`toolchain_timeout` map to `failed` with that `denial_reason`. Existing `ProcessSpec`/`WorkerLimits` supervision supplies `RLIMIT_AS`/`RLIMIT_CPU`, the injected-clock deadline, cancellation and the lease watch unchanged; no new crate, dependency, worker binary or schema change.

Review: the independent review returned approve with fixes; all six findings were applied in `66875f83`, and a focused re-review over `ba153b0c..66875f83` returned approve with all six findings closed and no new findings.

### Review findings fixed

- **1 (sandbox widening):** `shell_worker.rs` now builds `read_exec_roots` only when `args.command == "toolchain-run"` and otherwise calls `apply_sandbox` with the project-root-only `build-test` ruleset, so fixture commands cannot read the toolchain/runtime roots through a project symlink. New direct-worker test `fixture_commands_cannot_follow_a_project_symlink_outside_the_root` asserts `fixture-inspect` is denied (`read_failed`) on a project symlink to `/usr/lib/os-release` while a real in-project file still reads.
- **2 (bounded output / EPIPE):** after the 257-byte capture cap the reader thread keeps draining stdout to `io::sink()` so a program printing more bytes finishes normally instead of seeing `EPIPE`/SIGPIPE (`program_failed`). New test `toolchain_run_truncates_large_output_without_breaking_the_program` prints 400 bytes and asserts `Completed`, `output_truncated == true`, `output_bytes == 257` and a 256-byte sanitized `output`.
- **3 (stale wording):** `docs/contracts/orchestrator-contracts.md` task-dispatch caller paragraph now says the shell allowlist accepts only the compiled shell allowlist commands (`fixture-tests`, `fixture-inspect`, `fixture-status` and `toolchain-run`) instead of "only fixture-allowlisted commands". Extra touched path (no contract version bump).
- **4 (observed denial):** the compiled test program now checks `ErrorKind::PermissionDenied` for the sentinel read, sentinel write, parent write and loopback connect and asserts each boolean, instead of only `.is_err()`.
- **5 (evidence bounds):** `validated_evidence` bounds `output_bytes <= 257` (`MAX_TOOLCHAIN_CAPTURE_BYTES`), requires `output.len() == min(output_bytes, 256)` and requires `output_truncated` to be true exactly when `output_bytes > 256`; unit mutations cover a `u64::MAX` claim, an over-cap claim, over- and under-length claims and `truncated: true` on a short output, plus a valid truncated capture case.
- **6 (limits):** no toolchain-specific CPU/RAM over-limit or cancellation case was added; those refusals rely on the shared `ProcessSpec`/`WorkerLimits` supervisor and the existing `resource_limits`/shell-fixture tests, and are recorded under open limits below.

### Per-item result

| Item | Result | Evidence and limits |
|---|---|---|
| 1. Sandbox capability | **accepted partial** | `apply_sandbox_with_read_exec(profile, project_root, roots)` adds read+execute-only (never write) Landlock rules beneath explicit existing roots; the default `apply_sandbox` keeps the project-root-only ruleset. Only the shell worker's `toolchain-run` path grants the resolved toolchain root plus existing `/usr`, `/lib`, `/lib64` and `/bin`; fixture commands keep project-root-only rules, and `/tmp` sentinel/outside paths stay denied by the kernel. |
| 2. Worker/process machinery | **accepted** | Same shell dispatcher, policy, approval, pool, lease watch and `RLIMIT_AS`/`RLIMIT_CPU` supervisor; no new worker protocol, binary, crate or dependency. |
| 3. Host toolchain path | **accepted** | `toolchain-run <relative-source.rs>` in the runtime and worker allowlist; real `rustc` invoked argv-only, no shell interpreter, no `sh -c`, no metacharacters; compiled program runs inside the project root with bounded output and draining capture. |
| 4. Toolchain resolution | **accepted** | `rustc` resolved from `~/.rustup/settings.toml`, a single installed toolchain, or `/usr/bin/rustc`; a missing toolchain refuses `toolchain_unavailable` after the handshake with zero effects (verified through the supervisor with a wrapper hook). |
| 5. Scope | **accepted partial** | Fixture/loopback evidence only; the compiled program observes kernel `PermissionDenied` for reading/writing an outside sentinel, an outside parent write and a loopback connect. Multi-command build systems, offline `cargo` dependency builds, third-party toolchains, live coding runs, a real external MCP server, resident memory and remaining task-scoping stay open. |

### Delivered changes

- `crates/impkeeper-security/src/sandbox.rs`: `apply_sandbox_with_read_exec` and `add_landlock_path_rule`; `apply_sandbox` delegates with an empty root list.
- `crates/impkeeper-runtime/src/shell.rs`: `SHELL_CONTRACT_VERSION = 3`, `SHELL_ALLOWLIST` (`toolchain-run`), argument validation (plain relative `.rs`), `MAX_TOOLCHAIN_OUTPUT_BYTES`, `MAX_TOOLCHAIN_CAPTURE_BYTES`, `TOOLCHAIN_REFUSAL_LABELS`, verified fresh toolchain evidence rebuild with bounded/consistent `output_bytes`/`output_truncated` and fixed refusal-label mapping to `failed`; unit tests extended.
- `crates/impkeeper-cli/src/bin/shell_worker.rs`: passwd-home `rustc` resolution; read+execute sandbox roots only for `toolchain-run` (fixture commands keep the project-root-only ruleset); `toolchain-run` compile/run with 30 s/10 s wall bounds, 257-byte stdout capture with continued pipe draining, 256-byte printable-ASCII sanitized output, parent-death signal on children, fixed refusal labels.
- `crates/impkeeper-cli/tests/toolchain.rs`: seven fixture/loopback integration tests (real compile/run with observed `PermissionDenied` sandbox denials, truncated large-output completion, fixture symlink denial, no-spawn refusals, worker-level fixed labels and missing capability, runtime missing-toolchain mapping, deadline kill with child-death check).
- `docs/contracts/orchestrator-contracts.md`: stale shell-allowlist current-state wording updated in place (extra touched path).

### Tests actually run

- `cargo test --locked -p impkeeper-runtime --lib shell` — 10 passed, 0 failed.
- `cargo test --locked -p impkeeper-cli --test toolchain` — 7 passed, 0 failed.
- `cargo test --locked -p impkeeper-cli --test shell_fixture` — 13 passed, 0 failed.
- `cargo test --locked -p impkeeper-cli --test task_dispatch` — 16 passed, 0 failed.
- `cargo test --locked -p impkeeper-security --test sandbox_worker` — 3 passed, 0 failed.
- `cargo test --locked -p impkeeper-core --test docs_links` — 1 passed, 0 failed.
- `cargo fmt --all --check` — exit 0; `git diff --check` — exit 0.
- `cargo clippy --locked --workspace --all-targets --all-features -- -D warnings` — exit 0.
- `scripts/pre-push.sh --base origin/master` (on the implementation commit, 2 commits in range) — passed in 721 s, exit 0: commit policy, docs links (1 passed), gitleaks secret scan, affected-package formatting/clippy/tests (`impkeeper-cli` plus reverse dependents `impkeeper-orchestrator`, `impkeeper-providers`, `impkeeper-runtime`, `impkeeper-security`).

### Remote CI

- Implementation-head CI run [53172707219](https://github.com/Andre1Becker/ImpKeeper/actions/runs/53172707219) on `66875f83`: commit-policy, checks, desktop and ui all success.
- Acceptance docs commit `92d9f344` (`docs(wp04): accept isolated real host toolchain slice`) passed CI run [53175370140](https://github.com/Andre1Becker/ImpKeeper/actions/runs/53175370140) (commit-policy, checks, desktop and ui all success); this record commit triggers a further CI run reported in the delivery report.

### Open limits and carried forward

- One dependency-free Rust source file and the host `rustc` only; multi-file build systems, offline `cargo` dependency builds, third-party toolchains and live coding runs stay open. `rustc` needs `/usr`, `/lib`, `/lib64` and `/bin` readable/executable; writes stay confined to the project root and arbitrary outside paths stay denied.
- Worker-side compile/run wall bounds (30 s / 10 s) are process-wall limits checked every 5 ms; the supervisor `RLIMIT_AS`/`RLIMIT_CPU`, injected-clock deadline, cancellation and lease watch apply unchanged. `toolchain-run` CPU/RAM over-limit refusal and mid-run cancellation are covered only through the shared supervisor and the existing `resource_limits`/shell-fixture tests, not by a toolchain-specific integration case; deadline stopping and child reaping are tested directly. A killed worker's direct child dies on the parent-death signal; grandchildren are not tracked individually.
- Implementation notes: no new worker binary was added (the existing shell worker and allowlist were extended); no `shell-fixture` CLI scenario was added (integration tests drive `run_shell` and the worker directly); `apply_sandbox_with_read_exec` is the only security-crate change. These match the brief's allowed files, plus the required stale-wording update in `docs/contracts/orchestrator-contracts.md`.
- B3 stays partial/continued: this slice delivers the isolated real host toolchain path as accepted partial with fixture/loopback evidence only; the real external MCP server (slice 2), resident memory and an OS-level kill guarantee (slice 3), the remaining task scope of browser/dry-run/unbound callers (slice 4), live evidence (B5/C5/C7/C8/U9), WP04/WP05 closure and Gate C stay open.
