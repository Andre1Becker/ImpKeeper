# ADR 0065 — WP09 extension manifest, install-disabled registry and scoped lazy activation

- Status: recorded 2026-12-19; local fixture evidence recorded in the [WP09 brief](../packages/WP09-extension-manager.md), remote CI and owner review pending
- Decision scope: WP09 scope item 1, extension contract 1, orchestrator contract 30, SQLite schema 26 via migration `0026_extensions.sql`; no new event type, no new third-party dependency
- Related: [extension contracts](../contracts/extension-contracts.md), [orchestrator contracts](../contracts/orchestrator-contracts.md), [foundation contracts](../contracts/foundation-contracts.md), [WP09 brief](../packages/WP09-extension-manager.md), [ADR 0007](0007-extension-lifecycle.md), [ADR 0011](0011-runtime-dependency-budget.md), [ADR 0058](0058-wp08-telemetry-boundary.md), [Round 8 decisions](../round-8-decisions.md)

## Context

ADR 0007 separates extension installation, activation and execution, and Round 8 (Q116–Q135) requires manifests, scoped availability, lazy loading, revocation and no implied grants. Before this slice SynapBench had no extension model: no manifest, no package identity, no permission vocabulary and no place to record that a skill is installed but not active. The first slice must prove the separation without running any extension code, without a YAML dependency and without touching tasks, authority or spend.

## Decision

- A new pure crate `synapbench-extensions` (serde, serde_json, thiserror, sha2, hex only) holds the strict manifest model with an exact 18-key set, fixed validation order and `extension_*` labels, the fifteen extension types, semantic versions, the nine-kind permission vocabulary, the package snapshot with a deterministic integrity digest and an order-independent permission-set digest, an in-house strict `SKILL.md` frontmatter subset parser, the scope model with narrower-cannot-weaken resolution, the lazy catalog filter and the exposure projection. Packages arrive as in-memory snapshots; a source gate test asserts the new modules contain no process, network or file-read surface.
- Migration `0026_extensions.sql` adds five STRICT tables with no backfill: installs (global rows carry an empty project key enforced by CHECK, unique per scope, id and version), file inventories (metadata only), project-bound permission reviews, activations keyed by project, install and scope, and an append-only audit with an UPDATE-rejecting trigger. `synapbench-storage::extensions` is schema-gated with an exact column check per table plus a trigger check, redacts fail-closed on identity and token fields and stores redacted free text, runs every state change and its audit row in one immediate transaction and keys every query by the calling project.
- Install records `installed_disabled` and grants nothing; review binds a project, an install and the exact permission-set digest to an approval reference; activation additionally needs the approval reference, a matching review, the declarative `skill` type and an unrestricted scope. The 14 other types install and are refused activation with `extension_executable_unsupported`. A global install is visible as metadata but active only where a project reviews and activates it.
- Activation states are `active`, `deactivated` and `revoked` (the brief named active/revoked): a revoked scope is the explicit restriction that denies the extension for itself and every narrower scope, a deactivated scope merely withdraws its own activation. Resolution is deny-wins over the applicable scopes of the request context. The install state `disabled` is reserved and refused everywhere; this slice never writes it.
- The lazy catalog returns metadata and estimated token overhead (one token per four bytes) only. The instruction loader returns the markdown after the frontmatter only for an active in-scope activation and audits the load without the body. The exposure projection lists only active, relevant skills with their declared tool names (names only). `delete_project_extensions` removes one project's rows, including audit rows, and leaves global installs and other projects untouched.
- Core constants: `EXTENSION_CONTRACT_VERSION = 1`, `ORCHESTRATOR_CONTRACT_VERSION = 30`, `DB_SCHEMA_VERSION = 26`. The synthetic fixtures in `fixtures/extensions/`, the `extension-registry` CLI scenario (registered in CI, 35 orchestrator scenarios) and the integration tests exercise the acceptance rows of the brief; legacy upgrade assertions move to schema 26.

## Consequences

- Skills can be recorded, reviewed, activated per scope, loaded lazily and revoked, and the core runs unchanged with empty extension tables, all with deterministic fixture evidence and fixed failure labels.
- Permission requests cannot grant anything: an unknown kind is rejected, a review is bound to the exact digest and an activation needs its own approval reference. Approval references are opaque tokens whose shape is validated; verifying them against the WP02 approval store is carried forward.
- Fixture-only limitation: no lockfile, pin, update, rollback or blocked-version handling (scope item 2), no executable worker, MCP integration or credential brokering (item 3), no hooks, templates or workflows (item 4), no compatibility assessment, provenance, registry or WP10 telemetry contract (item 5), no UI. The brief's full package closure, Gate exits and live evidence stay open.

## Alternatives rejected

- A YAML crate for `SKILL.md`: ADR 0011 keeps the runtime dependency budget closed; the strict in-house subset rejects every construct that could hide a second meaning.
- A single `enabled` flag on the install row: it would merge installation with activation and could not express per-project or per-scope availability or restrictions.
- Treating a revoked narrower row as removable by later activation: a restriction that a narrower scope could lift would let a skill re-enable itself.
- Storing script and asset bytes in the registry: the inventory (path, size, hash, kind) is enough to prove integrity, and storing content would create a path from installation to execution.
- Letting global installs imply availability in every project: Q126 forbids it, so each project reviews and activates a global install itself.
