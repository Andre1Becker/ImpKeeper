# ADR 0228 — Real external stdio MCP server path

- Status: accepted partial 2027-01-01 under the standing owner approval for beta B3 remainder (slice 2 of batch 23; fixture evidence); implementation `23f78471` (CI run [53184433622](https://github.com/Andre1Becker/ImpKeeper/actions/runs/53184433622)), recorded in [WP04 records-09](../packages/evidence/WP04/records-09.md).
- Decision scope: WP04 beta B3; orchestrator contract 60; runtime, MCP and extension contract paragraphs. No migration, route, event type, new crate or dependency.

## Context

The WP04 MCP stdio client spawns a server with a cleared environment and `RLIMIT_AS`/`RLIMIT_CPU` limits, but it applies no filesystem or syscall sandbox before `exec`. The only stdio server exercised so far is the in-tree `impkeeper-mcp-fixture-server`, which calls `apply_sandbox(Mcp, project_root)` on itself; an arbitrary host-supplied external executable would run unsandboxed today. The orchestrator transport carries only the program path and arguments, and the task-dispatch CLI has no project root for the stdio transport.

## Decision

- The stdio transport spec carries the host-supplied project root (`McpTransportSpec::Stdio { program, args, project_root }`; `ExtensionMcpTransport::Stdio { program, args, project_root }`; CLI `task-dispatch extension-mcp-call --project-root`, required with `--mcp-program` and conflicting with `--mcp-endpoint`). `validate_spec` requires an absolute existing program and an absolute project root.
- Before spawning, the runtime builds an allocation-free sandbox plan in the parent: it requires Landlock and seccomp, canonicalizes the project root, checks the program is an absolute regular file, and collects read+execute-only roots (the host-supplied program file plus the existing `/usr`, `/lib`, `/lib64` and `/bin` runtime roots). In the child `pre_exec`, after the `WorkerLimits` closure, the plan applies the WP02 `mcp` profile (project-root read/write by the profile rule, read+execute beneath the reviewed roots, seccomp deny-list) using only pre-built C strings, stack buffers and allocation-free error codes (heap `ApplyFailed` strings are built only in the parent wrapper). Any preparation or application failure prevents the spawn and maps to the fixed `transport_unavailable` label; there is no unsandboxed fallback.
- `impkeeper_security::sandbox` gains `prepare_sandbox`/`PreparedSandbox` for that split and a fixed-size seccomp filter array; `apply_sandbox` and `apply_sandbox_with_read_exec` keep identical behavior by delegating to it.
- The standalone external server fixture is a small dependency-free Rust MCP stdio program compiled at test time with the host `rustc` into a directory outside the project root and used instead of `impkeeper-mcp-fixture-server`. It applies no sandbox itself and reports observed outside read/write and loopback-connect denial plus environment clearing, so the proof is the client's `pre_exec` confinement of an external process. It also supports version mismatch, schema-invalid, oversize, hang, delayed tool call, burn and allocate modes.
- Existing lazy connection, `server/discover` negotiation, bounded discovery/tool results, deadlines, cancellation notification, kill/reap on stop/drop and the shared `WorkerLimits` remain unchanged. Task-bound gating (emergency stop, lease, steering, impact budget, mid-run lease expiry and the discovery recheck before `tools/call`) applies unchanged to the external server because it is the same task-scoped call path.
- `ORCHESTRATOR_CONTRACT_VERSION` bumps 59 to 60 for the host-supplied stdio `project_root` transport/call shape; the extension contract stays 7 (registration, filename transport binding, labels, tables and schema unchanged). No new crate or dependency.

## Consequences

- An arbitrary host-supplied stdio MCP executable now runs confined by Landlock (`mcp` profile: project root read/write, program file and system runtime roots read+execute only) and the seccomp deny-list (no sockets/connect/ptrace/mount/setuid class), with a cleared environment and the shared CPU/RAM limits. Outside arbitrary paths and writes stay denied by the kernel.
- Granting read+execute on `/usr`, `/lib`, `/lib64` and `/bin` means the server can read those system runtime roots; writes stay confined to the project root. A static single-file server would narrow this further but is not required for the fixture.
- A missing Landlock/seccomp capability or an unreadable project root/program fails closed with `transport_unavailable` before exec; the existing in-tree fixture server keeps its own self-sandbox as defense in depth.
- Third-party published MCP servers, network/remote HTTP endpoints and TLS/OAuth, resident-memory accounting and an OS-level hard-kill guarantee beyond kill/reap stay open.

## Rejected alternatives

- Relying on each external server to sandbox itself: an untrusted external process would run unsandboxed, which is the current security gap.
- Adding an allowlist of external MCP program names: the host already binds a specific registered program file name through `transport_ref`; identity validation plus the client sandbox constrains behavior without inventing a vendor list.
- Running the external server through a shell or wrapper: argv-only spawning avoids shell interpretation and keeps the sandbox applied directly to the server process.
- Copying the server into the project root to avoid read+execute roots: it would widen project writes to the server's own files and still need the dynamic loader libraries.