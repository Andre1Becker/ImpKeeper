# WP01 · Records 07

[Previous](records-06.md) · [Next](records-08.md) · [Index](../../WP01-foundation.md)

## Slice 16 — remaining read-only doctor coverage (beta S7)

Status: accepted with fixture evidence under the standing owner approval for beta S7; implementation `9dff11f`, [CI run 52450048850](https://github.com/Andre1Becker/ImpKeeper/actions/runs/52450048850) with all four jobs green. No live evidence is claimed.

**Gap analysis (code at `f30ac96`).** The items of the [beta row S7](../../../work-plan/beta-chat-setup.md):

| Item | State | Evidence |
|---|---|---|
| Existing coverage | eight checks, none for the five areas | `crates/impkeeper-cli/src/doctor.rs:26`–`:33`, `:930`–`:940`; `doctor.setup` states that recorded files are not checked (`:816`). |
| Vault | missing | No check. The record names the vault and passphrase files (`setup_command.rs:659`–`:666`); the vault refuses a wider mode, foreign owner, hard link, oversize file or untrusted parent (`crates/impkeeper-security/src/vault.rs:293`, `:372`–`:387`). |
| Owner auth metadata | missing | No check. The record names the enrollment token file (`setup_command.rs:655`–`:658`); the reader refuses symlinks, non-files and oversize files (`enrollment.rs:133`–`:150`). |
| Provider routes | missing | No check. The record names the route file (`setup_command/provider.rs:149`–`:160`); `load_provider_route` validates it but also opens the vault and passphrase files (`provider_route.rs:262`, `:344`). |
| Consent | missing | No check. A read-only registry reader exists (`crates/impkeeper-providers/src/capability.rs:555`, `:930`). |
| Emergency stop | missing | No check. State lives in `emergency_stop_state` in the state database; the storage reader needs a writable-type `Database` (`crates/impkeeper-storage/src/emergency_stop.rs:342`). |
| Record details over a read-only connection | missing | `read_setup_progress` returns step names only (`crates/impkeeper-storage/src/setup.rs:90`); `setup_record` needs a `Database` (`:186`). |
| Strict exit codes, stable IDs | present | `doctor.rs:878`, `:968`; new IDs are appended. |

**Objective.** Append `doctor.vault`, `doctor.owner_auth`, `doctor.provider_routes`, `doctor.provider_consent` and `doctor.emergency_stop` to [doctor contract v1](../../../contracts/doctor-contracts.md), in this order. Paths come from the setup record.

**Non-goals.** No unlock or decryption, no read of vault, passphrase or token content, no write, migration, network or `--fix`; no new CLI flag, schema or contract version; no checks for files the setup record does not name.

**Contracts.** [Doctor](../../../contracts/doctor-contracts.md) check table. `DOCTOR_CONTRACT_VERSION` stays 1: checks are only appended.

**Allowed files.** `crates/impkeeper-cli/src/doctor.rs`, `crates/impkeeper-cli/src/provider_route.rs` (split parsing from the referenced-file checks, no behaviour change), `crates/impkeeper-cli/tests/doctor.rs`, read-only helpers in `crates/impkeeper-storage` (`setup.rs`, `emergency_stop.rs`), one constant made public in `crates/impkeeper-security` (`enrollment.rs`), `.github/workflows/ci.yml` (check-ID list), the doctor contract, this brief, the roadmap and package index.

**Acceptance checks.** `tests/doctor.rs` runs the binary against fixtures for the ok, info, warn and fail states of each new check, `--strict` exit codes, human and JSON agreement, an unchanged data directory, no token, passphrase or vault content in output, and fail-closed unreadable sources.

**Budget.** One implementation session; fixtures only, no live provider calls, no paid services.

**Stays open.** Token stores (subscription OAuth, enrollment, session and grant stores) and hand-written route files are named only on command lines, so the doctor cannot find them. Durable task state, quota, knowledge, extension and UI checks stay with their packages.

**Result (2026-12-29, local fixture evidence).** The five checks are implemented. The independent review blocked on one finding and raised one important and four minor ones; the fixes were applied and the focused re-review approved:

- The registry-schema remediation no longer names `impkeeper migrate`, which switches the registry to WAL; it names `serve` or `run` with `--provider-route`.
- Metadata refusals of the real readers are now reported: passphrase file without owner-read bit, hard-linked or over 514 bytes; unreadable route references; hard-linked token file.
- Fixtures were added for vault size, passphrase non-file and the CA file; the emergency-stop `migrate` path is quoted.

Commands and counts: `cargo fmt --all --check` clean; `cargo clippy --locked --workspace --all-targets -- -D warnings` clean; `cargo test --locked --workspace --no-fail-fast` 1811 passed, 0 failed (of these `doctor` 32, `setup_cli` 20, `setup_wizard` 6, `setup_interactive` 10, `setup_api` 6, `setup_activation` 1, `provider_route` 11, `docs_links` 1, `impkeeper-security` library 247, `impkeeper-storage` library 7); `scripts/pre-push.sh --base origin/master` passed; gitleaks on the changed files found no leaks. Implementation [CI run 52450048850](https://github.com/Andre1Becker/ImpKeeper/actions/runs/52450048850): `commit-policy`, `checks`, `ui` and `desktop` succeeded.

**Limits.**

- Metadata only: the vault, passphrase, credential and token files are never opened, so a wrong passphrase or invalid token content is not detected.
- Only files the setup record names are covered, plus what the route file names. Token stores and route files passed only on a command line are not.
- An absent passphrase file is `info` in `doctor.vault`; `doctor.provider_routes` reports `fail` when the route names it.
- Check 12 recognises `registry schema is not current` by the `RegistryError::Migration` message string. A typed variant would need a change in `impkeeper-providers`.
- Foreign file owners and the upgrade of an older registry through `serve` or `run` are untested.
- Metadata refusals: the passphrase file warns when hard-linked, over 514 bytes or without owner-read (`0o400`); referenced route files without `0o400` fail; a hard-linked token file warns.
- The registry remediation names `serve` or `run` with `--provider-route`, never `migrate`.
- `DOCTOR_CONTRACT_VERSION` stays 1; check IDs 9–13 are appended and the CI check-ID list includes them.
- Open, non-blocking (re-review observation): the readability closure in `doctor.provider_routes` omits `valid_cli_path`, so a path over 1024 bytes or with control characters could show `ok` while `load_provider_route` rejects it.
- Open: older `database_remediation` strings remain unquoted.

## Slice history

- [Remaining read-only doctor coverage](#slice-16--remaining-read-only-doctor-coverage-beta-s7) — accepted 2026-12-29 with fixture evidence; workspace 1811 passed (147 suites), `doctor` 32, `setup_cli` 20, `setup_wizard` 6, `setup_interactive` 10, `setup_api` 6, `setup_activation` 1, `provider_route` 11, security library 247, storage library 7, `docs_links` 1 passed, clippy and fmt clean, pre-push passed, gitleaks clean; block fixed and focused re-review approved; [CI run 52450048850](https://github.com/Andre1Becker/ImpKeeper/actions/runs/52450048850)
- [Guarded setup writes, review and activation over the product API](records-06.md#slice-15--guarded-setup-writes-review-and-activation-over-the-product-api-beta-s5) — accepted 2026-12-29 with fixture evidence; workspace 1805 passed, `setup_api` 6, `setup_cli` 20, `setup_wizard` 6, `setup_interactive` 10, `setup_activation` 1, `service_product_api` 46, `docs_links` 1 passed, clippy and fmt clean, pre-push passed (1496 Rust tests of the affected packages, 562 UI unit tests, UI gates), gitleaks clean, UI e2e 36 passed before the review and not rerun (no UI file changed by the fixes); review and focused re-review approved; [CI run 52429874823](https://github.com/Andre1Becker/ImpKeeper/actions/runs/52429874823)
- [Effective project/profile autonomy and persistent overrides](records-05.md#slice-14--effective-projectprofile-autonomy-and-persistent-overrides-beta-s4) — accepted 2026-12-29 with fixture evidence; workspace 1798 passed, storage `autonomy` 1, `reversible_file_changes` 12, `registry_cli` 6, `cli` 10, `doctor` 26, `policy` 10, `docs_links` 1 passed, clippy clean, pre-push 1799 passed, gitleaks clean; review approved; [CI run 52414363485](https://github.com/Andre1Becker/ImpKeeper/actions/runs/52414363485)
- [Project root, profile inheritance, indexing filters and extension default](records-04.md#slice-13--project-root-profile-inheritance-indexing-filters-and-extension-default-beta-s3) — accepted 2026-12-28 with fixture evidence; workspace 1794 passed, `setup_cli` 20, `setup_wizard` 6, `setup_interactive` 10, `registry_cli` 5, `registry_wizard` 2, storage `registry` 10, UI 562 unit and 36 e2e passed, clippy and fmt clean, pre-push 1795 passed; focused re-review approved; [CI run 52399800342](https://github.com/Andre1Becker/ImpKeeper/actions/runs/52399800342)
- [Privacy and budget setup sections](records-04.md#slice-12--privacy-and-budget-setup-sections-beta-s2) — accepted 2026-12-28 with fixture evidence; `setup_cli` 17, `setup_wizard` 4, `setup_interactive` 10, `setup_activation` 1, clippy clean, pre-push 489 passed; focused re-review approved; [CI run 52376834497](https://github.com/Andre1Becker/ImpKeeper/actions/runs/52376834497)
- [Interrupt and resume evidence for the core setup steps](records-03.md#slice-11--interrupt-and-resume-evidence-for-the-core-setup-steps-beta-s1) — accepted 2026-12-28 with fixture evidence; review fixes re-reviewed
- [Provider step of the setup manifest](records-03.md#slice-10--provider-step-of-the-setup-manifest) — accepted 2026-12-28 with fixture evidence; review fixes not re-reviewed
- [Setup progress route and live setup notice](records-02.md#slice-9--setup-progress-route-and-live-setup-notice) — accepted 2026-12-28 with fixture evidence; review fixes not re-reviewed
- [Shared first-run progress](records-02.md#slice-8--shared-first-run-progress) — accepted 2026-12-28 with fixture evidence
- [Interactive start of the first-run wizard](records-02.md#slice-7--interactive-start-of-the-first-run-wizard) — accepted 2026-12-28 with fixture evidence; review fixes not re-reviewed
- [Activation enforcement](records-02.md#slice-6--activation-enforcement) — accepted 2026-12-28 with fixture evidence; review fixes not re-reviewed
- [Closing `doctor` run of `setup`](records-01.md#slice-5--closing-doctor-run-of-impkeeper-setup) — 2026-12-28, fixture evidence

- [Doctor setup check](records-01.md#slice-3--doctor-setup-check-proposal) — accepted 2026-12-28 with fixture evidence
- [`project new` and `profile new` terminal wizards](records-01.md#slice-4--project-new-and-profile-new-terminal-wizards-proposal) — accepted 2026-12-28 with fixture evidence; review fixes not re-reviewed
Accepted slice proposals and their results are recorded verbatim in the [WP01 slice evidence](../WP01-foundation-slices.md). New accepted slices add one line here and their detail there.

- [Interactive `impkeeper setup` wizard](records-01.md#slice-2--interactive-impkeeper-setup-wizard-proposal) — accepted 2026-12-28 with fixture evidence; review fixes not re-reviewed
- [Setup record and non-interactive `impkeeper setup`](records-01.md#slice-2026-12-28--setup-record-and-non-interactive-impkeeper-setup-proposal) — accepted 2026-12-28 with fixture evidence; review fixes not re-reviewed
- [Accepted slice — Round 23 installation doctor core checks (`impkeeper doctor`)](evidence-01.md#accepted-slice--round-23-installation-doctor-core-checks-synapbench-doctor)

## Result

Per-slice results are in the [slice evidence](evidence-01.md#result):

- [2026-12-16 — implementation and local acceptance checks complete (awaiting owner review / first CI run)](evidence-02.md#2026-12-16--implementation-and-local-acceptance-checks-complete-awaiting-owner-review--first-ci-run)
