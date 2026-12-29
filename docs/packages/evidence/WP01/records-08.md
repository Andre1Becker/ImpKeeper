# WP01 · Records 08

[Previous](records-07.md) · [Index](../../WP01-foundation.md)

## Slice 17 — doctor report route (beta S6)

Accepted on 2026-12-29 under the standing owner approval for beta S6 (implementation `290fef7`, [CI run 52509062124](https://github.com/Andre1Becker/ImpKeeper/actions/runs/52509062124), jobs commit-policy, checks, ui and desktop passed). Route half of the slice; the view half is in [WP13 records 03](../WP13/records-03.md).

### Gap analysis (master `3447f65`)

| Item | Today | Gap and decision |
|---|---|---|
| Report | `run_checks` (`crates/impkeeper-cli/src/doctor.rs:1463`) builds 13 checks in fixed order (IDs `:39`-`:52`), counts and `passed` (`:1402`); `closing_report` (`:1492`) is the default run without canaries and not strict | Reuse it unchanged. |
| Exit codes and output | `doctor_command` (`:1502`) exits 1 when `passed` is false, also under `--strict` | The route runs not strict; strict stays CLI-only. |
| Read-only, offline | No write, migration or network (`:1`-`:8`); a pending WAL is copied and inspected in a temporary directory (`:277`-`:315`) | An in-process copy would drop the service's SQLite locks: run a child process ([ADR 0196](../../../adr/0196-wp01-doctor-report-route.md)). |
| Canary scan | Skipped as `info` without `--canary` (`:745`) | Stays CLI-only. |
| Product API | No doctor path in `is_product_read_path` (`crates/impkeeper-security/src/remote.rs:1289`) or in the dispatch (`:2066`-`:2087`) | Add owner-only `GET /api/v1/doctor`, also on a read-only service. |
| Host boundary | `ProductSetupSource` (`crates/impkeeper-security/src/product_api.rs:891`) is attached only with `--api-write` (`crates/impkeeper-cli/src/serve.rs`, `attach_setup`) | Add `ProductDoctorSource`, attached by every product API `serve`. |
| Activation | `setup` ends with `closing_report` (`crates/impkeeper-cli/src/setup_command.rs:813`); the API activation runs none (`setup_command/api.rs:83`) | Unchanged: the report is read on request. |

### Objective

Publish the doctor report of the served state database to its owner over the product API.

### Non-goals

New or changed checks or exit codes, `--strict`, `--canary` or `--data-dir` over the API, writes, scheduling, running doctor during activation, `detail` objects.

### Contracts

[Product API 28](../../../contracts/product-api-contracts.md#get-apiv1doctor-contract-version-28); doctor contract 1 is unchanged, its report is projected, not versioned separately.

### Allowed files

`crates/impkeeper-security/src/{product_api.rs,remote.rs}`, `crates/impkeeper-cli/src/{serve.rs,doctor.rs,doctor_api.rs,main.rs}`, `crates/impkeeper-cli/tests/`, version literals, the contracts, briefs and indexes named here.

### Acceptance checks

Fixture tests: exact key set; owner-only with fixed refusals; served on a read-only service; missing or failing source, drifted report and redaction answer `source_unavailable`; a real failing check over a real `serve` is reported as the CLI reports it; the secret and project files stay unchanged.

### Budget

One implementation session (cap 4 agent-hours); fixtures only, no live provider calls, no paid services.

### Doctor report route result

Built as proposed. Owner-only, read-only `GET /api/v1/doctor`, also served on a read-only instance, runs the real `impkeeper doctor --json` as a child process ([ADR 0196](../../../adr/0196-wp01-doctor-report-route.md)) with an owner-only (0700) temporary snapshot directory. It exposes the 13 checks with ID, severity, message and remedy, without `detail`. Activation still runs no doctor. Product API 28, UI contract 60, doctor contract 1. `--strict`, `--canary` and `--data-dir` stay CLI-only. View half: [WP13 records 03](../WP13/records-03.md#doctor-report-view-result).

Review: the first independent review blocked (F1 blocking: snapshot directory mode was not 0700; F2 important: no UI re-read after a false database failure; F3–F6 minor: read-only route lists, product API 28 literals, WP13 history links, timeout and waiting-request docs). All are fixed in `290fef7`; a focused re-review of `334c5aa..290fef7` approved with two non-blocking notes: the audit claim for authenticated refusals lacked a test assertion (added with this acceptance), and older stale text stays (below).

Local gates (fixtures, no live calls): workspace 1830 passed, 0 failed (before the review fixes; affected targets rerun after); workspace clippy clean; UI 578 unit tests; 14 focused live-setup tests; 33 Playwright live-workspace tests (a first run failed an accessibility touch-target check, fixed in `components.css`, rerun passed); doctor CLI tests including the 0700 snapshot-mode test, `product_api_doctor` 1 passed, `setup_api` doctor 1 passed, `docs_links` 1 passed, format and diff check clean. `scripts/pre-push.sh` did not finish locally (exit 124 at the 560 s limit); the gates above and CI stand in for it.

Limits:

- Linux only (`/proc/self/exe`).
- Messages and remedies can name host paths; accepted for an owner-only route.
- Runs are serialized with a 30 s limit each; waiting requests are uncapped.
- A run killed at the limit can leave its temporary database copy.
- A concurrent write can produce a false database failure; the view offers a re-read.
- The parity test checks that secret and project files are unchanged, not the SQLite files.
- Stale text outside this slice is left as is: `product-api-contracts.md` line 16 and `interface-contracts.md` line 80 still say product API 17, and some read-only route lists omit projects, agent profiles, task results or auth session.
