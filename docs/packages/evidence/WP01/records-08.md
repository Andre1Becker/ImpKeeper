# WP01 · Records 08

[Previous](records-07.md) · [Index](../../WP01-foundation.md)

## Slice 17 — doctor report route (beta S6)

Recorded under the standing owner approval for beta S6. Route half of the slice; the view half is in [WP13 records 03](../WP13/records-03.md).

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
