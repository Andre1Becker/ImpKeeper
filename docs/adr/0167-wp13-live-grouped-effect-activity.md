# ADR 0167 — WP13 grouped effect activity in the live task stream

- Status: proposed 2026-12-26 under the standing owner approval ([slice](../packages/evidence/WP13-live-ui-dashboards-slices.md#proposed-slice--grouped-effect-activity-in-the-live-task-stream)).
- Decision scope: presentation of the `Recorded events` list of the live view. No route, data, contract version or dependency change.

## Context

One effect writes several events (`effect_prepared`, `effect_dispatched`, then an outcome), and effects can interleave. The list shows one row per event. Every effect event payload carries `idem_key` (the journal primary key) and `effect_id`.

## Decision

- The live view groups the `effect_*` events of one task that carry the same `idem_key` and `effect_id` into one entry showing the latest state, expandable to the events in `seq` order.
- An entry stays at the position of its first event. Later events update it in place.
- Both ids must be non-empty, bounded, free of control characters and not redacted. Otherwise the event stays an ordinary row. The ids are only compared, never rendered.
- Opening or closing an entry does not scroll the list. If the end is then out of view, following stops until `Jump to latest` or a scroll to the end.

## Alternatives

- Moving an entry to its latest event keeps new state at the bottom, but moves rows under a reader and relocates an open entry.
- Grouping on `effect_id` alone would merge distinct journal entries that reuse an identifier.
- A server-side grouping resource would change the API for what the stored events already carry.

## Consequences

- A follower at the end does not see the row change of an older entry that is out of view; the event count and the grouped announcement still report it.
- Row order is the order in which effects started, not strict `seq` order.
