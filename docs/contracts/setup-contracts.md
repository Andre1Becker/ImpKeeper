# ImpKeeper first-run setup contracts (WP01)

| Field | Value |
|---|---|
| Manifest version | 1 |
| Product API setup writes | contract version 26, accepted ([ADR 0194](../adr/0194-wp01-setup-write-routes.md)) |
| Setup record version | 1 |
| SQLite schema | 46 (`migrations/0046_setup_record.sql`) |
| Owner | [WP01](../packages/WP01-foundation.md) |
| Decision | [Round 25](../round-25-decisions.md), Q296–Q303 |

## Scope

The non-interactive first-run setup, its durable record, its read-only status and the activation enforcement below. [`doctor`](doctor-contracts.md) reports the record.

## Shared read-only setup progress

The storage helper `read_setup_progress` reads a single SQLite snapshot. A missing table or record is `NotStarted`, with all mandatory steps missing; an unactivated record is `Partial` while steps are missing and `AwaitingActivation` when all mandatory steps are recorded. An activated record is `Activated`, with no missing steps. Missing step names follow `SETUP_STEPS` order. The helper does not read step details, paths, or timestamps (it checks only whether activation is present), and propagates SQLite query failures rather than treating them as a missing record. `doctor.setup` uses this view and still reports `AwaitingActivation` as `partial` with an empty `missing_steps` list. The helper provides no setup write; the [product API writes](#product-api-setup-writes) are separate routes. The owner-only [`GET /api/v1/setup`](product-api-contracts.md#get-apiv1setup-contract-version-24) route publishes this view, and the live view shows a notice while the phase is `partial` or `awaiting_activation`; setup itself stays in the terminal.

## Activation enforcement

Until a durable setup record is activated (Q300, Q303), including when the state database, setup table or setup record does not yet exist, the refusal label is `setup.incomplete`:

- No task is claimed or run. The check sits in the claim-head transaction and its read-only peek. `impkeeper serve` reports `busy` ticks with reason `setup.incomplete` and keeps polling; it also wakes no waiting task. `impkeeper run` fails with that label before it creates, reclaims or resumes a task. Queued tasks stay queued. Product API task submissions also refuse without queuing a new task.
- `project new` and `profile new` (flags, manifest, terminal wizard, also `--dry-run`) and the product API project and agent profile `POST` routes (`409 {"error":"setup.incomplete"}`) write no record or directory. The refusal has a `blocked_action` audit entry with outcome `denied` when a separate, safe audit target is available; a CLI `--dry-run` writes none.
- `setup`, its resume, `setup status`, `doctor`, reads and listings are not restricted.

A record that cannot be read refuses the same operations (CLI `setup_record_unavailable` or a storage error, product API `503 source_unavailable`).

Chat replies are not task execution and stay allowed; whether activation should gate them is open. Stop old workers before an upgrade; this gate does not interrupt work already holding a lease in an older process.

### Operator-led upgrade

An older installation without a setup record must activate through the same manifest as a new installation. Back up the state, audit and installation files and stop running workers first. Point a version 1 manifest at the existing state and audit databases using `--db` and `--audit-db`; reference the existing owner token, vault and passphrase files when present. Declare at least one existing project and its agent profile with their existing values, or explicitly provision the first pair if the installation has none. For manually configured providers, omit `[provider]` and keep using the reviewed route file; activation is not a provider reconfiguration. Run `setup --manifest … --dry-run` first and review the planned changes. Matching existing items are reused; conflicting items are refused, not overwritten. Use `activate = true` and rerun without `--dry-run` to commit activation. There is no automatic grandfathering, and a dry run or unsuccessful upgrade does not permit task execution or project/profile creation.

## CLI

`impkeeper setup --manifest <file.toml> --db <state> --audit-db <audit> [--dry-run]` and `impkeeper setup status --db <state>`. Both print JSON.

## Interactive start

`impkeeper` without a subcommand on a terminal (standard input and standard error are terminals) reads the setup record at the default data directory: `$XDG_DATA_HOME/impkeeper` when `XDG_DATA_HOME` is an absolute path, else `$HOME/.local/share/impkeeper`. The state database is `service.sqlite` and the audit database `audit.db` there. When the record is missing or partial the command runs the [terminal wizard](#terminal-wizard) on those files, starting at the first missing step; validation, steps and output are the same. When the record is activated it prints the `setup status` JSON and exits 0 without asking. A missing data directory is created (mode 0700, parents included, after the terminal check and before the first question); links above it are resolved before the state and audit files are derived, and the directory must pass the same rule as the parents the wizard validates (owned by the user, not group or world writable, else `invalid_path: db`), checked before the first question. The directory is named on standard error before the wizard starts; nothing else is written before the review is confirmed. Without a terminal the invocation stays an argument error (exit 2) and writes nothing. `data_dir_unavailable` when neither variable names an absolute directory or the directory cannot be created.

## Terminal wizard

Without `--manifest` the same command asks on the terminal: deployment mode, enrollment token file, vault file, passphrase file, agent profile name, project name, root, policy preset and the optional [indexing filters](registry-contracts.md#indexing-filters). File defaults lie beside the state database; relative answers are relative to the working directory, and `~` is not expanded. Standard input and standard error must be terminals (`terminal_required`); standard output carries only the JSON result.

The wizard creates one profile and one project from those values. They form a version 1 manifest in memory with the same validation, steps, record and audit entries. A missing passphrase file is asked for twice with echo off and created (mode 0600, never replaced) only after the confirmation; Ctrl-C or end of input during that entry restores the terminal and is `setup_aborted`. The review is the `--dry-run` result; any answer but `y` is `activation_not_confirmed` and writes nothing. `--dry-run` returns the review without asking for confirmation. Values of recorded steps are taken from the record and registry and not asked again. Limits: SIGTERM, SIGHUP or SIGQUIT during the hidden entry can leave echo off, and a refused value (root, name) is reported only after all questions, which then start over.

## Manifest

```toml
version = 1
deployment_mode = "local"   # or "headless"
activate = true             # the review and activation confirmation

[owner_authentication]
enrollment_token_file = "owner.token"

[vault]
file = "vault.bin"
passphrase_file = "vault.pass"
unlock_mode = "manual"

[[agent_profiles]]
name = "Helper"

[[projects]]
name = "App"
root = "app"
policy_preset = "standard"
agent_profile = "helper"
```

Unknown keys are refused at every level, and at least one agent profile and one project are required. The entries follow the [registry contracts](registry-contracts.md). Relative paths are relative to the manifest. The vault passphrase is given only as a file (mode 0600); a manifest whose text or parsed string values (TOML escapes decoded) contain that passphrase, or the enrollment token of an existing file, is `secret_in_manifest`.

## Provider section

Optional. It seeds one `openai_compatible` primary route so that an activated installation can run a task with `run` or `serve --provider-route`.

```toml
[provider]
base_url = "https://api.example.com/v1"
model = "model-id"
model_version = "1"
account_id = "my-account"
project = "app"                  # slug of a project of this manifest
credential_file = "provider.key" # owner-only file with the API key
consent = true                   # required: allows sending task content there
# ca_certificate_file = "ca.pem" # otherwise the system trust roots
```

The API key is read only from `credential_file`: a regular file of this user with one hard link and no group or other permission bits, holding one line of visible ASCII. A manifest whose text or string values contain the key is `secret_in_manifest`; a key field is an unknown key. `consent` other than `true` is `consent_required`. `base_url`, model and ids follow the route file rules (`invalid_provider: <field>`).

Writes happen at the end of the `projects` step, after the projects exist, each through the path of the operator command and its audit entry (actor `operator-host`; the broker records the grant's `GrantCreated` entry as `owner`):

| Write | Path used | Where |
|---|---|---|
| credential `setup-provider` of `project` | `vault put` | the manifest's vault |
| catalog entry and `enabled` consent | `provider-consent catalog` and `grant` | `<db>.provider-capability.sqlite` |
| grant `setup-provider` (runner `generate`, the base URL's host and port, no expiry) | `broker-grant --add` | `<db>.provider-grants.sqlite` |
| version 1 route file, mode 0600, no failover | written last, never replaced | `<db>.provider-route.json` |

The broker audit database of the route is `--audit-db`. The result names the route file as `provider_route`. Setup makes no provider request, so the key, the endpoint and the model are not verified.

Before the first write, stored values are compared: another credential value, a revoked or declined consent, a grant that differs or is revoked, or a route file that differs or is not an owner-only file of this user is `setup_conflict: provider ...`. Nothing is replaced or restored. The non-secret section values are recorded in the `projects` step, so adding, removing or changing the section after that step is `setup_conflict: projects`, and a recorded section whose stored parts are missing is `setup_invalid: provider`. No project root may reach the credential, CA, route, registry or grant files.

Limits: the terminal wizard does not ask for a provider, so it cannot finish a partial setup whose `projects` step recorded one. An activated installation cannot add the section; use the [seeding commands](../runbooks/live-smoke.md#seed-a-live-provider-route-for-run-and-serve). Changing `base_url` or `project` after an interrupted run wrote the grant is `setup_conflict: provider grant`, and there is no reset command. A registry left half-created by a killed run is refused as `setup_conflict: provider consent` and has to be removed by the operator.

## Privacy and budget sections

Both are optional. The manifest version, record version and SQLite schema are unchanged.

```toml
[privacy]
local_only = true      # default false; refused together with [provider]

[budget]
paid_budget_eur = 0    # only 0
paid_fallback = false  # only false
```

The `projects` step records both values, also when a section is omitted, with `source` `default` or `manifest`; `--dry-run`, the result and `status` show them. A record written before these keys existed counts as the defaults. Adding, removing or changing a section after that step is `setup_conflict: projects`.

| Value | Omitted section | Enforced |
|---|---|---|
| privacy | `data_class` `confidential` (the only class a project can have), `local_only` not set, nothing written: no provider route, consent or grant comes from this section. Content can leave the machine only through a route with explicit consent. | `data_class` is stored and not yet checked against any route. |
| `local_only = true` | not applicable | a project route-scope row per manifest project (`local_only`, policy `local_only`), applied by the chat reply gate and by failover route selection. A request on the configured primary route of `run` and `serve --provider-route` does not read this row. The provider client checks a separate `local_only` of the capability registry (`project_provider_constraints`) on every call, which setup does not write. |
| budget | zero paid budget, paid fallback off, nothing written: paid fallback needs a route file opt-in and setup writes none. | the budget is a recorded value and any other amount is refused (`invalid_budget: paid_budget_eur`). The capability registry's `spending_limit_eur` column (`project_provider_constraints`, a different database) is not enforced and not written by setup. |
| `[budget]` present | not applicable | a project route-scope row per manifest project with `paid_fallback_authorized = false`, which denies a later route file's paid fallback opt-in in `run` and `serve`. A narrower or later explicit owner setting overrides it. |

The rows are written at the end of the `projects` step, each with a `policy_change` `started` and `allowed` entry (target `setup route scope`). A stored project route-scope row that differs is `setup_conflict: route scope <slug>` before the first write; nothing is replaced. A recorded section whose row is missing is `setup_invalid: route scope <slug>`. An activated project's row is changed with the [route-scope routes](product-api-contracts.md#project-route-scope-routes-contract-version-8).

Omitting `[privacy]` does not set `local_only`. This reads Q299's "most restrictive" privacy default as: `confidential` data and no route without explicit consent. A `local_only` default would be stricter, but it would refuse every `[provider]` manifest without a `[privacy]` section.

Without a `[provider]` section the result and `--dry-run` carry `no_route_reason` `no_provider_section` and no `provider_route`; `setup status` does not carry the reason. Setup writes no route file, and `run` and `serve` refuse to start a task when given no route (`invalid run input: provider_route`, `invalid service input: provider_route`).

Limits: the terminal wizard asks for neither section and cannot finish a partial setup whose `projects` step recorded one with `source` `manifest`. A row written by an interrupted run stays when the sections that needed it are then removed before the `projects` step is recorded; it only narrows. The record can then read `local_only: false` while the stored row still restricts, for example after a `local_only` run is replaced by a `[provider]` manifest, where the row denies chat replies through that provider. Rows cover only the manifest's projects: a later `project new` gets none, so neither `local_only` nor the paid fallback denial applies to it. The `local_only` default deviates from a literal reading of Q299 (see above).

## Extension selection

Setup installs and activates no extension. The `projects` step records the Q299 skip default `extensions: {"enabled": [], "source": "default"}`; a record written before this value existed resumes as that default. There is no extension section: an `[extensions]` table, or an extension key in a project or agent profile entry, is an unknown key (`invalid_manifest`) and writes nothing. Selecting extensions stays with WP09.

## Steps

The whole manifest is validated before the first write. The steps then run in this order and each commits on its own:

| Step | Action | Validated by |
|---|---|---|
| `deployment_mode` | records `local` or `headless`; changes no behaviour yet | the two values |
| `owner_authentication` | issues the device enrollment token file, or takes over a valid one | the token file rules of `serve`; an existing file also has no group or other permission bits, belongs to the user and has one hard link |
| `vault` | runs `vault init`, or takes over an existing vault | the passphrase file unlocks it; unlock mode `manual` |
| `agent_profiles` | creates the missing profiles | registry rules; a stored profile with the same slug must match |
| `projects` | creates the missing projects | registry rules; a stored project with the same slug must match |

The unlock mode has no step or command of its own: it is a value of the `vault` step. The passphrase file unlocks a vault only within one process; nothing stays unlocked after `setup`.

Activation follows when all five steps are recorded and `activate = true`. State, audit, token, vault and passphrase files must be distinct files in directories that exist, belong to the user and are not group or world writable; no project root may reach them, the default session store (`<db>.sessions`) or the lock file (`<db>.setup-lock`). Links in these paths are resolved, and every stored project root is checked against them, whether the manifest lists it or not (`invalid_root`).

A run that writes holds an exclusive lock on `<db>.setup-lock` (mode 0600, left in place); a second run is `setup_in_progress`. The manifest is validated once before the lock, so a refused manifest writes nothing, and again under it. Recorded steps are compared before the first side effect. The lock covers runs on one state database only, not `project new`, `profile new`, `vault` or the service.

## Closing doctor run

After activation, `setup` (manifest and wizard) runs [`doctor`](doctor-contracts.md) once with default options (data directory = the state database's parent, no canaries, not strict) and returns its report as `doctor` in the result (Q299). It is read-only. A `fail` check is named on standard error; the exit code stays 0 because the activation is committed. `--dry-run` does not run it. As with `doctor` itself, the separate audit database is not checked.

## Record and resume

The record holds its version, `created_at`, `activated_at` and per completed step its values (paths and slugs, slugs sorted so that manifest order does not matter; never secrets) and `completed_at`. A repeated run validates everything again. A recorded step is fixed: other values are `setup_conflict`, and a recorded token or vault file that is missing or no longer valid is refused, not recreated. An interrupted step leaves whatever it already wrote, which the next run takes over after the same checks. There is no reset or edit command.

An activated installation refuses both the run and `--dry-run` with `already_activated`.

`--dry-run` prints the planned steps, whether a token and a vault would be created and the records still to create, and writes nothing to any record or file content; opening an existing state database in WAL mode may create its `-wal` and `-shm` sidecar files.

`status` returns `{state, missing_steps, record}` with `state` `not_started`, `partial` or `activated`. It reads the state database only and does not check files.

## Audit

Every step not yet recorded, and the activation, has a `policy_change` entry `started` before its write and `allowed` after it (actor `operator-host`). Profile, project and vault creation also write their own entries. Without the `started` entry the step does not run; a failed `allowed` append prints a warning and lists the target in `audit_incomplete`.

## Errors

`already_activated`, `unsupported_manifest_version`, `invalid_manifest: line <n>` (the value is not quoted), `invalid_deployment_mode`, `unsupported_unlock_mode`, `activation_not_confirmed`, `missing_step: <step>`, `setup_in_progress`, `invalid_path: <field>`, `secret_in_manifest`, `setup_conflict: <step or record>`, `setup_invalid: <step>`, `consent_required`, `invalid_provider: <field>`, `invalid_privacy: local_only`, `invalid_budget: <field>`, `data_dir_unavailable` and the registry errors.

## Product API setup writes

Accepted for beta S5 with fixture evidence ([ADR 0194](../adr/0194-wp01-setup-write-routes.md)); product API contract version 26. Only the write-capable `serve` (`--api-write`) serves them: owner session with CSRF token and allowed origin. Without the role the answer is `403 owner_required`, on a read-only service `403 route_not_allowed`. A query (`400 invalid_query`) or an unknown body key (`400 invalid_body`) is refused.

| Route | Body keys | `200` response keys |
|---|---|---|
| `POST /api/v1/setup/review` | `manifest` | `contract_version`, `revision`, `review` |
| `POST /api/v1/setup/steps/{step}` | `expected_revision`, `manifest` | `contract_version`, `revision`, `phase`, `done_steps`, `missing_steps`, `audit_incomplete` |
| `POST /api/v1/setup/activate` | `expected_revision`, `manifest` | as the step write |

`manifest` is the [manifest](#manifest) as a JSON object, with the same keys and rules, `activate = true` included. Relative paths are relative to the state database's directory. The request body limit of the service (64 KiB) applies. `review` is the `--dry-run` result and writes nothing.

`revision` is the number of recorded steps (0 to 5), so it is also the length of `done_steps` of `GET /api/v1/setup`. A write checks, under the setup lock and in this order: not activated (`already_activated`), `expected_revision` equal to `revision` (`version_conflict`), the manifest as the CLI validates it, then `{step}` equal to the first missing step (`step_out_of_order`). Activation with a missing step is `missing_step: <step>`; a draft without agent profiles or projects is `missing_step: <step>` on review and on every step write too. `credential_file`, `passphrase_file` and `enrollment_token_file` may not name one of the service's own files, compared with links resolved (`invalid_path: <field>`). So a service started with the setup-issued `owner.token` as its enrollment token file, or with a `--provider-route` whose passphrase file the draft names, refuses to resume that setup over the API; pair the service with a separate token file or use the CLI. A step write never activates. CLI and API resume each other's record. A draft that the service redactor would change (for example one holding the service's enrollment token) is `invalid_body`.

Refusals are `{"error": <label>}` with the CLI's [labels](#errors), without the manifest line number. `409`: `already_activated`, `version_conflict`, `step_out_of_order`, `setup_in_progress`, `setup_conflict: ...`, `setup_invalid: ...`, `missing_step: ...`, `already_exists`, `unknown_agent_profile`, `project_has_state`. `400`: `invalid_body` and the other validation labels. `503 source_unavailable`: everything else, including a response the redactor would change.

Each review and write has a `policy_change` entry `started` before it and `allowed` after it with the device as actor, the route as target and only the step (`review`, the step name or `activation`) and expected revision (null for a review) as detail, besides the [step entries](#audit). Without the `started` entry nothing is read or written; a failed later entry sets `audit_incomplete` on a write and answers `503 source_unavailable` on a review. Refusals are `blocked_action` entries. The activation runs no closing `doctor`; a client reads [`GET /api/v1/doctor`](product-api-contracts.md#get-apiv1doctor-contract-version-28).

## Open

Starting the wizard from `serve` or the UI (Q297); activation enforcement for chat replies (see [activation enforcement](#activation-enforcement)); unlock modes other than `manual` (the vault has an `unattended` mode value but `vault init` cannot create it); subscription and failover routes, provider wizard prompts, a non-zero paid budget and spending enforcement, selectable data classes, applying the route-scope `local_only` row to the primary route, wizard prompts for privacy and budget, and extension, migration and first-task steps (Q299, Q301); `doctor` reports `setup.incomplete` as [`doctor.setup`](doctor-contracts.md).

## Proven by

Local fixtures only: `crates/impkeeper-cli/tests/setup_cli.rs` (including the privacy and budget sections: `omitted_privacy_and_budget_record_the_safe_defaults_and_leave_no_route`, `privacy_and_budget_sections_are_recorded_bound_resumed_and_fixed`, `a_budget_with_a_provider_writes_a_standard_row_and_local_only_false_writes_none`, `a_record_without_privacy_and_budget_resumes_as_the_defaults` and `invalid_privacy_and_budget_values_write_nothing`), `setup_wizard.rs` and `setup_interactive.rs` (pseudo-terminal) and `setup_activation.rs`; the provider section in `operator_seeding.rs` (loopback TLS provider); the [product API writes](#product-api-setup-writes) in `crates/impkeeper-cli/tests/setup_api.rs`; `product_api_registry_is_refused_until_setup_is_activated` in `crates/impkeeper-security/src/remote.rs`.
