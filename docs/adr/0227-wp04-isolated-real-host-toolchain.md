# ADR 0227 — Isolated real host toolchain path

- Status: accepted partial 2027-01-01 under the standing owner approval for beta B3 remainder (slice 1 of batch 23; fixture/loopback evidence); implementation `66875f83` (CI run [53172707219](https://github.com/Andre1Becker/ImpKeeper/actions/runs/53172707219)), recorded in [WP04 records-08](../packages/evidence/WP04/records-08.md).
- Decision scope: WP04 beta B3; shell contract 3; runtime and security contract paragraphs. No migration, route, event type, new crate or dependency.

## Context

The shell tool's allowlist is compiled into the runtime and the sandboxed worker and contains only fixture commands (`fixture-tests`, `fixture-status`, `fixture-inspect`). The worker applies the WP02 `build-test` Landlock+seccomp profile, whose ruleset allows access only beneath the project root. A real compiler binary and its runtime libraries live outside the project root, so executing a real host toolchain is denied today and the shell contract records that as an open limitation.

## Decision

- Add one argv-only allowlisted command `toolchain-run <relative-source.rs>` to the compiled shell allowlist. It compiles a single dependency-free Rust source inside the project root with the real host `rustc` and runs the resulting binary inside the project root. No shell interpreter, `sh -c`, option-like token, metacharacter, absolute path or traversal path is accepted; unlisted commands fail closed with `command_denied` and invalid arguments with `argument_invalid` before any spawn.
- Add `impkeeper_security::sandbox::apply_sandbox_with_read_exec(profile, project_root, roots)`. It keeps the project-root rule and adds `READ_FILE | READ_DIR | EXECUTE` (never write) rules beneath explicit existing toolchain and system runtime roots. The worker resolves `rustc` itself (rustup `settings.toml` default toolchain, a single installed toolchain, or `/usr/bin/rustc`), and grants read+execute only on that resolved toolchain root plus the existing `/usr`, `/lib`, `/lib64`, `/bin` runtime roots. `apply_sandbox` and its callers are unchanged; a caller-supplied arbitrary path is never granted.
- The worker still probes an outside file and a loopback connect after confinement and refuses to start on failure. The toolchain child inherits the Landlock ruleset and seccomp deny-list (no sockets, connect, ptrace, mount, setuid class) and is spawned with a minimal explicit environment (`PATH=/usr/bin:/bin`, `TMPDIR` inside the project root) and a parent-death signal; the worker process environment remains empty.
- Compile and run have bounded wall time (30 s / 10 s), bounded stdout capture and a 256-byte sanitized printable-ASCII output excerpt; the runtime verifies the fields and rebuilds a fresh allowlisted evidence object. Fixed worker refusal labels `toolchain_unavailable`, `compile_failed`, `program_failed` and `toolchain_timeout` map to `failed` with that fixed `denial_reason`; there is no unsandboxed fallback when the toolchain or a capability is missing.
- The supervisor's existing bounded process supervision supplies the `started` handshake, `RLIMIT_AS`/`RLIMIT_CPU` limits, injected-clock deadline, cancellation and lease watch unchanged.

## Consequences

- `SHELL_CONTRACT_VERSION` bumps 2 to 3 and the shell, runtime and security contracts record the new command, refusal labels and read+execute roots.
- A toolchain run can read system runtime files under `/usr`, `/lib`, `/lib64` and `/bin` read-only; arbitrary outside paths such as a temp-directory sentinel or `/etc` stay denied by the kernel, and writes stay confined to the project root.
- Only one source file and the real `rustc` are supported. Multi-file build systems, offline `cargo` dependency builds, third-party toolchains, live coding runs, resident memory, a real external MCP server and remaining task-scoped paths stay open.

## Rejected alternatives

- Copying the toolchain into the project root: the sysroot and dynamic loader are large and still require system libraries.
- Granting write access to the toolchain root or using `sh -c`: unnecessary for compiling one file and would weaken confinement.
- Running the toolchain unsandboxed when Landlock/seccomp or `rustc` is missing: the path fails closed with a fixed label instead.
