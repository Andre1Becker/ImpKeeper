# ADR 0219 — Accepted ETA read model behind an owner-only product API read route served verbatim with a live inspector panel

- Status: accepted partial (standing owner approval for beta U5; fixture/loopback evidence; implementation `04b68ad5`, CI run 53067346389; beta U5 stays partial)
- Decision scope: WP13/WP12/WP05 beta U5; product API contract 33, interface contract 68; ETA contract 2 and no schema change

## Context

WP05 ETA contract version 2 accepted a complete read side (`crates/impkeeper-storage/src/eta.rs`): the typed fourteen-key `EtaValue` (`project_id`, `task_id`, `scope`, `scope_ref`, `source`, `computed_at`, `estimated_at`, `rounded_estimated_at`, `remaining_seconds`, `earliest_at`, `latest_at`, `coarse_stage`, `agent_hint`, `sample_size`), the project/task-scoped readers `task_eta`, `attempt_eta`, `slot_eta` and `list_eta_history` (at most `MAX_ETA_HISTORY = 64` rows oldest first), the synthesized `unknown` row for a task without a stored value (`computed_at = 0`, null clock fields, never `0`), and orchestrator wrappers. The WP12 presentation consumes recorded `eta_updated` events fail-closed (`ui/packages/design-system/src/eta.ts`, `components/Eta.tsx`) and renders inside the fixture shell only. The ETA contract carries versioned product API surfaces forward (`docs/contracts/eta-contracts.md#carried-forward`), the product API dispatch and `ProductDataSource` trait expose no ETA reader, and the live workspace mounts no ETA panel.

## Decision

- Product API contract 33 adds a read-only task route `GET /api/v1/projects/{project}/tasks/{task}/eta`, listed in the read-path allowlist so a `product_read_only` service serves it. Its response is the exact five-key wrapper `{contract_version: 33, project_id, task_id, eta, history}` where `eta` is the task-scope `EtaValue` from `Database::task_eta` and `history` is the bounded `Database::list_eta_history` listing (at most 64 rows, oldest first); both are serialized verbatim and the read model is never reshaped, recomputed or extended.
- Authority is the accepted owner-session read boundary: active `owner` role (`403 owner_required`), the inherited `allowed_projects` check, an empty query only (`400 invalid_query`), the read-path allowlist, `404 not_found` for a missing or foreign-project task, and `503 source_unavailable` (blocked audit row) without a source, on a source failure, on a row failing the fail-closed shape/source/bounds validation, on a `project_id` or `task_id` echo mismatch, on an over-bound history, or when the configured redactor would change the body. Allowed reads add no audit row.
- The live view mirrors the wire shape instead of the event payload: `ui/packages/design-system/src/live-eta.ts` parses the exact wrapper and every fourteen-key value row fail-closed with project and task echo checks, reuses the accepted ETA presentation rules (5-minute `ca.` grid, source labels, `unknown` never `0`, a known quota reset stays separate) and issues one same-origin request per explicit call. A `LiveEta` inspector panel takes an explicit task id, renders the task-scope value and history rows, and adds no write, model or provider call.
- The route adds no query, aggregation, stored shape, migration, event type, crate or dependency: it calls the accepted storage readers and returns their validated output.

## Consequences

- The Workbench gains a live ETA read with its recorded history and honest unknown handling, and the ETA contract's carried-forward product API/UI binding is partly met for the task-scope value.
- Product API moves from 32 to 33 so every response reports 33 and the UI mirror `LIVE_PRODUCT_API_CONTRACT_VERSION` moves with it; interface contract 68 records the new client and panel.
- Attempt-scope and slot-scope reads, a history paging or truncation flag, and Goal ETA history (Q253) stay open; no truncation flag is invented because the storage reader returns a bounded window without reporting whether rows exist beyond the bound.
- The other U5 surfaces (context, compression compatibility, subagents, waits, a UI export control) have no accepted product API shape and stay open; the row stays partial.
