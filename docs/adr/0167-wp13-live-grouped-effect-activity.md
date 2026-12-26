# ADR 0167 — WP13 grouped effect activity in the live task stream

- Status: accepted 2026-12-26 under the standing owner approval; independently reviewed, implementation CI passed ([slice](../packages/evidence/WP13-live-ui-dashboards-slices.md#accepted-slice--grouped-effect-activity-in-the-live-task-stream)).
- Decision scope: presentation of the `Recorded events` list of the live view. No route, data, contract version or dependency change.

## Context

One effect writes several events (`effect_prepared`, `effect_dispatched`, then an outcome), and effects can interleave. The list shows one row per event. The six emitted effect types (prepared, dispatched, confirmed, rejected, uncertain, reconciled) carry `idem_key` (the journal primary key) and `effect_id` in their payload. `effect_compensated` has no producer; it is grouped if it carries both.

## Decision

- The live view groups the `effect_*` events of one task that carry the same `idem_key` and `effect_id` into one entry showing the latest state, expandable to the events in `seq` order.
- An entry stays at the position of its first event. Later events update it in place.
- Both ids must be non-empty, at most 1024 characters, free of control characters and not redacted. Otherwise the event stays an ordinary row. The ids are only compared, never rendered.
- Opening or closing an entry does not scroll the list. Following then matches whether the end is in view: it stops after an expansion that pushes the end out of view and resumes when a collapse brings the end back. Collapsing near the end can shorten the list below the current position; the browser then clamps `scrollTop`, so the toggle shifts.
- A later event adds a row to an open entry. For a reader below that entry, native scroll anchoring keeps the rows in view in place; browsers without it may shift them.

## Alternatives

- Moving an entry to its latest event keeps new state at the bottom, but moves rows under a reader and relocates an open entry.
- Grouping on `effect_id` alone would merge distinct journal entries that reuse an identifier.
- A server-side grouping resource would change the API for what the stored events already carry.

## Consequences

- A follower at the end does not see the row change of an older entry that is out of view; the event count and the grouped announcement still report it.
- Row order is the order in which effects started, not strict `seq` order.
