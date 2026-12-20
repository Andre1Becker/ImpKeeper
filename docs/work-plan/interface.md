# Interface acceptance checks

Part of the [SynapBench work plan](../work-plan.md).

Apply [Round 9](../round-9-decisions.md). These are planned checks; the three UI concepts have been produced and the owner selected Workbench. The [shared-element morphing slice](../packages/WP12-interface.md#current-slice--shared-element-morphing-between-views-fixture-backed) is owner-approved 2026-12-20 under the standing owner approval and implemented locally (local fixture/build and gate evidence recorded in the brief; remote CI and owner acceptance pending); full scenario end states, manual assistive-technology, OS-keyboard and native-zoom checks, packaged installers, and the WP13 rows remain planned or carried forward.

- WP12: Present three distinct interactive concepts using one representative scenario set (a simple question, a multi-file coding task with an approval, and a multi-agent goal). Obtain the owner's choice before building the product shell. Verify one shared design system, desktop and web parity and layout presets that do not alter permissions.
- WP12/WP13: Test keyboard-only operation, focus visibility, screen-reader announcements during streaming without per-token chatter, zoom, contrast in both themes and reduced motion. Confirm Esc never cancels a task and that hidden reasoning is never rendered.
- WP13: With a running task, scroll up during streaming and verify position is retained, expansion is anchored and jump-to-latest works. Disconnect and reconnect a second client; confirm replay without duplicates, preserved drafts and no automatic resubmission of uncertain commands.
- WP13: Steer a running task from the composer and verify it differs from starting a new task. Change model scope at each level and verify pinned tasks are unchanged. Open the approval inbox and confirm reading a request does not authorize it.
- WP02/WP13: On mobile width, verify conversation, approval, steering and emergency-stop flows with the same authorization as desktop. Confirm remote interactive terminal access requires the separate authorization from Round 4.
