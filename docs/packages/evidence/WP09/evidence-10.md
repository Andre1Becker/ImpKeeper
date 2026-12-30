# WP09 · Evidence 10

[Previous](evidence-09.md) · [Index](../WP09-extension-manager-slices.md)

## Slice proposal — Q5b extract extension read projection

- **Objective:** move the WP09 visible-install and scope-rule read/projection family out of `crates/impkeeper-storage/src/extensions.rs` into a private child module `crates/impkeeper-storage/src/extensions/read_installs.rs`, preserving identical results, ordering, project isolation and refusal cases, with no public crate API or behavior change.
- **Chosen family and module boundary:** the visible-install/scope-rule read projection — `InstallRow`, `INSTALL_SELECT`, `RawInstall`, `raw_install`, `decode_install`, `load_install`, `require_install`, `visible_installs`, `decode_scope_rule`, `install_rules` and `all_project_rules`. The parent keeps generic helpers (`payload_error`, `ext_error`, `project_key`) and the activation, audit, review and catalog sections; it declares `mod read_installs;`, imports the parent-only items (`INSTALL_SELECT`, `all_project_rules`, `decode_install`, `decode_scope_rule`, `raw_install`) and re-exports the `pub(crate)` items (`InstallRow`, `install_rules`, `load_install`, `require_install`, `visible_installs`) so sibling storage modules keep the same `crate::extensions::*` paths.
- **Non-goals:** no behavior change, no production logic rewrite, no SQL, ordering, transaction or migration changes, no test removal, renaming or weakening, no public crate API or export change, no changes to activation/audit/catalog reads, no documentation or roadmap status edits, no commit or push.
- **Allowed files:** `crates/impkeeper-storage/src/extensions.rs` (move only, remove the now-unused `ScopeRule` import, add `mod read_installs;` and its imports/re-exports), new private module `crates/impkeeper-storage/src/extensions/read_installs.rs`, new focused characterization test `crates/impkeeper-storage/tests/extension_reads.rs`, this evidence file.
- **Acceptance checks mapped to tests:**
  - Identical results and ordering: `cargo test --locked -p impkeeper-storage --test extension_reads` — `extension_install_reads_return_records_in_install_order_and_isolate_projects` (record fields, ascending install order, identical order with `list_extension_overview_bounded`), `extension_scope_rule_reads_order_rules_and_isolate_projects` (rules ordered by install sequence, scope kind and scope id), `extension_catalog_scope_projection_orders_isolates_and_reports_availability` (catalog and exposure availability from the scope-rule projection).
  - Project isolation: the same tests assert own-project and global installs are visible, foreign-project installs and activations are excluded, and an activation pointing at an invisible install is refused with `extension_payload`.
  - Refusal cases: `extension_install_reads_refuse_corrupt_payload_and_missing_schema` plus the refusal assertions in the other tests (`extension_not_found`, `extension_payload`, `extension_schema`, `extension_limit`, `extension_identity`, `extension_filter`, `extension_scope_invalid`).
  - Existing focused coverage: `cargo test --locked -p impkeeper-storage --test storage list_extension_overview` — `list_extension_overview_bounded_filters_orders_truncates_and_reports_state` (visible installs, truncation bound and scope-rule availability).
  - `cargo fmt --all -- --check` clean; `cargo check --locked -p impkeeper-storage --all-targets` clean; `graphify update .` succeeds.
- **Budget:** one implementer, one independent reviewer; local focused checks only, no paid services or live devices.

## Implementation notes

- **Family moved:** visible-install/scope-rule read projection in `crates/impkeeper-storage/src/extensions/read_installs.rs` (225 lines): `InstallRow`, `INSTALL_SELECT`, `RawInstall`, `raw_install`, `decode_install`, `load_install`, `require_install`, `visible_installs`, `decode_scope_rule`, `install_rules`, `all_project_rules`. Moved bodies, SQL strings, ordering clauses and error labels are unchanged; only visibility and rustfmt line wrapping changed where the parent calls in (`pub(super)` for `INSTALL_SELECT`, `raw_install`, `decode_install`, `decode_scope_rule`, `all_project_rules`; `pub(crate)` items keep `pub(crate)`). `payload_error` remains in the parent and is used from the child through `super::`.
- **Characterization tests added before the move (all passed on the unchanged base `ff970b4`):** `crates/impkeeper-storage/tests/extension_reads.rs` with 4 tests:
  - `extension_install_reads_return_records_in_install_order_and_isolate_projects`
  - `extension_install_reads_refuse_corrupt_payload_and_missing_schema`
  - `extension_scope_rule_reads_order_rules_and_isolate_projects`
  - `extension_catalog_scope_projection_orders_isolates_and_reports_availability`
  - All fixtures are deterministic temporary SQLite files; no sleeps, live services or devices.
