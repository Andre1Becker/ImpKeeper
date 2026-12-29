# ADR 0196 — The API doctor report runs the CLI doctor in a child process

- Status: accepted (standing owner approval)
- Decision scope: WP01/WP13 beta S6; product API contract 28

## Context

The doctor checks live in the `impkeeper` binary. The product API needs their report without a second implementation. The doctor opens the database files itself and copies them when a write-ahead log is pending. Inside the serving process, closing such a file descriptor would drop the POSIX advisory locks of the service's own SQLite connections ([SQLite, how to corrupt](https://sqlite.org/howtocorrupt.html), section 2.2).

## Decision

- The write-capable and the read-only `serve` run `impkeeper doctor --db <state database> --json` as a child of their own executable (`/proc/self/exe`) with the service's environment, one run at a time, with a time limit and a bounded output.
- The security crate owns a `ProductDoctorSource` boundary and `GET /api/v1/doctor`. It publishes each check's ID, severity, message and remedy, not its `detail` object.
- No check code moves or is copied, and `impkeeper doctor` is unchanged.

## Consequences

- The report equals a CLI run on the same files, including the live call guard of the service's environment.
- A request costs one process start plus the checks.
- The doctor is an offline check: its snapshot of a database that is being written is not atomic, so a report read during writes can show a database failure that a second read does not.
- Moving the checks into a library crate was not chosen: it would not remove the lock hazard.
