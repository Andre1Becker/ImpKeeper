# ImpKeeper project and agent profile registry contracts (WP18)

| Field | Value |
|---|---|
| Manifest version | 1 |
| SQLite schema | 42 (`migrations/0042_project_registry.sql`) |
| Product API | contract 19 |
| Owner | [WP18](../packages/WP18-conversations.md), slice 1 |
| Decision | [ADR 0185](../adr/0185-wp18-project-registry.md) |

## Scope

Records of projects and agent profiles, their CLI and their product API routes. A record grants no authority: preset, autonomy level, data class, instructions and preferred model are stored for later slices and nothing enforces or reads them yet. There is no edit, delete, override, template or setup record.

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
| `root` (input), `root` (record) | absolute existing directory, or a missing one whose parent exists (created); stored canonical |
| `policy_preset` | required: `local_only`, `approved_providers`, `standard`, `restricted` (Q34) |
| `data_class` | `confidential` (Q278); not selectable |
| `agent_profile` | required slug of an existing agent profile; a profile may serve several projects |

`custom` is refused for both presets and levels because it has no definition yet. Both records carry `created_at`.

`tasks.project_id` has no foreign key: a project id used by tasks before stays valid, and creating a project with that slug adopts it.

## CLI

`impkeeper project|profile new --db <state> --audit-db <audit> [--dry-run]` with either field flags (`--name --slug --root --policy-preset --agent-profile`; `--name --slug --instructions --preferred-model --autonomy-level`) or `--manifest <file.toml>`. `impkeeper project|profile list --db <state>` prints JSON. A flag `root` is relative to the current directory, a manifest `root` to the manifest.

Manifest (`setup` will reuse these sections):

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

Every created record has two `policy_change` audit entries with actor `operator-host`: `started` before the write and `allowed` after it. Without an audit row nothing is written.

## Product API

`GET` and `POST /api/v1/projects` and `/api/v1/agent-profiles`, on durable product servers under the existing session, CSRF and origin checks. All four require the owner role (records carry local paths and instructions). A `product_read_only` instance serves the two `GET` routes.

- `GET` returns `{contract_version, projects|agent_profiles, truncated}`, at most 200 records by slug.
- `POST` takes the draft as JSON with the manifest field names and returns `201 {contract_version, project|agent_profile}`. A `root` is a path on the service host.
- Errors: `invalid_body`, `invalid_name`, `invalid_slug`, `invalid_root`, `invalid_policy_preset`, `invalid_autonomy_level`, `invalid_instructions`, `invalid_preferred_model`, `invalid_query` (`400`), `unknown_agent_profile`, `already_exists` (`409`), `owner_required` (`403`), `source_unavailable` (`503`). A draft the redactor would change is `invalid_body`.
- Creation is audited as `policy_change` with the device id, `started` then `allowed`.

Creating a project grants no session any project: the routes under `/api/v1/projects/{project}/…` still answer only for the service's configured `allowed_projects`.

## Proven by

Local fixtures only: `crates/impkeeper-storage/tests/registry.rs`, `crates/impkeeper-cli/tests/registry_cli.rs`, `product_api_registry_is_owner_only_audited_and_validated` in `crates/impkeeper-security/src/remote.rs`, `ui/apps/web/tests/live-registry.test.tsx`.
