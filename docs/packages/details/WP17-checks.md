# Acceptance tests

[WP17-activity-office-achievements](../WP17-activity-office-achievements.md)

## Acceptance tests

Every row is exercised on recorded fixtures unless labelled build or live; fixture, build and manual evidence stay separate, and nothing here is a result yet.

| Criterion | Observable check |
|---|---|
| Activity office view (Q237, Q239, Q244) | The Office view exists as an optional project-scoped view in the Workbench switcher, shows only the active project's floor, uses the shared inspector, is absent from the Android companion (which keeps Quiet compact text activity), and contains no achievements UI. |
| Office event projection (Q238) | Recorded WP01 events and verified receipts fed through the contract produce a deterministic office (same events produce the same state), replayable from stored events, inventing no progress, rendering no hidden reasoning, and with no separate simulation path. |
| Office seating and world (Q239, Q240) | Up to four permanent desks for top-level agents/leads and a two-seat shared desk for subagents; agents above capacity wait off-screen and appear only as a waiting count; workers keep seats and state through retries, steering and handovers and leave when assignments end; desks stay; laptops and varied drinks appear; plant/window ambient motion continues while no worker is present; the whiteboard shows completed tasks without requiring legible text; no persistent personas exist. |
| Office controls (Q243) | Pause/resume motion, jump to live and replay from an earlier recorded point work; no 2x speed; reduced motion starts paused; office controls never pause, stop or steer tasks; selecting a worker opens the existing inspector. |
| App-wide achievements (Q234, Q236, Q241, Q242) | One profile-wide unlock set is shared across projects and sessions and persisted across restarts; the Achievements page is reachable from the app-shell profile/account menu with hidden goals masked as "???" until unlock; visible progress uses only bounded recorded events/receipts; unlocked goals keep their unlock timestamp; the unlock toast is non-blocking with an unseen marker; never unlock from tool-call counts, token spend, streaks or retry volume. |
| Achievement catalogue integrity (Q233) | Each of the 11 visible and 6 hidden goals has a fixture proving its trigger from recorded events/verified receipts, its hidden/visible masking, its unlock timestamp and its persistence; hidden goals reveal no title, hint or progress before unlock; no catalogue item depends on the activity visualization. |
| Accessibility, privacy and CI ([work plan](../../work-plan.md), Q162, Q243) | Automated accessibility checks, keyboard-only operation with visible focus, 200 % zoom, both-theme contrast, reduced motion and status never by colour alone pass on the new shell views; synthetic canaries stay out of UI, storage, events, listings and exports; hidden reasoning is absent; default CI rejects live provider calls. |
| Contracts and evidence | `docs/contracts/activity-achievements-contracts.md`, ADR(s), brief result and docs-link checks are updated; every claimed check names the executed command or manual review, separating fixture, build and live evidence; the first slice needs no live accounts, providers or product server. |
