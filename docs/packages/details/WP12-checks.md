# Acceptance tests

[WP12-interface](../WP12-interface.md)

## Acceptance tests

- Round 34 Q359 (planned): Check a fresh profile and reset against [Signature](WP12-signature.md). Compare Home, Studio, Journal, Board, Atlas and Settings on desktop and narrow web. Verify panel preferences survive navigation and that hiding optional panels never hides safety controls.

Run every row in each concept, starting from the same fixture ([work plan, WP12](../../work-plan.md), Round 9 Q136–Q153, Q160–Q165).

| Scenario | Observable check |
|---|---|
| Simple question | Ask a sample question, read the streamed answer and inspect grouped activity without losing the active project. |
| Multi-file coding task | Review two file diffs and open a pending request. Reading or dismissing it leaves it pending. Simulate denial and approval on separate runs; only approval advances the simulated edit. |
| Multi-agent goal | Identify a blocked agent and its prerequisite. Inspect the prerequisite and advance the fixture; the dependent cannot proceed before it is satisfied. |

Record actions to reach each outcome, errors and trade-offs by concept. Check keyboard-only navigation, visible focus, dismissal with Esc without task cancellation, zoom, reduced motion, non-color status cues and contrast in both themes. Check grouped announcements rather than per-token chatter and verify no hidden reasoning is rendered. Distinguish automated checks from manual assistive-technology evidence. Record the owner's choice before any shell work.

**Later gates, not concept evidence:** agree a separate shell budget and scope. Verify one shared design system against WP01 contracts, desktop/web parity including Linux WebKit, permission-neutral presets and WCAG 2.2 AA. Carry full streaming, reconnect, mobile controls and management checks into WP13; test flaky-test quarantine and critical release blocking with the release gates. Mockups do not prove production authorization or parity.