- **Affected test names and counts (before → after):**
  - `cargo test --locked -p impkeeper-storage --test extension_reads` (4 tests): before 4 passed, 0 failed, 0 ignored, 0 filtered; after 4 passed, 0 failed, 0 ignored, 0 filtered. Exit 0 both times.
  - `cargo test --locked -p impkeeper-storage --test storage list_extension_overview` (1 test, 35 filtered): before 1 passed, 0 failed, 35 filtered; after 1 passed, 0 failed, 35 filtered. Exit 0 both times. Name: `list_extension_overview_bounded_filters_orders_truncates_and_reports_state`.
- **Commands and results:** `cargo fmt --all -- --check` exit 0; `cargo check --locked -p impkeeper-storage --all-targets` exit 0 with no warnings or errors; `graphify update .` exit 0. No full workspace suite was run.
- **Line counts:** `crates/impkeeper-storage/src/extensions.rs` 6,393 lines before, 6,198 lines after (`-195`: 206 deletions — 204 moved block lines, one unused `ScopeRule` import and one reformatted import line — against 11 insertions for `mod read_installs;`, the import/re-export block and the import reformat). New module `crates/impkeeper-storage/src/extensions/read_installs.rs` is 225 lines; new test `crates/impkeeper-storage/tests/extension_reads.rs` is 829 lines.
- **Behavior preservation:** the moved SQL (`INSTALL_SELECT`, `load_install` key lookup, `visible_installs` project/global filter with `ORDER BY install_seq ASC`, `install_rules` and `all_project_rules` ordering), manifest/permission-digest revalidation, project-key ownership check, error labels and call-sites are unchanged; existing tests were not modified.
- **Residual risks:** low; `extensions.rs` still holds the activation, audit, review and catalog read families for later slices. `cargo check --all-targets` compiles sibling storage modules against the re-exported paths; no full workspace suite was run locally.
- **Files changed:** `crates/impkeeper-storage/src/extensions.rs` (modified), `crates/impkeeper-storage/src/extensions/read_installs.rs` (new), `crates/impkeeper-storage/tests/extension_reads.rs` (new), `docs/packages/evidence/WP09/evidence-10.md` (new). Changes left uncommitted for parent review.

## Result — accepted with fixture evidence

- Status: accepted 2026-12-30 under the standing owner approval for quality slice Q5b.
- Implementation commit `a03e6ae`; CI run [52857770108](https://github.com/Andre1Becker/ImpKeeper/actions/runs/52857770108) passed all four jobs (commit-policy, checks, ui, desktop). Acceptance commit `8bb441c` (docs-only) CI run [52860059035](https://github.com/Andre1Becker/ImpKeeper/actions/runs/52860059035) passed all four jobs.
- Review: independent reviewer verdict **approve**, no blocking or major findings. Verified moved family bodies/SQL/ordering/error labels byte-identical apart from rustfmt wrapping and visibility glue, `pub(crate)` paths preserved, no production/SQL/transaction/migration change outside the move, and the 4 deterministic characterization tests are meaningful (results, ordering, project isolation, refusal labels). Minor notes: the implementation-notes visibility wording was corrected in this acceptance commit; a section banner remains over the parent's remaining row helpers (acceptable).
- Checks: `cargo test --locked -p impkeeper-storage --test extension_reads` exit 0 with 4 passed before and after; `cargo test --locked -p impkeeper-storage --test storage list_extension_overview` exit 0 with 1 passed / 35 filtered before and after; `cargo fmt --all -- --check` exit 0; `cargo check --locked -p impkeeper-storage --all-targets` exit 0 with no warnings; `graphify update .` exit 0.
- Size: `extensions.rs` 6,393 → 6,198 lines; new private module 225 lines; new characterization test 829 lines.
- Residual risks: none identified; activation, audit, review and catalog read families remain in `extensions.rs` for later slices; no full workspace suite locally (CI `checks` job ran it and passed).
