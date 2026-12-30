# WP17 — Activity office and app-wide achievements

- Status: In progress — four fixture slices accepted. Open remainder: Live integration and Android parity budgeted separately; later slices proposed. The full status history and per-slice evidence are in the [slice evidence](evidence/WP17/evidence-01.md#status-history).
- Dependencies: WP01 event envelope, event types and signed replay cursor; WP05 recorded events and verified receipts (task lifecycle, delegation, handover, conflict, loop, emergency stop); WP12 shared design system, shell structure and interface contract for the Workbench Office view and app-shell profile menu; WP13 live product API/event stream for live mode; WP16 mobile companion for the later parity of the app-wide achievements page and unlock notices. The first slice is fixture-backed and needs no live accounts, providers or product server.
- Reviewer: owner for scope and budget; independent event-projection/data-integrity review before achievement triggers and persistence are accepted; independent accessibility review before the Office view and achievements page are accepted.

- Presentation dependency: use the [Signature](details/WP12-signature.md) shell and visual language for Office, achievements and notices without displacing task controls.

## Package files

- [Objective, scope and budget](details/WP17-scope.md)
- [Acceptance tests](details/WP17-checks.md)
- [Slice history; Result](evidence/WP17/records-01.md)
- [Evidence by topic](evidence/WP17-activity-office-achievements-slices.md)
