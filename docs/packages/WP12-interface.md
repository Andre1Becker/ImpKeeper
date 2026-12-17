# WP12 — Interface concepts and shared shell

- Status: in progress — Workbench selected as the default; design interview closed in [Round 11](../round-11-decisions.md); local high-fidelity prototype complete; [productive shell slice](#shell-slice--workbench-shell-over-wp01-contracts) approved by the owner on 2026-12-17 (implementation authorized; sub-slice 1 stack/editor validation complete under [ADR 0035](../adr/0035-wp12-shell-stack-and-editor-validation.md), owner review pending; next sub-slice: design system and shell structure).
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

## Shell slice — Workbench shell over WP01 contracts

**Status: owner-approved 2026-12-17; implementation authorized and started. Sub-slice 1 (stack and editor validation) is complete under [ADR 0035](../adr/0035-wp12-shell-stack-and-editor-validation.md) and awaits owner review; the next sub-slice is the shared design system and shell structure.** Reviewer: owner for scope and budget; independent accessibility and authorization review before shell acceptance. The owner approved this WP01-backed shell scope, its acceptance tests and budget on 2026-12-17 (see the decision below) after the proposal of the same day; implementation proceeds in recorded sub-slices, each stopping for owner review. The approval leaves prior concept and prototype results unchanged and does not re-open the concept or design rounds.

- **Objective:** turn the selected Workbench direction and the [Round 9](../round-9-decisions.md) and [Round 11](../round-11-decisions.md) interface decisions into the productive shared shell: one design system and one UI package for browser and desktop, a typed read-only client bound to WP01's versioned event envelope and signed replay cursor, the Workbench layout by default with Focus and Control Center as permission-neutral presets over the same views, validated UI stack and editor/diff component choice, Linux WebKit desktop parity, release resource measurements and automated accessibility and CI gates. All data is labelled fixture data; the shell renders events and never decides authority.
- **Non-goals (carried forward, not proved by this slice):** no live provider accounts, credentials, paid calls, remote deployment or external requests; no real approvals, steering, task controls, pause/stop/cancel or emergency stop (WP13); no live streaming, reconnect/replay UX, composer steering, approval inbox, mobile flows or management views (WP13 and WP02/WP08/WP09/WP10); no interactive terminal or supervised browser workspace; no WP14/WP15 work. The UI is not an authorization mechanism: any missing server capability renders as unavailable or unknown, never as a simulated grant or success.

### Shell scope

Allowed files and tools:

- A new TypeScript UI workspace (for example `ui/` with Vite, React and TypeScript) carrying only real, tested content; one shared design-token and component package used by both the browser client and the desktop wrapper; a Tauri 2 desktop wrapper (Linux WebKitGTK) whose path is agreed before parallel work. Playwright tests, bundled OFL fonts (Geist, Geist Mono, Phosphor) with licence files and attribution/SBOM entries per [ADR 0013](../adr/0013-third-party-reuse-boundaries.md) and Q184.
- A typed read-only event client bound to WP01 contracts: `EventType`, `TaskStatus`, the event envelope fields (`seq`, `project_id`, `task_id`, `type`, `payload`, `state_version`, `created_at`, `schema_version`), `EVENT_SCHEMA_VERSION`, signed replay cursors and `API_SCHEMA_VERSION` from the [foundation contracts](../contracts/foundation-contracts.md). API-side work is limited to a read-only fixture replay endpoint or CLI JSON fixture agreed in a contract document before parallel work; the existing [`shell-contracts.md`](../contracts/shell-contracts.md) is the WP04 shell-command tool contract, so the UI contract gets its own file (for example `docs/contracts/interface-contracts.md`). A real product API and live WP13 integration stay carried forward.
- Edits to this brief, the package index, roadmap, work plan, new ADR(s) and the interface contract document. CI updates in `.github/workflows/` for the TypeScript workspace gates and the desktop and web builds (Round 10 Q170); helper scripts only where they implement tested checks.
- Tools: local Rust/Node toolchain and package-registry downloads for pinned UI dependencies, local Chromium/Playwright and Linux WebKitGTK, local Git, file and secret-scan tooling. No live services, accounts, credentials, network egress at runtime, remote deployment, telemetry or schedules. Build-time Node tooling does not become a mandatory runtime dependency (ADR 0011).

Scope items and order inside the slice (stop for owner review after the stack/editor decision and at each recorded sub-slice boundary):

1. **Stack and editor validation before parallel work.** Validate the proposed React/TypeScript/Vite stack and the Round 2 Q19 libraries (Tailwind, Radix, Motion, TanStack Query, Zustand) against Linux WebKit and accessibility checks; record the result in an ADR. Decide the editor/diff component (CodeMirror versus Monaco) by measurement under [ADR 0012](../adr/0012-ui-resource-measurement.md) and require lazy loading and tree-shaking of editor, diff and terminal bundles.
2. **One shared design system.** Semantic tokens for the four dark palettes (Relay default, Ion, Pulsar, Phosphor) and the neutral off-white light theme carrying the family accent (Q193–Q196), fixed error/warning/success colours always paired with icon and text (Q197), Geist/Geist Mono/Phosphor typography, 8–12 px panel and 6 px control radii, subtle depth (Q199–Q201), motion catalogue B default with catalogue A selectable and `prefers-reduced-motion` honoured (Q198, Q203), system contrast respected without a separate high-contrast theme (Q202), and Q205 custom accent that replaces only the interactive colour with an AA check and preview while live colours stay unchanged.
3. **Shared shell structure.** Workbench default (project navigation left, conversation centre, inspector right, compact status bar) with Focus and Control Center as layout presets over the same views and components (ADR 0008); independently resizable and collapsible panels with keyboard and pointer control and restored state; command palette and configurable shortcuts (Q160 defaults), with Esc limited to transient dismissal; grouped live activity rendered from real event types only, never fabricated reasoning or progress; hidden reasoning never rendered; unknown values shown as unknown.
4. **WP01-backed read-only fixture binding.** The typed client reads the versioned event envelope and replay cursor, replays from a saved cursor without gaps or duplicates, and turns tampered, cross-project, cross-task, malformed, future or resync-required cursors into an explicit visible resync state instead of silent skipping. Fixtures are labelled as simulation throughout; the three WP12 scenarios use the same fixture model for every layout, and switching layout preserves the scenario and its authority. No client-side write to task state, approvals or configuration.
5. **Desktop and web parity.** The same UI package serves the browser client and the Tauri 2 desktop wrapper; a Linux WebKitGTK smoke test and the three scenarios run on both; release resource measurements (binary size, startup, memory, responsiveness on real hardware) are recorded as build evidence per ADR 0012, never inferred from debug builds.
6. **Accessibility and CI gates.** Automated accessibility checks, keyboard-only review, visible focus, grouped screen-reader announcements without per-token chatter, 200 % zoom, contrast in both themes across every palette, reduced motion and status never by colour alone (WCAG 2.2 AA target, Q162). CI runs TypeScript formatting, lint, type checks, unit/contract tests, Playwright web checks, automated accessibility checks and the Linux desktop and web builds; default CI still rejects live provider calls. Flake policy: at most one non-critical flaky test quarantined with a named owner; a critical test that flakes keeps the release gate blocked.

### Shell acceptance tests

Every row is exercised on the recorded fixture and labelled as local fixture/build evidence; manual assistive-technology and OS-input checks are labelled manual. Later WP13 rows stay carried forward.

| Criterion | Observable check |
|---|---|
| One shared design system against WP01 contracts ([work plan](../work-plan.md#interface-acceptance-checks)) | Browser client and desktop wrapper import the same token and component package; a contract test asserts every palette and the light theme expose the required semantic roles, fixed status colours and Round 11 accents; no second component set exists. |
| Desktop and web parity including Linux WebKit ([roadmap](../roadmap.md), [work plan](../work-plan.md#development-and-release-acceptance-checks)) | The same fixture scenario passes the scenario, keyboard and automated accessibility checks in Chromium and in a Linux WebKitGTK desktop build; OS keyboard, screen-reader and native zoom results are recorded separately as manual checks. |
| Layout presets do not alter permissions ([work plan](../work-plan.md#interface-acceptance-checks), ADR 0008) | Switching between Workbench, Focus and Control Center changes layout state only: identical session, project scope, API responses, pending approvals and scenario state; no control becomes enabled or authorized by a layout choice; restored layout state survives reload without changing authority. |
| WP12 scenario set reaches the concept end states ([work plan](../work-plan.md#interface-acceptance-checks)) | Simple question streams and shows grouped activity while keeping the active project; the coding task shows both diffs and leaves a pending request pending after reading or dismissing while only approval advances the simulated edit; the multi-agent goal keeps the dependent blocked until its prerequisite is satisfied and marks the blocked gate. |
| Event contract binding ([foundation contracts](../contracts/foundation-contracts.md), Q16/Q163) | The typed client consumes recorded envelopes with the current schema constants; replay from a saved cursor yields no gaps or duplicates; tampered, cross-project, cross-task, future and resync-required cursors fail closed into a visible resync state; hidden reasoning is absent from fixture payloads and rendered text. |
| Accessibility ([work plan](../work-plan.md#interface-acceptance-checks), Q162) | Automated accessibility checks pass on all shell views; keyboard-only walkthrough reaches every action with visible focus; announcement mutations are grouped, not per token; 200 % zoom and both themes pass sampled or computed contrast (text 4.5:1, large text and UI 3:1) across every palette; reduced motion removes non-essential motion; status is never colour alone; Esc dismisses transient UI and never cancels a task. |
| Custom accent (Q205) | Changing the accent updates only interactive-colour controls with a preview and AA check; a failing accent is refused rather than applied; live colours stay unchanged. |
| Stack, editor and resource measurements ([decision review](../discovery/3-decision-review.md), [ADR 0012](../adr/0012-ui-resource-measurement.md)) | Recorded ADR names the validated stack and editor/diff choice from Linux WebKit measurements; release builds are lazy-loaded and tree-shaken; release Tauri binary size, startup, memory and responsiveness are measured on real hardware and labelled as build measurements. |
| CI and flaky-test policy ([work plan](../work-plan.md#development-and-release-acceptance-checks), Q170) | CI runs the TypeScript gates, Playwright web checks, automated accessibility checks and the Linux desktop and web builds; default CI makes no live provider call; a deliberately failing or flaky critical test blocks the gate; one quarantined non-critical flaky test names its owner and is listed in the brief. |
| Docs and contracts | The interface contract, ADR(s), brief result and docs-link check are updated; every claimed check names the executed command or manual review, separating fixture, build and live evidence. |

### Shell budget

- Time: no upper cap per the owner's 2026-12-17 decision (scope and budget open upward); stop for owner review at each recorded sub-slice boundary and record elapsed wall-clock time in the Result.
- Cost: €0 external spend; no live accounts, credentials, paid calls or remote deployment. Local fixtures, local browser/WebKit and pinned package downloads only.
- Record actual time, token use if the runtime exposes it (otherwise say so, do not estimate), cost and untested checks with results; stop if external access, credentials, spending or a new mandatory runtime dependency would be needed.

### Carried forward (not this slice)

Live WP13 task view, full streaming, reconnect and replay UX, composer steering, approval inbox, mobile controls and emergency stop; WP02/WP08/WP09/WP10 management views; remote interactive terminal and supervised browser workspace; product API server and real authorization integration; WP14/WP15 reviews and release packaging. This slice does not close WP12 or any gate.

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

### Shell scope proposal, 2026-12-17

Drafted the [proposed shell slice](#shell-slice--workbench-shell-over-wp01-contracts) above: objective, non-goals, allowed files and tools, contract boundary (WP01 event envelope and replay cursor split from the WP04 command shell contract), six ordered scope items, the shell acceptance-test table mapping the work plan, Round 9/11 and ADR 0012 checks, and the budget under the owner's no-cap decision with €0 external spend. Documentation only; no code, test or CI change, and the shell stays unauthorized until the owner accepts the scope. Local check: `cargo test --locked -p synapbench-core --test docs_links` passed (1 test); `scripts/check-commits.sh HEAD^..HEAD` passed; remote CI run [50069725523](https://github.com/Andre1Becker/SynapBench/actions/runs/50069725523) passed on `7a77170` (commit-policy and checks jobs).

### Owner decision — shell slice approved, 2026-12-17

The owner gave approval ("Freigabe") on 2026-12-17 for the shell slice proposed above: the WP01-backed scope, the ordered scope items, the shell acceptance-test table and the budget (time open upward per the earlier owner statement, €0 external spend, local-only, stop for owner review at each recorded sub-slice boundary). This authorizes implementation of the shell slice from the first ordered item (stack and editor validation, recorded in an ADR) in recorded sub-slices; it does not accept prior concept or prototype results on the owner's behalf and does not widen scope to live accounts, credentials, spending, remote deployment or WP13 integration. No shell code exists yet; the next step is the stack/editor validation ADR and the first implementation sub-slice. Local check: `cargo test --locked -p synapbench-core --test docs_links` passed (1 test); remote CI run [50073401237](https://github.com/Andre1Becker/SynapBench/actions/runs/50073401237) passed on `ea78b10`.

### Shell sub-slice 1 — stack and editor validation, 2026-12-17

Completed the first ordered item of the shell slice: local validation spike under [`spikes/wp12-shell-validation/`](../../spikes/wp12-shell-validation/README.md) (Vite 8.4.4, React 19.3.1, TypeScript 7.0.2, Tailwind CSS 4.3.5, Radix Dialog 1.3.5/Tooltip 1.5.0, Motion 15.0.3, TanStack Query 5.108.7, Zustand 5.1.0; isolated lazy Monaco 0.58.0 and CodeMirror 6 pages; loopback fixture server; Tauri 2.13.1 release wrapper; `run_bench.py` + `observed-results.json`), [ADR 0035](../adr/0035-wp12-shell-stack-and-editor-validation.md) and its index row. No product UI workspace, WP01 event binding or CI change yet; the spike is throwaway local fixture/build evidence.

- **Commands actually run:** `npm install --save-exact ...` and `npm install --save-dev --save-exact ...` in `spikes/wp12-shell-validation/web` (versions pinned in `package.json`/`package-lock.json`); `npm run build` (`tsc --noEmit && vite build`, 1.3k modules, 1.05 s); `cargo build --release` in `src-tauri` (release wrapper 12,651,312 bytes); `python3 run_bench.py` (5 configurations × 3 runs × Chromium 159 headless and Tauri/WebKitGTK, plus 3 reduced-motion Chromium runs = 33 runs, zero page/console errors).
- **Stack checks:** both engines pass Ctrl+K palette open, focus moved into the dialog input, Esc closes only the dialog with panel state unchanged, tooltip on keyboard focus, panel collapse 280→64 px with animation, and reduced motion (`prefers-reduced-motion`) jumping 280→64 px with no animation. Automated axe (WCAG 2.0/2.1/2.2 A/AA tags) reports 0 violations (16 passing rule groups, 1 incomplete item for manual review) on the stack view in both engines. Boot-to-ready median 139.7 ms Chromium / 160.0 ms WebKitGTK.
- **Editor decision ([ADR 0035](../adr/0035-wp12-shell-stack-and-editor-validation.md)):** choose CodeMirror 6 for the shell preview/diff/editor, lazy-loaded as its own chunk, with dark theme, contrast-checked `HighlightStyle`, content `aria-label` and focusable scroller owned by the design system. Isolated lazy bundle from the Vite manifest: main initial 450,546 B raw / 145,333 gzip, CodeMirror 528,814 B / 173,693 gzip, Monaco 3,234,055 B / 818,961 gzip (including 341 kB worker and 101 kB CSS); neither editor is in main and neither loads the other. Medians (Chromium / WebKitGTK): CodeMirror edit chunk load 27.8 / 35.0 ms, mount 9.7 / 11.0 ms, `setValue` 800 lines 22.7 / 29.0 ms, DOM 213 / 213; CodeMirror diff mount 22.3 / 30.0 ms, DOM 529 / 529, axe 0/0 violations. Monaco edit chunk load 132.4 / 128.0 ms, mount 37.2 / 56.0 ms, `setValue` 5.5 / 9.0 ms, DOM 186 / 303, axe 0/0; Monaco diff mount 60.8 / 89.0 ms, DOM 384 / 620, axe 2/2 violations (unnamed diff inputs, one low-contrast token) in both engines.
- **Limits kept explicit:** automated axe and container keyboard checks are not WCAG 2.2 AA conformance; no screen-reader, OS-level keyboard, native zoom, GPU compositing (disabled on headless Wayland) or memory/product-shell release measurement; Tauri embedded assets do not expose resource timing, so bundle sizes come from the Vite manifest; terminal bundle lazy-loading remains a WP13 requirement.
- **Budget/usage:** approximately 15 minutes wall-clock (15:24–15:39 CET), €0 external spend, local fixtures and pinned package downloads only; token usage is not exposed by this runtime and was not estimated.
- **Local/remote gates:** `cargo test --locked -p synapbench-core --test docs_links` passed (1 test); `scripts/check-commits.sh HEAD^..HEAD` passed; remote CI run [50078291496](https://github.com/Andre1Becker/SynapBench/actions/runs/50078291496) passed on `faa25ff` (commit-policy and checks jobs).
- **Risks / carry-forward:** the interface contract document for the read-only fixture replay client is still required before parallel work; the real TypeScript workspace must carry the pinned versions, the CodeMirror theme/ARIA configuration and tests; ADR 0012 release resource measurements of the product shell remain open; owner review of this sub-slice is pending.
- **Next:** owner review of sub-slice 1; then sub-slice 2 (shared design system and shell structure) starting after the interface contract is agreed.
