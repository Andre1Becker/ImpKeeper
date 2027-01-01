# ImpKeeper project and agent profile registry contracts (WP18)

| Field | Value |
|---|---|
| Manifest version | 1 |
| SQLite schema | 51 (`migrations/0042_project_registry.sql`, `0047_project_indexing.sql`, `0048_autonomy_overrides.sql`, `0050_knowledge_experience.sql`, `0051_telemetry_retention_schedule.sql`) |
| Product API | contract 35 |
| Owner | [WP18](../packages/WP18-conversations.md), slice 1 |
| Decision | [ADR 0185](../adr/0185-wp18-project-registry.md) |

## Scope

Records of projects and agent profiles, their CLI and their product API routes. A record grants no authority by itself: preset, data class, instructions and preferred model are stored for later slices, and the autonomy level counts only through the [effective level](#autonomy-overrides). Only [conversations](conversation-contracts.md) read the preset, instructions and preferred model; nothing else enforces or reads them yet. There is no edit, delete or template; the only override is the [autonomy override](#autonomy-overrides). [First-run setup](setup-contracts.md) creates records through the same code.

## Records

| Agent profile field | Rule |
|---|---|
| `name` | required, trimmed, 1–80 characters, no control characters |
| `slug` | 1–64 of ASCII letters, digits, `-`, `_`; derived from the name (lower case, other runs become `-`) when absent; unique |
| `instructions` | persona and instructions, at most 8000 characters; newline and tab are the only control characters; default empty |
| `preferred_model` | optional, 1–128 characters; absent means default routing |
| `autonomy_level` | `observer`, `assistant`, `developer`, `operator`, `autonomous` (Q45); default `autonomous` (Q308) |

| Project field | Rule |
|---|---|
| `name`, `slug` | as above; the slug is the project id used by tasks |
| `root` (input), `root` (record) | absolute existing directory, or a missing one whose parent exists (created); stored canonical; see Root limits |
| `adopt` (input) | boolean, default `false`; see Stored state |
| `policy_preset` | required: `local_only`, `approved_providers`, `standard`, `restricted` (Q34) |
| `data_class` | `confidential` (Q278); not selectable |
| `agent_profile` | required slug of an existing agent profile; a profile may serve several projects |
| `indexing` | optional; see Indexing filters |

`custom` is refused for both presets and levels because it has no definition yet. Both records carry `created_at`.

Slugs compare case-insensitively (ASCII) for projects and profiles; a project stores its profile's spelling.

### Profile inheritance

A project stores the slug of its agent profile and no override of a profile value. `instructions`, `preferred_model` and `autonomy_level` are inherited by reference: they are read from the profile when used, not copied into the project. The chat service reads instructions and preferred model; [file changes](orchestrator-contracts.md#reversible-file-changes) and the [task-bound shell dispatch](orchestrator-contracts.md#task-bound-tool-dispatch) read the autonomy level. `policy_preset` and `data_class` belong to the project. The other Q296 profile defaults (routing mode, effort, budgets, workspace preset, enabled extensions) are not stored yet. Copying a profile (terminal only) copies the three fields into a new independent record.

### Indexing filters

Knowledge indexing is opt-in (Q304). A project without `indexing` has not opted in. `indexing` is `{include, exclude}`: two lists of at most 32 glob patterns each, both optional, default empty. A pattern is 1–256 characters without control characters, surrounding whitespace or backslash, is relative (no leading `/`, no `..` segment, no `://`) and is stored as written; otherwise `invalid_indexing`, or `secret_in_record` by the secret screen below. An empty `include` is still an opt-in (`{}`, or `y` with two empty answers): no include pattern narrows the project, so it means every file that `exclude` and the default exclusions leave. The terminal splits each answer at commas, so a pattern containing a comma, such as `src/{a,b}/**`, needs a manifest. In a manifest:

```toml
[projects.indexing]
include = ["src/**"]
exclude = ["**/*.snap"]
```

The values are **stored only**. No production path indexes a project yet, so nothing reads or enforces them; the [project index](project-knowledge-contracts.md#project-source-index-and-default-exclusions) takes path prefixes from its caller and applies its default exclusions regardless.

### Root limits

A root names a local directory. Before it is joined to a base directory, a value is `invalid_root` when, after leading whitespace, it starts with two slashes or backslashes (network and UNC forms) or has a `:` before its first `/` (`scheme://…`, `host:path`, `user@host:path`). Write a relative directory whose first segment contains `:` as `./name:x`. A network filesystem mounted at a local path is not detected.

After canonicalization a root is `invalid_root`, and no directory is created, when it is `/`, the home directory of the creating process or a directory above it, equals, contains or lies inside a protected file, or equals, contains or lies inside another project's root. Protected files are the state database and its default session store (`<db>.sessions`), the CLI's `--audit-db`, and on the service the audit database, session and enrollment stores and files, TLS files, socket, stop file, provider route file, vault, vault passphrase file, grant store, broker audit and capability databases and CA file. The CLI and the service also protect the enrollment token, vault and vault passphrase files recorded by [`setup`](setup-contracts.md) in the state database. Neither is told of vault files that setup did not record, and the CLI is not told of a non-default session store, so keep those outside project roots. The check runs at creation only.

### Stored state

`tasks.project_id` has no foreign key, so existing ids stay valid. A new project whose id already has rows in any state database table with a `project_id` column is `project_has_state` unless `adopt` is true; the audit entries then carry `adopted: true`. Rows under the same id in another letter case are refused even with `adopt`. State outside the state database (audit, vault, grants) is not checked.

### Secret screen

Name, slug, instructions, preferred model and indexing patterns are refused as `secret_in_record` when they hold a private key block, a JSON web token, or a token starting `sk-`, `ghp_`, `gho_`, `ghu_`, `ghs_`, `ghr_`, `github_pat_`, `glpat-`, `xoxb-`, `xoxp-`, `AKIA` or `AIza` at that provider's usual length. Not detected: passwords, any other key format, encoded or split values. The API also refuses (`invalid_body`) drafts containing a secret registered with the service's redactor; the CLI has no registered secrets.

## Autonomy overrides

The effective level of a project id is the first of: the project's override; the override of its agent profile; the profile's `autonomy_level`; `autonomous` when the id has no project record ([ADR 0193](../adr/0193-wp01-effective-autonomy.md)). File changes and the task-bound shell dispatch (`Orchestrator::run_task_shell`, [ADR 0223](../adr/0223-wp01-task-dispatch-effective-autonomy.md)) resolve it at each call and take no profile from the caller. Ids compare case-insensitively (ASCII), like slugs. A state that cannot be read, a winning level outside the five (a losing tier is not validated) or a project without its profile is an error, never a default. An override is stored in `autonomy_overrides` until it is cleared; it does not change the profile record, so record lists, the product API and setup still show the creation level.

`impkeeper autonomy show --db <state> (--project|--profile <slug>)` prints the stored override and, for a project, the effective level and its source (`project_override`, `profile_override`, `profile`); for a profile it prints only `scope`, `slug` and `override`. `autonomy set … --level <level> --audit-db <audit>` and `autonomy clear … --audit-db <audit>` print the previous and new value and write nothing without `--confirm`. With it they write a `policy_change` entry (actor `operator-host`, target `autonomy set` or `autonomy clear`) `started` before and `allowed` after the write, each with `scope`, `slug`, `previous` (override or null) and `level` (null for clear); without the `started` entry nothing is written; a write refused after `started` adds a `failed` entry (best effort), and a failed `allowed` entry is reported as `audit_incomplete`. The write refuses `autonomy_conflict` when the override changed since it was read. Refusals: `invalid_autonomy_level`, `unknown_project`, `unknown_agent_profile`, `autonomy_unavailable`. Open limit: `show` and a plan without `--confirm` only read, so on a database older than schema 48 they refuse `autonomy_unavailable`, while `set` or `clear` with `--confirm` migrates it first. Only a registered project or profile can have an override. The project scope is bound live under product API contract 34: `GET`/`POST /api/v1/projects/{project}/autonomy` (owner-only, project-scoped under `allowed_projects`, exact-key wrappers, `expected_version` = the last-read `override` value refused `409 autonomy_conflict` with zero side effect, authoritative read-back after a change, metadata-only `policy_change` audit rows; see [product API contracts](product-api-contracts.md#project-autonomy-override-management-routes-contract-version-34) and [ADR 0220](../adr/0220-wp13-project-autonomy-route.md)); profile-scope overrides stay on the `impkeeper autonomy --profile` operator command and `--confirm` there is a host confirmation, not the Q50 owner-session proof.

**An override takes effect for file changes and the task-bound shell dispatch, and has no production effect under `run`, `serve` or chat yet.** The library file-change calls (`apply_file_change`, `preview_file_change`, `revert_file_change`), the headless `impkeeper file-change` CLI caller and `Orchestrator::run_task_shell` consult the level. `run_task_shell` is reachable through the headless `impkeeper task-dispatch shell` CLI production caller (beta B3 continued, orchestrator contract 57); there is no runner tool-loop, product API or UI caller. Report reads, chat replies and the other dispatchers are unaffected, so the `effective` level that `show` prints is not enforced on any of them.

No level changes the invariants of Q310. Proven at `autonomous` by override: another project's task, a project-policy denial, the emergency stop, a secret and an over-budget impact admission still refuse file changes, and isolation, the emergency stop and an over-budget impact admission still refuse the task-bound shell dispatch (`crates/impkeeper-cli/tests/task_dispatch.rs`, with a completed positive control at that override). The dispatch-level proof does not cover secret/redaction: that refusal at an `autonomous` override is inherited from the file-change proof (`crates/impkeeper-orchestrator/tests/reversible_file_changes.rs`); the dispatch passes the caller's redactor to `run_shell_gated` unchanged. Missing isolation and an exhausted budget are denied by policy unit tests at the `Autonomous` profile, not through an override. Provider spend gates take no autonomy input; that rests on code structure, and no override test covers it.

## CLI

`impkeeper project|profile new --db <state> --audit-db <audit> [--dry-run]` with either field flags (`--name --slug --root --policy-preset --agent-profile --adopt`; `--name --slug --instructions --preferred-model --autonomy-level`) or `--manifest <file.toml>`. `impkeeper project|profile list --db <state>` prints JSON with at most 1000 records and `truncated`. A flag `root` is relative to the current directory, a manifest `root` to the manifest.

Without `--manifest` and any field flag, `new` asks on the terminal (standard input and error, otherwise `terminal_required`); with some field flags a missing required one is `missing_option: <flag>`. `profile new` creates a profile or copies instructions, preferred model and autonomy level of a stored one into a new name. `project new` asks name, root and policy preset, then selects, copies or newly creates its agent profile, then whether to index project knowledge (default no) and, if so, comma-separated include and exclude patterns. All records are validated and shown before the confirmation; `n` or an empty answer is `not_confirmed` and writes nothing (another answer is asked again), and `--dry-run` returns them without asking. End of input is `setup_aborted`. A refused value is reported only after the questions, except that `project new` refuses a remote-form root right after the root question (the setup wizard reports it after its questions). A new profile stays when the project creation after it fails.

Manifest ([`setup`](setup-contracts.md) reuses these sections):

```toml
version = 1

[[agent_profiles]]
name = "Helper"

[[projects]]
name = "App"
root = "app"
policy_preset = "standard"
agent_profile = "helper"
```

`project new` accepts only `[[projects]]`, `profile new` only `[[agent_profiles]]`; unknown keys are refused. All entries are validated before the first write; a later failure (for example a directory that cannot be created) keeps the earlier entries. `--dry-run` prints the resolved records and writes nothing.

Creation writes a `policy_change` entry `started` (actor `operator-host`) before the write and `allowed` after it, both with the resolved slug and, for projects, root, preset, profile and `adopted` (autonomy level for profiles). Without the `started` row nothing is written. If only the `allowed` append fails, the record stays, a warning is printed and the output lists it in `audit_incomplete`.

## Product API

`GET` and `POST /api/v1/projects` and `/api/v1/agent-profiles`, on durable product servers under the existing session, CSRF and origin checks. All four require the owner role (records carry local paths and instructions). A `product_read_only` instance serves the two `GET` routes.

- `GET` returns `{contract_version, projects|agent_profiles, truncated}`, at most 200 records by slug.
- `POST` takes the draft as JSON with the manifest field names and returns `201 {contract_version, project|agent_profile, audit_recorded}`; `audit_recorded: false` means the record exists but its `allowed` entry failed. A `root` is a path on the service host.
- Errors: `invalid_body`, `invalid_name`, `invalid_slug`, `invalid_root`, `invalid_indexing`, `invalid_policy_preset`, `invalid_autonomy_level`, `invalid_instructions`, `invalid_preferred_model`, `secret_in_record`, `invalid_query` (`400`), `unknown_agent_profile`, `already_exists`, `project_has_state`, `setup.incomplete` (`409`, [before setup activation](setup-contracts.md#activation-enforcement)), `owner_required` (`403`), `source_unavailable` (`503`). A draft the redactor would change is `invalid_body`. A response redacts affected values per record.
- Creation is audited as for the CLI, with the device id as actor. A refused draft has a `blocked_action` entry only.

Creating a project grants no session any project: the routes under `/api/v1/projects/{project}/…` still answer only for the service's configured `allowed_projects`.

### Autonomy override management routes (product API contract 34)

`GET` and `POST /api/v1/projects/{project}/autonomy` (owner-only, project-scoped under the session `allowed_projects`, durable product servers only) read and change the project-scope autonomy override through `Database::autonomy_override`, `Database::effective_autonomy` and `Database::set_autonomy_override`; the accepted autonomy rules above stay unchanged. The exact shapes, the `expected_version` stale-write token (`409 autonomy_conflict` with zero side effect), the `404 not_found` for an unregistered project, the authoritative read-back after a change and the metadata-only `policy_change` audit rows are specified in the [product API contracts](product-api-contracts.md#project-autonomy-override-management-routes-contract-version-34). Profile-scope overrides and the profile route stay CLI-only.

## Proven by

Local fixtures only: `crates/impkeeper-storage/tests/registry.rs`, `crates/impkeeper-cli/tests/registry_cli.rs`, `registry_wizard.rs`, `setup_cli.rs` and `setup_wizard.rs` in the same directory, `product_api_registry_is_owner_only_audited_and_validated` and `product_api_project_autonomy_is_owner_scoped_stale_refused_and_redacted` in `crates/impkeeper-security/src/remote.rs`, `shell_dispatch_resolves_the_effective_autonomy_and_cannot_be_widened`, `unreadable_or_unknown_autonomy_refuses_the_shell_dispatch` and `an_autonomous_override_keeps_isolation_emergency_and_budget_refusals` in `crates/impkeeper-cli/tests/task_dispatch.rs`, `ui/apps/web/tests/live-registry.test.tsx` and `ui/apps/web/tests/live-autonomy.test.tsx`.
