# WP04 · Records 08

[Brief](../../WP04-runtime-tools.md) · [Previous](records-07.md)

## Slice proposal — isolated real host toolchain path (beta B3 remainder, slice 5)

Recorded under the standing owner approval for beta B3 (slice 1 of batch 23), before implementation. Predecessors: [records-02](records-02.md) (task-bound gate, `RLIMIT_AS`/`RLIMIT_CPU`), [records-05](records-05.md) (headless CLI caller), [records-06](records-06.md) (steering/impact gating on remaining paths) and [records-07](records-07.md) (worker limits and mid-run lease expiry; "No host toolchain was added"). Lead brief [WP04](../../WP04-runtime-tools.md). See [ADR 0227](../../../adr/0227-wp04-isolated-real-host-toolchain.md).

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

Planned result sections (per-item result, delivered changes, tests and gates) are filled after implementation; acceptance status, commit SHA and CI run ids are left to the coordinator.

### Per-item planned result

| Item | Planned | Evidence and limits |
|---|---|---|
| 1. Sandbox capability | implemented | `apply_sandbox_with_read_exec` grants read+execute (never write) beneath the resolved toolchain root and existing `/usr`, `/lib`, `/lib64`, `/bin`; the default `apply_sandbox` is unchanged; `/tmp` and other outside paths stay denied. |
| 2. Worker/process machinery | reused | Same shell dispatcher, approval, pool, lease watch and `RLIMIT_AS`/`RLIMIT_CPU` supervisor; no new worker protocol. |
| 3. Host toolchain path | implemented | `toolchain-run <relative-source.rs>` in the runtime and worker allowlist; real `rustc` invoked argv-only, no shell, no `sh -c`, no metacharacters. |
| 4. Toolchain resolution | implemented | `rustc` resolved from `~/.rustup/settings.toml`, a single installed toolchain, or `/usr/bin/rustc`; missing toolchain refuses `toolchain_unavailable` after the handshake with zero effects. |
| 5. Scope | accepted partial | Fixture/loopback evidence only; multi-command build systems, offline `cargo` dependency builds, third-party toolchains, live coding runs, real external MCP server, resident memory and remaining task-scoping stay open. |
