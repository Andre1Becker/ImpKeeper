# ADR 0169: Confirmed tool result in the live task view

**Status: accepted** (2026-12-26, standing owner approval; independently reviewed, implementation CI passed on `bac0600`).

## Context

The live stream sends stored event envelopes, and an `effect_confirmed` payload holds only `idem_key` and `effect_id`. The read-tool receipt (`{"report": {test, file, line}}`) is stored redacted in the storage journal and is not readable through the product API. The grouped effect entry of [ADR 0167](0167-wp13-live-grouped-effect-activity.md) therefore cannot show what a tool call returned.

## Decision

- Add one read-only route, `GET /api/v1/projects/{project}/tasks/{task}/results/{seq}`, where `seq` is the sequence number of an `effect_confirmed` event of that task. Ids stay out of the URL and of the page.
- Return only the report citation receipt, checked against the runner's citation rules. Every other receipt shape, and a stored receipt over 4096 bytes, is refused with `409 result_unsupported`. Nothing is truncated.
- Serve it from the existing journal; no migration. Allow it on a `product_read_only` instance. Redaction of the whole response fails closed.
- The product API contract version goes to 17 and the interface contract version to 43.
- The UI requests the result when the reader opens the entry and renders it as plain text. Opening makes no model request.

## Alternatives

- **Put the receipt in the `effect_confirmed` payload.** Changes the event payload, grows every stream and export, and leaves recorded tasks without a result.
- **Return the receipt as generic JSON.** Would expose whatever a later producer stores, including text that must not reach the UI. A new tool needs its own typed shape here.

## Consequences

- Receipts of reconciled effects and of conflict promotion are not shown.
- The service run has no producer of diffs, so diffs are not part of this decision.
