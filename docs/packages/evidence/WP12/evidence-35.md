# WP12 · Evidence 35

[Previous](evidence-34.md) · [Index](../WP12-interface-slices.md) · [Next](evidence-35b.md)

### Historical product API mirror verification

**Product API contract 5:**

- **Evidence:** `live.test.ts` binds the mirrored constant to `PRODUCT_API_CONTRACT_VERSION` in `crates/synapbench-security/src/product_api.rs` and parses every regenerated golden response; `events.test.ts` verifies `UI_CONTRACT_VERSION = 16`; the jsdom and Playwright live-workspace fixtures use `contract_version: 5`. The goal-binding boundary itself is recorded in the [product API contracts](../../../contracts/product-api-contracts.md) version 5 and [ADR 0109](../../../adr/0109-wp13-product-api-goal-binding.md).

**Product API contract 6:**

- **Evidence:** `live.test.ts` binds the mirrored constant to `PRODUCT_API_CONTRACT_VERSION` in `crates/synapbench-security/src/product_api.rs` and parses every regenerated golden response; `events.test.ts` verifies `UI_CONTRACT_VERSION = 17`; the jsdom and Playwright live-workspace fixtures use `contract_version: 6`. The pause boundary itself is recorded in the [product API contracts](../../../contracts/product-api-contracts.md) version 6 and [ADR 0113](../../../adr/0113-wp13-product-api-pause-route.md).

**Product API contract 7:**

- **Evidence:** `live.test.ts` binds the mirrored constant to `PRODUCT_API_CONTRACT_VERSION` in `crates/synapbench-security/src/product_api.rs` and parses every regenerated golden response; `events.test.ts` verifies `UI_CONTRACT_VERSION = 18`; the jsdom and Playwright live-workspace fixtures use `contract_version: 7`. The emergency-stop read/report boundary itself is recorded in the [product API contracts](../../../contracts/product-api-contracts.md) version 7 and [ADR 0114](../../../adr/0114-wp13-product-api-emergency-stop-report.md).

**Product API contract 8:**

- **Evidence:** `live.test.ts` binds the mirrored constant to `PRODUCT_API_CONTRACT_VERSION` in `crates/synapbench-security/src/product_api.rs` and parses every regenerated golden response; `events.test.ts` verifies `UI_CONTRACT_VERSION = 19`; the jsdom and Playwright live-workspace fixtures use `contract_version: 8`. The route-scope boundary itself is recorded in the [product API contracts](../../../contracts/product-api-contracts.md) version 8 and [ADR 0115](../../../adr/0115-wp13-product-api-route-scope-routes.md).

**Product API contract 9:**

- **Evidence:** `live.test.ts` binds the mirrored constant to `PRODUCT_API_CONTRACT_VERSION` in `crates/synapbench-security/src/product_api.rs` and parses every regenerated golden response; `events.test.ts` verifies `UI_CONTRACT_VERSION = 20`; the jsdom and Playwright live-workspace fixtures use `contract_version: 9`. The pin-approval boundary itself is recorded in the [product API contracts](../../../contracts/product-api-contracts.md) version 9 and [ADR 0117](../../../adr/0117-wp13-product-api-pin-approval.md). The live client does not call the contract-version-9 route-scope pin-approval flow or the route-scope set/clear routes; the model/effort scope selector and pin-approval UI stay carried forward.

**Product API contract 10:**

- **Evidence:** `live.test.ts` binds the mirrored constant to `PRODUCT_API_CONTRACT_VERSION` in `crates/synapbench-security/src/product_api.rs` and parses every regenerated golden response; `events.test.ts` verifies `UI_CONTRACT_VERSION = 22`; the jsdom and Playwright live-workspace fixtures use `contract_version: 10`. The quota-usage read boundary itself is recorded in the [product API contracts](../../../contracts/product-api-contracts.md) version 10 and [ADR 0119](../../../adr/0119-wp13-subscription-plan-quota-usage.md). The live client does not call the contract-version-10 project quota-usage read route; the subscription plan-quota usage display is fixture-backed and any live usage probe stays carried forward.

**Product API contract 11:**

- **Evidence:** the required-goal client mirror and the regenerated golden are recorded in the [interface contract](../../../contracts/interface-contracts.md) live write-enabled composer section and changelog version 23; `events.test.ts` verifies `UI_CONTRACT_VERSION = 23`; jsdom and Playwright live-workspace fixtures use `contract_version: 11` and cover the goal field, validation, confirmation goal text, exact request body, goal draft clearing and the malformed-draft alert.

