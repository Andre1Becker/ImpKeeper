# ADR 0202 — Scoped retrieval with activation-gated extension content

- Status: accepted 2026-12-30 for beta D2 (WP08/WP09); implementation `25713d5`, CI run [52650648024](https://github.com/Andre1Becker/ImpKeeper/actions/runs/52650648024) green on all four jobs and fixture evidence in [records-03](../packages/evidence/WP08/records-03.md#slice--scoped-retrieval-with-extension-activation-beta-d2); knowledge contract 7, orchestrator contract 53, schema 50 unchanged (no migration)
- Decision scope: WP08 beta D2; knowledge contract 7, orchestrator contract 53, extension contract 6 unchanged; no event type, no new crate, no UI.

## Context

WP08 scoped retrieval (`search_project_knowledge*`) resolves the project scope before scoring and quarantines misplaced project data; WP09 activation (`load_extension_instructions`) resolves `revoked > active` scope rules and refuses banned, disabled, advisory-revoked or inactive installs with `extension_not_active`. Both exist separately, but no request-path caller composes them: the only callers of `load_extension_instructions` are the operator CLI command, fixture scenarios and tests. Nothing proves that extension instruction content is loaded only after the retrieval scope checks for the same project and scope, and nothing tests quarantine, index rebuild, revoked scopes and cross-project canaries together before external content is handed to a caller.

## Decision

- **One composed read call.** `Database::search_project_knowledge_with_activated_extension(request, changed_paths, context, key, actor, clock, redactor)` on `impkeeper-storage` with a thin `Orchestrator` wrapper returns `{ retrieval: SearchResponse, extension: Option<ExtensionInstructions>, withheld_reason: Option<&'static str> }`. It is a knowledge-contract API over existing extension load semantics; the extension contract and its resolution rules stay version 6.
- **Fixed order.** The knowledge scope checks and scope-before-search retrieval run first (schema, project identity, opt-out, quarantine/skip counts). Then the extension context, key and actor are validated, the context project and task must equal the search scope's project and task (`extension_scope_invalid` otherwise), and the install is checked visible to the calling project (own project or global; a foreign project key fails `extension_not_found`) before any body is read. Activation then resolves for the context with `revoked > active` and fail-closed redaction.
- **Withheld instead of error on activation state.** An inactive, deactivated, revoked-scope, disabled, non-activatable or advisory-revoked extension returns the retrieval response with `extension = None` and `withheld_reason = Some("extension_not_active")`, writes no instruction body and keeps the existing refusal audit row. Schema, identity, scope-agreement and redaction refusals return an error label and no partial content.
- **No new durable shape.** No migration, no schema bump, no new event type, no UI or product API; extension instruction bodies stay only in the existing install rows, and the knowledge index never indexes them.

## Consequences

- A trusted host can assemble project retrieval and extension content through one call that preserves project isolation and activation revocation wins.
- The cross-package boundary is explicit in the project knowledge and orchestrator contracts; extension contract version 6 remains valid because load semantics are unchanged.
- D3's pinned third-party extension exercise, WP08/WP09 closure, live evidence, UI/product API, WP15 review and Gate D remain open.
