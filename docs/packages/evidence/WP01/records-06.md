# WP01 · Records 06

[Previous](records-05.md) · [Index](../../WP01-foundation.md) · [Next](records-07.md)

## Slice 15 — guarded setup writes, review and activation over the product API (beta S5)

Status: accepted 2026-12-29 under the standing owner approval for beta S5, with fixture evidence only; implementation `ff94e21`, [CI run 52429874823](https://github.com/Andre1Becker/ImpKeeper/actions/runs/52429874823), all four jobs passed. Cross-link: [WP13](../../WP13-live-ui-dashboards.md).

**Gap analysis (code at `878ed31`).** The items of the [beta row S5](../../../work-plan/beta-chat-setup.md):

| Item | State | Evidence |
|---|---|---|
| Shared step contract and validation | present, CLI only | `Plan::validate` and `Plan::apply` are private to the CLI binary (`crates/impkeeper-cli/src/setup_command.rs:298`, `:678`). |
| Guarded step writes | missing | `apply` runs all five steps and the activation in one call (`setup_command.rs:694`–`:751`). The only setup route is the read `GET /api/v1/setup` (`crates/impkeeper-security/src/remote.rs:2057`, `:4931`); `ProductControlSource` has no setup method. |
| Review without writing | missing over the API | `--dry-run` only (`setup_command.rs:128`, `:641`). |
| Activation | missing over the API | Storage `activate_setup` requires all five steps (`crates/impkeeper-storage/src/setup.rs:277`); no route calls it. |
| Stale step refusal | missing | The record has no revision (`setup.rs:29`–`:35`). Steps are only added and never change (`:251`–`:270`), so the number of recorded steps is a monotonic revision without a migration. |
| Refusal after activation | present in storage and plan | `already_activated` (`setup.rs:248`, `:289`, `setup_command.rs:306`); no API write reaches it. |
| Never echo credentials | present for the CLI manifest | Secrets are file references and `secret_in_manifest` refuses their content (`setup_command.rs:401`–`:409`). CLI errors are free text, so a route needs a closed label mapping. |
| Owner role, read-only, CSRF, audit conventions | present, to reuse | `remote.rs:1439` (read-only), `:2884` (owner), `:3331` (audit before mutation), `:577` (source attached after start). |

**Objective.** `POST /api/v1/setup/review`, `POST /api/v1/setup/steps/{step}` and `POST /api/v1/setup/activate` on the write-capable `serve`, running the CLI's own plan and step code ([ADR 0194](../../../adr/0194-wp01-setup-write-routes.md), [setup contracts](../../../contracts/setup-contracts.md#product-api-setup-writes)). Product API contract 26.

**Non-goals.** UI rendering (S6); the closing `doctor` report over the API (S6); a first task; a record reset or edit; new manifest fields, record version or SQLite schema; provider requests; restricting installations without a record.

**Contracts.** [Setup](../../../contracts/setup-contracts.md#product-api-setup-writes), [product API](../../../contracts/product-api-contracts.md) version 26, [interface](../../../contracts/interface-contracts.md) 57 (mirror literal only).

**Allowed files.** `impkeeper-security` `product_api.rs`, `remote.rs` and tests; `impkeeper-cli` `setup_command.rs`, `setup_command/`, `serve.rs` and tests; contract version literals in tests, UI, fixtures and `scripts/mvp/`; the contracts above and the interface changelog, ADR 0194 and its index, this brief, the WP13 brief, the roadmap and package index.

**Acceptance checks.** Real `serve` over loopback with a paired owner: exact response key sets; `401` anonymous, `403 owner_required`, read-only refusal, unknown keys refused; review equals the CLI `--dry-run` and writes nothing; each step commits and resumes a partial record; stale revision `version_conflict`, wrong order `step_out_of_order`, after activation `already_activated`; `policy_change` `started` and `allowed`; canary token, passphrase and provider key absent from responses and audit rows; activation refused while a step is missing, then `GET /api/v1/setup` reports `activated`; CLI setup tests stay green.

**Budget.** One implementation session; fixtures only, no live provider calls, no paid services.

**Result (local, 2026-12-29, fixtures).** Built as above. A review is audited like a write, and the three secret inputs may not name one of the service's own files. `cargo fmt --all --check` and `cargo clippy --locked --workspace --all-targets -- -D warnings` clean; `cargo test --locked --workspace --no-fail-fast` 1805 passed, 0 failed (`setup_api` 6, `setup_cli` 20, `setup_wizard` 6, `setup_interactive` 10, `setup_activation` 1, `service_product_api` 46, `docs_links` 1); `gitleaks dir` over the changed files found no leaks. In `ui/`, run before the review: `format:check`, `lint`, `typecheck`, `policy:check` and `build` clean, 562 unit and 36 e2e tests passed; the review fixes change no UI file, so e2e was not rerun. `scripts/pre-push.sh --base origin/master` passed with 1496 Rust tests of the affected packages, 0 failed, and repeated the UI checks without e2e. Independent review approved with no blocking finding; its two important and its minor findings are applied in `ff94e21`, and the focused re-review approved.

**Limits.**

- Every request carries the complete valid manifest.
- An owner session can name server files; [ADR 0194](../../../adr/0194-wp01-setup-write-routes.md#consequences) states what remains, including an owner-only file sent as a credential to a chosen `base_url`.
- Side effect of reserving the service's own files: a service started with the setup-issued `owner.token` (or with a `--provider-route` whose passphrase file the draft names) refuses to resume setup over the API with `invalid_path: enrollment_token_file` (or `invalid_path: passphrase_file`). It fails closed. Workaround: pair the service with a separate token file, or resume with the CLI. S6 has to document this.
- `serve` still needs `--project`, `--project-root` and a model route before setup exists, and does not load a route file that setup writes (S6).
- Activation over the API runs no closing `doctor` (S6).
- A read-only service answers `403 route_not_allowed`, the existing convention.
- A review is audited and answers `503 source_unavailable` if its `allowed` audit row fails; the audit-failure paths of a review have no test.
- No migration: the revision is the number of recorded steps. `ui/README.md` still names interface contract 17; that predates this slice and stays open.