Coverage and golden-capture records moved from the interface contract, grouped by the contract section they belonged to. Counts, versions and titles are as recorded at the time.

**Desktop wrapper, smoke and release measurement boundary**

- The headless Wayland output clamped the window in the shared task-views run (1005 × 1098 CSS px recorded there), while the refreshed optimization-view run recorded 1436 × 873 CSS px in all three runs (the clamp was not applied on that run).

**Shared task views**

- **Accessibility and parity coverage:** automated axe runs over all eight family × appearance themes for every task view after asserting the requested theme attributes are applied; the rendered contrast audit extends to the view selectors in both appearances across every palette; the keyboard walkthrough reaches the view switcher and activates a view by keyboard, and the task-view spec Tabs to a list row and selects a task with Enter; the 200 % zoom viewport checks assert no overflow and zero axe violations in every view; status-not-colour-alone checks scope status pills inside each task view container and dependency states inside the inspector task detail; all new Playwright test titles are critical in the flake policy.
  - The shared parity smoke driver carries eight task-view checks and nine ETA checks (75 total) exercised in WebKitGTK and Chromium.

**Knowledge management read-only view**

- **Accessibility and parity coverage:** Playwright covers the Knowledge view functional checks, keyboard-only switching with visible focus, 200 % zoom without overflow, per-theme axe across all eight family × appearance themes, layout-preset and scenario preservation, read-only boundaries and status never colour alone; the rendered contrast audit samples the knowledge selectors (`.sb-kn-status`, `.sb-kn-pill`, `.sb-kn-entry .sb-task-title`, `.sb-kn-layer h4`); all four new Playwright titles are critical in the flake policy. The shared parity smoke driver carries eight knowledge checks (83 total).

**Vault and credential metadata read-only view**

- **Accessibility and parity coverage:** Playwright covers the Vault view functional checks, keyboard-only switching with visible focus, 200 % zoom without overflow, reduced-motion checks with no active animations or transitions, per-theme axe across all eight family × appearance themes, layout-preset and scenario preservation, read-only boundaries and status never colour alone; the rendered contrast audit samples the vault selectors (`.sb-vault-status`, `.sb-vault-pill`, `.sb-vault-credential .sb-task-title`, `.sb-vault-section h4`); all five new Playwright titles are critical in the flake policy. The shared parity smoke driver carries eight vault checks (147 total).

**Extension registry and provenance read-only view**

- **Accessibility and parity coverage:** Playwright covers the Extensions view functional checks, keyboard-only switching with visible focus, 200 % zoom without overflow, reduced-motion checks with no active animations or transitions, per-theme axe across all eight family × appearance themes, layout-preset and scenario preservation, read-only boundaries and status never colour alone; the rendered contrast audit samples the extension selectors (`.sb-ext-status`, `.sb-ext-pill`, `.sb-extension .sb-task-title`, `.sb-ext-section h4`); all five new Playwright titles are critical in the flake policy. The shared parity smoke driver carries nine extension checks (156 total).

**Security dashboard read-only view**

- **Accessibility and parity coverage:** Playwright covers the Security view functional checks, keyboard-only switching with visible focus, 200 % zoom without overflow, reduced-motion checks with no active animations or transitions, per-theme axe across all eight family × appearance themes, layout-preset and scenario preservation, read-only boundaries and status never colour alone; the rendered contrast audit samples the security selectors (`.sb-sec-status`, `.sb-sec-pill`, `.sb-sec-entry .sb-task-title`, `.sb-sec-section h4`); all five new Playwright titles are critical in the flake policy. The shared parity smoke driver carries nine security checks (165 total).

**Analytics dashboard read-only view**

- **Accessibility and parity coverage:** Playwright covers the Analytics view functional checks, keyboard-only switching with visible focus, 200 % zoom without overflow, reduced-motion checks with no active animations or transitions, per-theme axe across all eight family × appearance themes, layout-preset and scenario preservation, read-only boundaries and status never colour alone; the rendered contrast audit samples the analytics selectors (`.sb-an-status`, `.sb-an-pill`, `.sb-an-metric .sb-task-title`, `.sb-an-section h4`); all five new Playwright titles are critical in the flake policy. The shared parity smoke driver carries nine analytics checks (174 total).

**Scheduler management read-only view**

