# ADR 0168 — WP05 cancel an in-flight provider call on a task control or emergency stop

- Status: accepted 2026-12-26 under the standing owner approval; independently reviewed, implementation CI passed ([slice](../packages/evidence/WP05-orchestrator-slices.md#accepted-slice--cancel-an-in-flight-provider-call)).
- Decision scope: the runner and service provider call ([runner contract](../contracts/runner-contracts.md)), the transport cancellation signal ([provider contract](../contracts/provider-contracts.md)) and the live pause confirmation text ([interface contract](../contracts/interface-contracts.md)). Replaces the first consequence of [ADR 0158](0158-wp13-pause-at-retained-checkpoint.md). No migration, event type, route or dependency.

## Context

The runner observes pause, stop, cancel and the emergency stop only at safe points between steps. A provider request in flight runs to completion, so the owner pays for an answer that is then discarded. The transports are blocking and the runner is single-threaded.

## Decision

- The transport takes the cancellation signal itself. While a response is read, the socket read timeout is shortened to a poll slice; the signal is consulted once per slice, and the unchanged request timeout still bounds the idle time of one read. The poll wraps the socket beneath TLS, so a slowly arriving record neither times out nor delays the check. The signal is consulted again after connection setup, before the request is written. This also ends a stalled stream and a response whose headers have not arrived. Without a signal the transports behave as before.
- The signal is evaluated on the runner thread from durable state on its own database connection, at most once per slice: the lease of the claim is gone or has another epoch (pause, stop, cancel, pause and resume), or the emergency stop blocks the task.
- A cancelled call ends with the existing `cancelled` error kind, also when a credential broker reports the abandoned exchange as a failure. The partial answer and its usage are discarded.
- The runner ends the invocation without provider failure handling: a released claim gives the existing `failed`/`lease_lost` outcome and leaves the owner's status; an emergency stop blocks the task with its existing label. That block checks the claim's lease epoch in its own transaction, so a control that released the claim after the signal keeps its status. Nothing is retried.

## Consequences

- Connection setup (name resolution, TCP connect, TLS handshake) and the request write are not interrupted. Connect and each handshake or request read and write are bounded by the request timeout per operation, so their total is not; name resolution is not bounded by it.
- A credential broker audits a cancelled exchange as credential use with outcome `worker_failed`.
- Closing the connection does not prove that the provider stops generating or charging. The usage of a cancelled call is unknown and is not recorded.
- Steering invalidations, running tools, delegation workers and calls outside the runner are not interrupted.

## Rejected alternatives

- A watcher thread that shuts the socket down: it needs a second database connection, a thread per call and cross-thread lifetime handling for the same latency.
- Checking only between stream lines: a stalled stream would block until the request timeout.
- An in-process channel from the API to the runner: it misses controls written by another process.
