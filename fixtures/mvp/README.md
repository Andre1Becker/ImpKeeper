# MVP fixture projects

Data-only fixture projects for the MVP "read test report" tool
([MVP task list](../../docs/mvp-task-list.md) items 3 and 9) and the
[reproducible MVP demo runbook](../../docs/runbooks/mvp-demo.md). They are
standalone crates (each has its own `[workspace]` table) and are not members of
the SynapBench workspace; no SynapBench workspace test builds them (the
`mvp_demo_fixture` test copies project-a to a temporary directory and runs its
own `cargo test --offline` there).

- `project-a/`: `src/validation.rs` declares the intentionally failing test
  `rejects_empty_name` on line 27; `reports/test-report.json` is the exact
  citation `{"test":"rejects_empty_name","file":"src/validation.rs","line":27}`
  and the expected answer is: `` `rejects_empty_name` failed at `src/validation.rs:27`. ``
  The declaration line is derived from the source content and asserted by
  `crates/synapbench-cli/tests/mvp_demo_fixture.rs`; the failing assertion is
  on line 28.
- `project-b/`: a second project whose report and source carry synthetic
  canary markers (`MVP_PROJECT_B_REPORT_CANARY_4417`,
  `MVP_PROJECT_B_SOURCE_CANARY_4417`) that must never appear in project-A
  provider requests, events, outputs, exports or database bytes.
- `fixture-provider.py`: loopback-only (`127.0.0.1`) OpenAI-compatible fixture
  provider serving the recorded `fixtures/wp04/tool-turn.sse` and
  `citation-turn.sse` turns for the runbook's fixture layer; scripts
  `approval-then-citation`, `tool-then-citation` and `tool-then-quota` (the
  documented `429 insufficient_quota` injection). Python 3 standard library
  only, no network egress and no credentials.

No file here contains real project data, credentials or live-system canaries.