- **Accessibility and parity coverage:** Playwright covers the Scheduler view functional checks, keyboard-only switching with visible focus, 200 % zoom without overflow, reduced-motion checks with no active animations or transitions, per-theme axe across all eight family × appearance themes, layout-preset and scenario preservation, read-only boundaries and status never colour alone; the rendered contrast audit samples the scheduler selectors (`.sb-sc-status`, `.sb-sc-status[data-truncated="true"]`, `.sb-sc-status[data-truncated="false"]`, `.sb-sc-pill`, `.sb-sc-trigger .sb-task-title`, `.sb-sc-section h4`); all five new Playwright titles are critical in the flake policy.
  - The shared parity smoke driver carries nine scheduler checks (183 total).

**Optimization management read-only view**

- **Accessibility and parity coverage:** Playwright covers the Optimization view functional checks, keyboard-only switching with visible focus, 200 % zoom without overflow, reduced-motion checks with no active animations or transitions, per-theme axe across all eight family × appearance themes, layout-preset and scenario preservation, read-only boundaries and status never colour alone; the rendered contrast audit samples the optimization selectors (`.sb-opt-status`, `.sb-opt-status[data-truncated="false"]`, `.sb-opt-mode`, `.sb-opt-pill`, `.sb-opt-proposal .sb-task-title`, `.sb-opt-section h4`); all five new Playwright titles are critical in the flake policy.
  - The shared parity smoke driver carries nine optimization checks (192 total).

**Orchestrator task views (graph, agents and goals)**

- **Accessibility and parity coverage:** keyboard-only switching and node, edge and task selection with visible focus, 200 % zoom without overflow, per-theme axe across all eight family × appearance themes, rendered contrast audit sampling `.sb-graph-layer h4`, `.sb-graph-endpoint code`, `.sb-dep-state`, `.sb-agent h4`, `.sb-agent .sb-task-title`, `.sb-goal-state`, `.sb-goal-head .sb-conv-kicker` and `.sb-goal-head h3`, status never colour alone (pills, edge dependency states and the goal state carry icons and text) and all four new Playwright titles critical in the flake policy. The shared parity smoke driver carries nine orchestrator checks (92 total).

**Activity office read-only view (WP17)**

- **Accessibility and parity coverage:** keyboard-only switching and worker selection with visible focus, 200 % zoom without overflow, per-theme axe across all eight family × appearance themes, rendered contrast audit sampling `.sb-office-floor`, `.sb-office-worker-id`, `.sb-office-state`, `.sb-office-bubble`, `.sb-office-drink`, `.sb-office-laptop`, `.sb-office-ambient`, `.sb-office-waiting-count`, `.sb-office-desk-label`, `.sb-office-task code`, `.sb-office-panel > h4` and the `.sb-office-worker` control boundary, status never colour alone (worker states and ambient indicators carry `aria-hidden` icons and text) and all six office Playwright titles critical in the flake policy (39 critical, 0 quarantined).
  - The shared parity smoke driver carries nine office checks (101 total).
  - The Rust-generated golden projections in `tests/fixtures/office-rust-golden.json` (eleven cases: question, coding, goal, eta, shared-waiting, delivery-cap, motion-verbs, effect-verbs, calling-verb, reconciling-slots, handover-verb) pin the TypeScript projector to the Rust projector and cover every worker state and every emitted bubble verb.

**Office controls and worker inspector (WP17)**

- **Accessibility and parity coverage:** automated axe across all eight family × appearance themes, rendered contrast audit sampling the new selectors (`.sb-office-motion-state`, `.sb-office-replay-status`, `.sb-worker-facts dt`, `.sb-worker-facts dd`, plus `.sb-office-motion-toggle` and `.sb-office-replay-select` control boundaries), keyboard-only switching and worker selection and activation of the view-only controls with visible focus, 200 % zoom without overflow and status never colour alone; two new critical Playwright titles (39 critical, 0 quarantined) and four new shared parity checks (101 total).

**App-wide achievements page and unlock notices (WP17)**

- **Accessibility and parity coverage:** automated axe across all eight family × appearance themes for the profile menu and the Achievements page, rendered contrast audit sampling the profile entry, unseen marker, menu summary, page goals, progress and timestamp text, interaction rows, toast and the menu/page/toast control boundaries, keyboard-only entry, page opening and close with visible focus, 200 % zoom without overflow and status never colour alone; five new critical Playwright titles (44 critical, 0 quarantined), nine new shared parity checks (110 total) and a dedicated achievements axe run in the shared driver.


[Continued](evidence-35b.md)
