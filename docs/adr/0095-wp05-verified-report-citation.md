# ADR 0095 — Real fixture project and verified source-line citation for the report tool

- Status: accepted under the standing owner approval; independently reviewed, locally verified and CI [50906893165](https://github.com/Andre1Becker/SynapBench/actions/runs/50906893165) passed on `6534d44`
- Decision scope: the sandboxed report worker (`crates/synapbench-cli/src/bin/report_worker.rs`), the pure declaration check `citation_declared_in` and bound `MAX_SOURCE_BYTES` in `crates/synapbench-runtime/src/lib.rs`, the data-only MVP fixture projects under `fixtures/mvp/` and the real-worker CLI tests; [runner contract](../contracts/runner-contracts.md) version 6 (`RUNNER_CONTRACT_VERSION = 6`); orchestrator contract 37, product API wire version 1, provider contract 3 and schema 32 unchanged

## Context

The headless runner and service read the bound test report through the process-isolated `synapbench-report-worker` inside the WP02 `read` sandbox, but the worker returned whatever citation JSON the report contained: the cited `file` and `line` were validated only syntactically by the runtime `Citation` rules and never checked against the project's source. Every real-worker CLI test wrote the report from `fixtures/wp04/test-report.json` into a temporary root without any source tree, so "the cited line" was a claim nobody verified. MVP task list item 3 asks for a real read-only report tool over a real fixture project with citation verification against the expected line and project-B denial.

## Decision

- Add data-only MVP fixture projects: `fixtures/mvp/project-a/` is a standalone Rust crate (own `[workspace]` table, not a SynapBench workspace member) whose `src/validation.rs` declares the intentionally failing test `rejects_empty_name` on line 27 and whose `reports/test-report.json` is the exact citation `{"test":"rejects_empty_name","file":"src/validation.rs","line":27}`; `fixtures/mvp/project-b/` carries its own report and source with synthetic canary markers. No SynapBench test compiles or runs the fixture crates.
- After the existing sandbox application and bounded report read, the worker parses the report with the runtime `Citation` rules, opens the cited `file` relative to the project root (same safe relative-name rules, inside the WP02 `read` Landlock/seccomp profile, so a symlink that leaves the root is refused by the kernel while an in-root symlink is followed), reads at most `MAX_SOURCE_BYTES = 262_144` bytes as UTF-8 and requires `citation_declared_in`: the 1-based cited line exists and, after leading whitespace and optional `pub`, `pub(crate)` or `async` qualifiers, starts with `fn <name>(` where `<name>` is the last `::` segment of the cited test. A returned verification failure exits with status 5 and prints nothing after `started`; the runtime maps the non-zero exit to the existing `report_unavailable` outcome. This is a lexical check only: no parsing of comments, strings, test attributes or module paths, and no hard-link provenance check. The existing worker deadline remains in effect for blocked operations. On success the worker prints the unchanged report bytes.
- `synapbench run`/`serve` behaviour, flags and outputs are unchanged apart from `contract_version = 6`; real-worker CLI tests copy `fixtures/mvp/project-a` into the temporary project root and bind `reports/test-report.json`; the `runtime-fixture` process scenarios and the `pool-fixture` multi-tool scenario write the real cited source next to their report.

## Consequences

- A citation whose line, test name or file does not match the project source never reaches the runner: the dispatched effect stays unconfirmed and the runner marks it uncertain (`reconciling`), with no step-2 checkpoint and no continuation provider turn.
- The runtime `Citation` wire shape, the journal receipt `{"report": {...}}`, the checkpoint and continuation are unchanged, so no migration, event type or recovery change is needed.
- Bumping `RUNNER_CONTRACT_VERSION` to 6 changes the reported contract version of the runner outcome, tick, summary and product-API ready objects.

## Alternatives rejected

- Verify the citation in the runner or runtime after the worker returns: the parent would have to read project files outside the sandboxed worker, widening the trusted host's file access; the worker already runs inside the project-root Landlock profile.
- Add a distinct `citation_unverified` outcome label: it would change the runtime outcome set and every outcome mapping for a slice that only needs fail-closed behaviour; it stays carried forward.
- Return the verified source line or a digest in the citation: it changes the `Citation` wire shape (`deny_unknown_fields`), the receipt and the continuation comparison; a source-line digest in the receipt stays carried forward.
- Execute the fixture project's failing test to derive the report: it needs an allowlisted toolchain execution path, which is outside this data-only slice.

## Follow-ups

Executing the fixture project's failing test with an allowlisted toolchain, a source-line digest in the receipt, a distinct `citation_unverified` label, live HTTPS provider route with vault/broker credentials, failover route switch to provider B, project isolation proof in the live flow, reproducible demo runbook, WP05 closure, Gate C and live evidence remain open.
