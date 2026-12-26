# ADR 0165 — WP13 live Workbench layout

- Status: accepted 2026-12-26 under the standing owner approval; independently reviewed, implementation CI passed ([slice](../packages/evidence/WP13-live-ui-dashboards-slices.md#accepted-slice--live-workbench-shell-layout)).
- Decision scope: presentation of the live view ([interface contract](../contracts/interface-contracts.md) version 41). No route, data or dependency change.

## Context

The live view was one column of cards. The fixture `Shell` has the accepted Workbench layout, but its panes are written inline around fixture scenario state.

## Decision

- The live view has its own frame component, `LiveWorkbench`, and reuses `Resizer`, `PANEL_BOUNDS`, the layout operations and the `impkeeper.shell.layout.v1` state. The fixture `Shell` is not changed.
- Collapsed panes stay mounted.
- Approval and emergency-stop affordances live in the top bar and show only data already loaded on explicit request.

## Alternatives

- Extracting a frame shared with `Shell` would change the accepted fixture shell and its tests for a slice that does not need it.
- A separate live layout key would avoid shared state but add a second persistence format.
- Loading approvals or the stop state automatically would make the affordances current, but adds requests the live contract does not make.

## Consequences

- Pane widths and collapsed flags are shared between the fixture shell and the live view on one origin.
- The two frames can drift and must be kept consistent by review.
- The affordances can be stale and show `not loaded` until the owner reads the data.
