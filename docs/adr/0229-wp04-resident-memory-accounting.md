# ADR 0229 — Resident-memory accounting and the honest OS kill bound for supervised workers

- Status: accepted partial 2027-01-01 under the standing owner approval for beta B3 remainder (slice 3 of batch 23; fixture evidence); implementation `6461cae7` (CI run [53197862677](https://github.com/Andre1Becker/ImpKeeper/actions/runs/53197862677)), recorded in [WP04 records-10](../packages/evidence/WP04/records-10.md).
- Decision scope: WP04/WP05 beta B3; runtime limits shape; orchestrator contract 61; shell 4, browser 3, dry-run 3 and pool 3 contract versions. No migration, route, event type, new crate or dependency.

## Context

[ADR 0226](0226-wp04-worker-resource-limits-and-midrun-lease.md) put every supervised worker under `RLIMIT_AS`/`RLIMIT_CPU` and left two explicit remainders: `RLIMIT_AS` bounds virtual address space, not resident memory, and there is no OS-level kill guarantee beyond kill/reap of the direct child at the next 5 ms supervisor poll. A worker that touches pages stays resident while its address space stays under the limit, so an over-memory worker can run to completion today. Cgroups are not available to an unprivileged service, and Linux ignores `RLIMIT_RSS`.

## Decision

- `WorkerLimits` gains `resident_memory_mb` with the host default `DEFAULT_WORKER_RESIDENT_MEMORY_MB = 4096` MiB. A declared zero is never a zero or unlimited resident limit: `WorkerLimits::normalized` maps it to the host default on every `ProcessSpec.limits`/`McpClientSpec.limits` path, and the extension worker mapping applies the manifest's `max_memory_mb` (already the declared memory cap) to both address space and resident memory with zero mapped to the host default. Because the two caps are equal, `RLIMIT_AS` binds before the resident bound can be exceeded, so the extension manifest path is a consistent cap, not a separately provable resident-memory refusal. Explicit raw limits passed to `run_limited_process_worker` are used as given, so an impossible zero resident limit refuses the worker at the first sample. `RLIMIT_AS` and `RLIMIT_CPU` stay unchanged.
- The supervisor samples the direct child's resident set size from `/proc/<pid>/status` (`VmRSS`, KiB) once per existing poll tick (5 ms) in the handshake wait, the run wait and the exit wait of `execute_process`, and the MCP stdio client samples its server the same way in its stdio exchange loop. A sample strictly above the limit kills and reaps the child (SIGKILL plus wait, the existing `kill_and_reap` bound) and returns the existing refusal: `WorkerOutcome::ResourceLimitExceeded` or `McpError::ResourceLimitExceeded` with the fixed `resource_limit_exceeded` label. The worker does not deliver a payload or evidence and does not run to completion; `worker_started`/`worker_stopped` keep their meaning.
- Race handling is fail-safe: a missing or unreadable `/proc` entry, an exited, zombie or already reaped child yields no sample and is never classified over its limit; the exit status (`resource_limit_exit`) still decides a resource-limit exit. Sampling runs after the cancellation and deadline checks, so a mid-run lease expiry, cancellation or deadline keeps its existing precedence.
- Accounting is per direct child process, not per process tree or cgroup: the WP02 seccomp deny-list denies neither `clone`/`fork` nor `execve`, so a worker may spawn descendants whose resident memory is unmeasured (the shell worker's `toolchain-run` does). Sampling latency is one poll tick (5 ms), which is also the transient-spike window: a worker can exceed its limit for up to one tick before it is killed.
- The OS-level kill guarantee is unchanged and stated honestly: kill and reap of the direct child at the next poll tick. No cgroup v2 delegation, no pidfd, no subreaper and no process-group/`setsid` kill is added; a child that calls `setsid` escapes a process-group signal anyway, and none of these measures resident memory.
- The fixture workers gain an explicit `--resident-mb <n>` control that allocates `n` MiB and writes every page so the memory is resident, combined with the existing block/park mode for the over-limit proof; a within-limit run of the same worker is the positive control. `--allocate-mb` keeps its address-space reservation behavior.

## Consequences

- Shell, browser, dry-run and pool contract versions bump for the limits-shape change (4/3/3/3); the MCP contract wording adds the resident-memory limit (no version constant); orchestrator contract 61 records the extension worker resident-memory bound and keeps every label, outcome mapping, schema, route and event unchanged; the extension contract stays 7.
- Over-resident-memory workers end with the same fixed `resource_limit_exceeded` label and pool outcome/counter/event as CPU/address-space breaches; no new label, storage column or event type is added.
- Process-tree, cgroup, kernel-enforced and live evidence limits stay open; the bound is fixture-provable kill/reap at the next poll only.

## Rejected alternatives

- cgroups v2 for resident memory: delegation is not available to an unprivileged service (ADR 0226).
- `RLIMIT_RSS`: ignored by Linux since 2.4.
- pidfd or `waitid` signalling: does not measure memory, and SIGKILL plus wait of the direct child is already synchronous.
- Process-group/`setsid` kill or child subreaper: adds signal plumbing that fixtures cannot prove stronger (a child can call `setsid`) and still misses descendants' memory.
- Walking `/proc/<pid>/task/*/children` or a `/proc` scan per tick to sum a process tree: racy against fork/exit, unbounded work per tick and not provable offline.
- A separate resident-memory monitor thread or cgroup reader: the supervisor's injected-clock poll loop already owns kill/reap in one place and is deterministic in fixtures.
