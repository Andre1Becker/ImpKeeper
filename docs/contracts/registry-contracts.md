# ImpKeeper project and agent profile registry contracts (WP18)

| Field | Value |
|---|---|
| Manifest version | 1 |
| SQLite schema | 42 (`migrations/0042_project_registry.sql`) |
| Product API | contract 19 |
| Owner | [WP18](../packages/WP18-conversations.md), slice 1 |
| Decision | [ADR 0185](../adr/0185-wp18-project-registry.md) |

## Scope

Records of projects and agent profiles, their CLI and their product API routes. A record grants no authority: preset, autonomy level, data class, instructions and preferred model are stored for later slices. Only [conversations](conversation-contracts.md) read the preset, instructions and preferred model; nothing else enforces or reads them yet. There is no edit, delete, override or template. [First-run setup](setup-contracts.md) creates records through the same code.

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

`custom` is refused for both presets and levels because it has no definition yet. Both records carry `created_at`.

Slugs compare case-insensitively (ASCII) for projects and profiles; a project stores its profile's spelling.

### Root limits

After canonicalization a root is `invalid_root`, and no directory is created, when it is `/`, the home directory of the creating process or a directory above it, equals, contains or lies inside a protected file, or equals, contains or lies inside another project's root. Protected files are the state database and its default session store (`<db>.sessions`), the CLI's `--audit-db`, and on the service the audit database, session and enrollment stores and files, TLS files, socket, stop file, provider route file, vault, vault passphrase file, grant store, broker audit and capability databases and CA file. The CLI and the service also protect the enrollment token, vault and vault passphrase files recorded by [`setup`](setup-contracts.md) in the state database. Neither is told of vault files that setup did not record, and the CLI is not told of a non-default session store, so keep those outside project roots. The check runs at creation only.

### Stored state

`tasks.project_id` has no foreign key, so existing ids stay valid. A new project whose id already has rows in any state database table with a `project_id` column is `project_has_state` unless `adopt` is true; the audit entries then carry `adopted: true`. Rows under the same id in another letter case are refused even with `adopt`. State outside the state database (audit, vault, grants) is not checked.

### Secret screen

Name, slug, instructions and preferred model are refused as `secret_in_record` when they hold a private key block, a JSON web token, or a token starting `sk-`, `ghp_`, `gho_`, `ghu_`, `ghs_`, `ghr_`, `github_pat_`, `glpat-`, `xoxb-`, `xoxp-`, `AKIA` or `AIza` at that provider's usual length. Not detected: passwords, any other key format, encoded or split values. The API also refuses (`invalid_body`) drafts containing a secret registered with the service's redactor; the CLI has no registered secrets.

## CLI

`impkeeper project|profile new --db <state> --audit-db <audit> [--dry-run]` with either field flags (`--name --slug --root --policy-preset --agent-profile --adopt`; `--name --slug --instructions --preferred-model --autonomy-level`) or `--manifest <file.toml>`. `impkeeper project|profile list --db <state>` prints JSON with at most 1000 records and `truncated`. A flag `root` is relative to the current directory, a manifest `root` to the manifest.

Without `--manifest` and any field flag, `new` asks on the terminal (standard input and error, otherwise `terminal_required`); with some field flags a missing required one is `missing_option: <flag>`. `profile new` creates a profile or copies instructions, preferred model and autonomy level of a stored one into a new name. `project new` asks name, root and policy preset, then selects, copies or newly creates its agent profile. All records are validated and shown before the confirmation; `n` or an empty answer is `not_confirmed` and writes nothing (another answer is asked again), and `--dry-run` returns them without asking. End of input is `setup_aborted`. A refused value is reported only after the questions. A new profile stays when the project creation after it fails.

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
- Errors: `invalid_body`, `invalid_name`, `invalid_slug`, `invalid_root`, `invalid_policy_preset`, `invalid_autonomy_level`, `invalid_instructions`, `invalid_preferred_model`, `secret_in_record`, `invalid_query` (`400`), `unknown_agent_profile`, `already_exists`, `project_has_state`, `setup.incomplete` (`409`, [before setup activation](setup-contracts.md#activation-enforcement)), `owner_required` (`403`), `source_unavailable` (`503`). A draft the redactor would change is `invalid_body`. A response redacts affected values per record.
- Creation is audited as for the CLI, with the device id as actor. A refused draft has a `blocked_action` entry only.

Creating a project grants no session any project: the routes under `/api/v1/projects/{project}/…` still answer only for the service's configured `allowed_projects`.

## Proven by

Local fixtures only: `crates/impkeeper-storage/tests/registry.rs`, `crates/impkeeper-cli/tests/registry_cli.rs`, `product_api_registry_is_owner_only_audited_and_validated` in `crates/impkeeper-security/src/remote.rs`, `ui/apps/web/tests/live-registry.test.tsx`.
