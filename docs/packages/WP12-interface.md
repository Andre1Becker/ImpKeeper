# WP12 — Interface concepts and shared shell

- Status: in progress — Workbench selected as the default; design interview closed in [Round 11](../round-11-decisions.md); local high-fidelity prototype complete; productive shell not started (owner set shell scope and budget open upward; WP01-backed scope and acceptance tests pending).
- Dependencies: WP00 accepted for concepts; WP01 contracts for the shell. The [work plan](../work-plan.md#delivery-sequence) allows design alongside WP05.
- Reviewer: project owner for scope and visual choice; independent accessibility and authorization review before shell acceptance.

## Objective and non-goals

Compare three ways to work on the same task before choosing a default. [Round 9, Q165](../round-9-decisions.md) names the concepts. Focus keeps the conversation central and reveals details on demand. Workbench puts the file diff beside the conversation at the cost of reading width. Control Center makes dependencies and blockers visible at the cost of more competing information. The owner selected Workbench after the comparison.

This slice ends with a comparison and owner decision. No product shell, live integrations, real approvals, remote terminal, telemetry or WP13 implementation.

## Scope

Use `prototypes/wp12/` for local interactive mockups, shared sample data and tests. Limit documentation edits to this brief, the package index, roadmap and work plan. Use local HTML, CSS and JavaScript, a loopback server, browser developer tools, local accessibility checks and Git. No external resources or credentials.

Before splitting work, agree on one fixture model: active project, conversation, task, visible events, changed files, approval state and agent dependencies. Keep layout state separate. Switching views must preserve the scenario and its authority; reset explicitly restores the starting fixture. Label simulation throughout. Use one component set, not three applications ([ADR 0008](../adr/0008-workspace-presets.md)).

## Acceptance tests

Run every row in each concept, starting from the same fixture ([work plan, WP12](../work-plan.md), Round 9 Q136–Q153, Q160–Q165).

| Scenario | Observable check |
|---|---|
| Simple question | Ask a sample question, read the streamed answer and inspect grouped activity without losing the active project. |
| Multi-file coding task | Review two file diffs and open a pending request. Reading or dismissing it leaves it pending. Simulate denial and approval on separate runs; only approval advances the simulated edit. |
| Multi-agent goal | Identify a blocked agent and its prerequisite. Inspect the prerequisite and advance the fixture; the dependent cannot proceed before it is satisfied. |

Record actions to reach each outcome, errors and trade-offs by concept. Check keyboard-only navigation, visible focus, dismissal with Esc without task cancellation, zoom, reduced motion, non-color status cues and contrast in both themes. Check grouped announcements rather than per-token chatter and verify no hidden reasoning is rendered. Distinguish automated checks from manual assistive-technology evidence. Record the owner's choice before any shell work.

**Later gates, not concept evidence:** agree a separate shell budget and scope. Verify one shared design system against WP01 contracts, desktop/web parity including Linux WebKit, permission-neutral presets and WCAG 2.2 AA. Carry full streaming, reconnect, mobile controls and management checks into WP13; test flaky-test quarantine and critical release blocking with the release gates. Mockups do not prove production authorization or parity.

## Budget

Approved cap for the concept slice: 6 agent-hours, €0 external spend, local fixtures only. Stop for review at the cap or if external access is needed. Record elapsed time, token use if available, costs and untested checks with results.

## Result

### Local concept comparison, 2026-12-17

Open [the prototype](../../prototypes/wp12/index.html) directly in a modern browser. Start with Code review, then use the bottom layout controls without resetting. The three scenarios are independent snapshots of the sample Tidepool project. Reload retains the selected scenario and layout but discards all simulated progress and decisions. No provider, real file write or authorization service is involved.

| Layout | Question | Code review | Agent goal |
|---|---|---|---|
| Focus | Ask sample question, expand Activity. Source is optional. | Show diffs, switch to test/cache.js, then Review request. | Show agents before inspecting the prerequisite. |
| Workbench | Ask and expand Activity; source stays on the right. | Compare the initial config line with test/cache.js in the right pane; review in the center. | Inspect the prerequisite in the narrower right pane. |
| Control Center | Ask and expand Activity; the source takes more space than the answer. | Switch files on the left; review on the right. | Inspect the patch author beside the blocked verifier. |

For each layout, dismiss with Esc, reopen and deny, then reset and approve once. For the goal, confirm verification is unavailable, finish the patch and run verification. Focus needs an extra disclosure for detailed work. Workbench keeps the request and patch together; Control Center gives the dependency chain more room. These are layout observations, not measured user preference or productivity.

Run `node prototypes/wp12/check.cjs` with Playwright resolvable by Node (`NODE_PATH` for an existing external installation) and Chromium at `/usr/bin/chromium` or `CHROMIUM`. The local run used Playwright 1.64.1 and Chromium 159. Keyboard automation exercised all three scenarios in all three layouts in light and dark themes. Checks include focus outlines, dialog dismissal, denial and approval, blocked verification, layout changes, reset during streaming, grouped status mutations and reduced-motion mode. Additional checks sample rendered text contrast, horizontal overflow at 320 and 640 CSS pixels and 200% CSS zoom. The file-based scenario suite observed no non-file requests. Independent review identified mismatched Control Center focus order and stale scenario URLs. Fixed both and tested Tab order at 1280 and 360 pixels and reload selection on local files and an ephemeral loopback server. The fixture emits only sample answers and visible task events, not private reasoning.

Local results: 18 scenario/layout/theme combinations passed. Lowest sampled contrast: 5.52:1 light, 6.86:1 dark. `cargo test --locked -p synapbench-core --test docs_links` passed (1 test); `node --check` passed for both scripts. Implementation and review window approximately 8 minutes (13:26–13:34 CET), €0 external spend, token count unavailable.

Neither status-region checks nor contrast samples prove WCAG conformance. Manual screen-reader testing, native browser zoom, Linux WebKit, desktop parity, production controls and remote CI remain unverified.

### Owner decision, 2026-12-17

The owner selected **Workbench** as the default from the [interactive concepts](../../prototypes/wp12/index.html) at `03fd432`. Keep project navigation on the left, conversation in the center and the inspector on the right so a proposed diff stays visible alongside its request. Focus and Control Center remain optional presets over the same views under [ADR 0008](../adr/0008-workspace-presets.md). Layout changes must not change permissions.

This resolves the visual choice only. Agree on the WP01-backed shell scope, budget and acceptance tests separately before implementation.

### Design interview, Round 11 (2026-12-17)

The owner chose the **Modern Premium × Futuristic Command Center** direction with adaptive intensity, and four palette families from [the colour study](../../prototypes/wp12/palettes.html): Ion, Pulsar, Phosphor (CRT green) and Relay. Ember was not selected. The decisions and their amendments to Round 9 are in [Round 11](../round-11-decisions.md). The study is a simulation; palette contrast is sampled in the prototype below, not yet full accessibility evidence.

### High-fidelity prototype, 2026-12-17

Under the Q204 go the owner authorized a local prototype in [prototypes/wp12/hifi](../../prototypes/wp12/hifi/index.html): Workbench shell, Relay default with an Ion/Pulsar/Phosphor and light switcher, animated collapsible and resizable side panels, the three WP12 scenarios on fixture data, calm/expressive motion and reduced-motion simulation. Fonts (Geist, Geist Mono, Phosphor) are bundled locally; no network requests. `check.cjs` passed on Chromium with minimum sampled contrast 5.21:1; coverage and limits are in [Round 11](../round-11-decisions.md). It does not integrate WP01 contracts and does not authorize the productive shell.

### Prototype completion and shell note (2026-12-17)

The owner considers the local prototype complete. The productive shell scope and budget are open upward (no upper cap per the owner on 2026-12-17). No shell implementation has started: a concrete WP01-backed shell scope and the acceptance tests from the work plan still have to be agreed before implementation; custom accent (Round 11 Q205) belongs to that shell slice, not a prototype retrofit.
