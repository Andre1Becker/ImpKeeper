# ADR 0071 — WP12 knowledge management read-only view

- Status: recorded 2026-12-19; local fixture/build and gate evidence recorded in the [WP12 brief](../packages/WP12-interface.md); remote CI and owner acceptance pending at recording time
- Decision scope: WP12 knowledge management read-only view slice, interface contract version 7 (`UI_CONTRACT_VERSION = 7`) and the new self-contained [knowledge view contract](../contracts/knowledge-view-contracts.md) 1 (`KNOWLEDGE_VIEW_CONTRACT_VERSION = 1`); no SQLite schema, backend contract, event-type change or live WP08 read-model server
- Related: [interface contracts](../contracts/interface-contracts.md), [knowledge view contracts](../contracts/knowledge-view-contracts.md), [project knowledge contracts](../contracts/project-knowledge-contracts.md), [WP12 brief](../packages/WP12-interface.md), [Round 19](../round-19-decisions.md), [ADR 0011](0011-runtime-dependency-budget.md), [ADR 0063](0063-wp12-shared-task-views.md), [ADR 0064](0064-wp12-eta-presentation.md)

## Context

Round 19 Q257 planned a WP12 Knowledge management read-only view after WP08 slice 1: read-only index status and freshness, entry list per knowledge layer with flags (quarantine, conflict, stale, weak provenance, sensitive), pending preference approvals (Save globally / Save for this project / Ignore), exclusion list and authorization-gated deletion, backed by a fail-closed read-model contract. All five WP08 slices are accepted and define the vocabulary in the project knowledge contract v5; the WP12 shell is a fixture-backed read-only client that never decides authority or writes state.

## Decision

- Record a strict WP08/WP12 read-model contract (`docs/contracts/knowledge-view-contracts.md`, version 1) and a pure `ui/packages/design-system/src/knowledge.ts` model (`parseKnowledgeReadModel`, `buildKnowledgeView`): exact key sets at every level, bounded tokens/counts/lists, fixed WP08 label orders, sorted scope/entry/preference/exclusion lists and fixed lifecycle rules (quarantine only for misplaced global-memory rows, `temporary_instruction` only with temporary-session layer and session retention, stale/contradicted verification flag pairing). Malformed payloads fail closed with `interface_knowledge_payload` before any render.
- Extend the fixture model with an optional `knowledge` read-model payload validated fail-closed with `interface_fixture_knowledge` and bound to the fixture `projectId`; the app fixture carries one labelled `Local simulation` read model.
- Extend the read-only centre switcher to the fifth option `Knowledge` (renamed label `Project view`, `TASK_VIEW_IDS` order `conversation`, `list`, `board`, `timeline`, `knowledge`) rendering `KnowledgeView`: index status/freshness and scope counts, the six fixed knowledge layers with icon-and-text flag pills, sensitivity/retention labels and a `Quarantined · not retrievable` indicator, pending preference approvals with the three fixed choices in order and `Ignore` as the default plus the no-approval and approval-token notes, the exclusion list ordered by path with reason labels and the read-only authorization-gated deletion boundary text. No delete, approve, ignore, save, promote or configuration control exists.
- Bind the fixed lists, default action, freshness labels and bounds to the WP08 Rust source in `knowledge.test.ts`; render a visible fail-closed unavailable card with the fixed reason and no partial data, and explicit empty/absent states.
- Extend the shared parity smoke driver by eight knowledge checks (83 total), add `e2e/knowledge.spec.ts` with four critical titles and extend the keyboard, 200 % zoom, contrast and status-not-colour checks.

## Consequences

- The view is fixture-only: no live WP08 read-model server, product API, WP13 binding, extension integration or WP10 analytics exists; the UI never orders, deletes, approves or promotes knowledge, and the recorded deletion boundary is presentation text only.
- Real WP08 storage/read-model serving, live embedding/ranking evidence, manual assistive-technology/OS-keyboard/native-zoom checks, WP13 integration, WP12 closure and Gate D remain carried forward. Automated axe, contrast, keyboard, 200 % zoom and parity checks are automated fixture evidence, not manual WCAG 2.2 AA conformance.
