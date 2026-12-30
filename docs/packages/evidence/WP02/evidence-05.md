# WP02 · Evidence 05

[Previous](evidence-04.md) · [Index](../WP02-security-vault-slices.md)

## Slice proposal — Q4 separate remote origin/session tests

- **Objective:** move one coherent origin/session test group out of `crates/impkeeper-security/src/remote.rs` into a private test module under `crates/impkeeper-security/src/remote/`, preserving every test name, body, refusal assertion and audit assertion, with no production change.
- **Non-goals:** no production authorization rewrite, no behavior change, no test removal, renaming or weakening, no changes outside the remote test module and its declaration, no documentation or roadmap status edits.
- **Chosen family:** the paired-session recovery, origin and CSRF refusal tests built on the shared session-store fixture glue (`start_with_session_store`, `start_with_stores`, `exchange`, `pair`, `SAME_ORIGIN`): `a_paired_session_survives_restarts_until_revoked_or_idle_for_30_days`, `a_consumed_bootstrap_token_stays_dead_when_a_token_store_is_added_later`, `a_token_used_while_the_token_store_was_off_is_not_accepted_when_it_returns`, `only_requests_of_the_own_page_extend_the_idle_expiry`, `a_restart_for_another_project_narrows_the_stored_scope`, `csrf_recovery_refuses_other_sites_and_anonymous_callers`, `revocation_also_on_a_read_only_service_stays_after_restart`.
- **Allowed files:** `crates/impkeeper-security/src/remote.rs` (move only plus `mod origin_session_tests;`), new private test module `crates/impkeeper-security/src/remote/tests/origin_session_tests.rs`, this evidence file.
- **Acceptance checks:**
  - Test inventory before/after compared via `cargo test --locked -p impkeeper-security remote -- --list`: same 110 test leaf names and count; moved seven retain names and assertions.
  - `cargo test --locked -p impkeeper-security remote`: all 110 tests pass with real exit code 0.
  - `cargo fmt --all -- --check`: clean.
  - `cargo fmt --all` allowed only for whitespace/line reflow.
- **Budget:** one implementer, one reviewer; local focused checks only, no paid services or live devices.

## Implementation notes

- **Inventory before/after:** `cargo test --locked -p impkeeper-security remote -- --list` exited 0 on both sides. Before: 110 tests (110 unique leaf names). After: 110 tests (110 unique leaf names); leaf-name diff empty in both directions. The seven moved tests now appear under `remote::tests::origin_session_tests::<same name>`; all other test paths unchanged.
- **Test command:** `cargo test --locked -p impkeeper-security remote` exited 0: `test result: ok. 110 passed; 0 failed; 0 ignored; 0 measured; 143 filtered out; finished in 59.68s` (unit binary `impkeeper_security`), with the other targets reporting 0 matching tests.
- **Format check:** `cargo fmt --all -- --check` exited 0 after `cargo fmt --all` reflowed the moved helpers (whitespace and one trailing comma only; non-whitespace token comparison of moved block differs only by that comma).
- **Line counts:** `crates/impkeeper-security/src/remote.rs` 20,070 lines before, 19,757 lines after. New module `crates/impkeeper-security/src/remote/tests/origin_session_tests.rs` is 311 lines, declared as `mod origin_session_tests;` inside `mod tests` in `remote.rs`.
- **Moved test count:** 7 test functions plus the 5 private fixture helpers/constants they exclusively use; no production code or public test helper changed.
- **Files changed:** `crates/impkeeper-security/src/remote.rs` (modified), `crates/impkeeper-security/src/remote/tests/origin_session_tests.rs` (new), `docs/packages/evidence/WP02/evidence-05.md` (new).
