# MVP fixture projects

Data-only fixture projects for the MVP "read test report" tool
([MVP task list](../../docs/mvp-task-list.md) item 3). They are standalone crates
(each has its own `[workspace]` table) and are not members of the SynapBench
workspace; no SynapBench test compiles or runs them.

- `project-a/`: `src/validation.rs` declares the intentionally failing test
  `rejects_empty_name` on line 27; `reports/test-report.json` is the exact
  citation the report worker verifies against that line.
- `project-b/`: a second project whose report and source carry synthetic
  canary markers that must never appear in project-A provider requests,
  events, outputs or database bytes.
