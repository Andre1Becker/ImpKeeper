# WP00 — Discovery and ADRs

- Status: complete — owner accepted item 3 decision review and ADRs 0010–0013 on 2026-12-16; WP01 not started
- Dependencies: none
- Reviewer: owner (Andre1Becker) for gate A; independent review before stack confirmation

## Objective and non-goals

Establish cited evidence for provider capabilities and permissions, reference-project reuse and licensing, the threat model, and the technical feasibility of the proposed stack before any implementation package starts.

Non-goals: production code, live provider accounts or credentials, paid calls, remote deployment, real devices, or binding stack decisions before the prototypes and decision review complete.

## Scope

Allowed files: `docs/discovery/`, `docs/adr/`, `docs/packages/`, and disposable experiment code under `spikes/`.

Allowed tools: public web search and primary-source retrieval, local read/write tools, local disposable runtimes and fixtures. No live accounts, no provider credentials, no spending, no remote deployment, no installation of packages outside local spikes.

Public contracts to agree before parallel work: none yet; prototype interfaces (adapter contract, checkpoint/event schema, policy boundary) are recorded in their own discovery notes before 2a–2f start.

## Acceptance tests

Per `docs/work-plan.md`:

- 1a Provider matrix: covers OpenAI, Anthropic, Gemini, Mistral, Kimi and DeepSeek, Ollama, compatible endpoints and Laya/Jev decision routes; dated sources for API, CLI, third-party authentication rights, refresh, streaming, tools, structured output, usage, limits, resets and terms; separates experimental Gemini account access from API keys; distinguishes observed behavior, support, permission and unknowns; shortlists two eligible generative routes.
- 1b Reuse and license matrix: upstream source and revision, license, obligations and useful interfaces for Headroom, RTK, Hermes, LiteLLM, OpenCode, Laya, Paperclip and OpenClaw; recommends reuse, independent implementation or deferral; blocks uncertain reuse.
- 1c Threat model: maps project, UI, service, provider, tool and credential boundaries; names a control and a negative test for each risk; covers malicious tool output, secret exposure, cross-project reads, remote access and duplicate effects.
- 2a–2f prototypes: runnable and observed, with commands and results under `spikes/`.
- 3 Decision review: compares the Round 2 direction with observed results and records ADRs.

## Budget

Recorded 2026-12-16 before execution, using the owner's recommended defaults (clarify request timed out without an answer):

- Time: cap of about 6 agent-hours of discovery work.
- Cost: €0; no paid calls, no live provider accounts, no credentials.
- Environment: public primary sources and local files only; network access limited to public documentation retrieval; no remote deployment or live services.
- Actual usage will be recorded per package in the Result section; estimates are labelled separately.

## Result

### 2026-12-20 — live-evidence prerequisites recorded (owner answers)

- **Owner decisions:** [Round 20](../round-20-decisions.md) Q262–Q268 with the currency amendment Q269 records the mixed live-test ceilings (API-key routes 10 billing-currency units total, 2 per run, abort at 80 % — currency-neutral, not EUR; subscription/OAuth routes plan quota only, at most one live smoke run per day), the authorized live routes (OpenAI subscription, Anthropic subscription, DeepSeek API key), the Hermes-style ADR 0009 experimental harness-emulation OAuth route for the two subscriptions, the same-LAN TLS second device for the MVP, a fresh independent agent review as interim evidence with an external human reviewer before Gate E, and owner-performed manual checks on this Linux desktop with Linux-first packaging.
- **Resolved carry-forward:** the explicit live-test cost ceiling and the account confirmation required before any live smoke/spend are recorded. No live test was executed by this record and no package closure or gate changes.
- **Still open:** live smoke execution on the authorized routes under the recorded ceilings, the MVP remote scenario on the LAN device, the fresh independent agent review, the external human review and the manual accessibility checks/Linux packaging.

### 2026-12-16 — owner accepted item 3 decision review; WP00 complete

- **Owner decision:** accepted [3-decision-review.md](../discovery/3-decision-review.md) and ADRs [0010](../adr/0010-worker-isolation-fail-closed.md)–[0013](../adr/0013-third-party-reuse-boundaries.md) as recorded in the review request.
- **Stack:** Round 2 direction confirmed for WP01 briefing; no stack element was rejected. Exceptions/trade-offs live in ADRs 0010–0013 (fail-closed Linux worker isolation without containers; Rust/SQLite core with optional workers and system WebKitGTK for desktop; release resource measurements before desktop footprint claims; reuse limited to licence-clear, runtime-fit components).
- **WP00 acceptance:** items 1a–1c, 2a–2f and 3 are complete; WP00 is marked complete. This closes discovery only — WP01+ remains unauthorized until its brief exists, and no live accounts, credentials, paid calls or remote deployment are authorized.
- **Open carry-forward:** explicit live-test cost ceiling before any live smoke/spend; WP01 brief and CI gates; WP02 OS sandbox/vault/remote gates; WP12 UI stack/editor/resource gates.
- **Usage:** under 30 minutes wall-clock for the decision review and acceptance; €0; within the confirmed ~6 agent-hour discovery cap.

Next: create the WP01 brief from the template, then start WP01 in dependency order. Before any live smoke test, record an explicit cost ceiling.

### 2026-12-16 — item 3 decision review drafted (awaiting owner acceptance)

Compared the [Round 2 direction](../round-2-decisions.md) Q12–Q21 with the owner-confirmed 1a–1c findings and 2a–2f fixture results in [3-decision-review.md](../discovery/3-decision-review.md):

- **Verdict:** no Round 2 stack element was rejected. Q16 atomic state/events, Q18 setup-mode refusals/enrollment/revocation and the core of Q21 privacy behavior are validated in fixture scope; Q12 Rust core, Q13 OS worker isolation, Q17 real remote device/TLS chain, Q19 proposed React UI stack and release resource measurements remain unverified gates.
- **Exceptions/trade-offs recorded as proposed ADRs (effective on owner acceptance):** [ADR 0010](../adr/0010-worker-isolation-fail-closed.md) fail-closed Linux worker isolation without a container dependency; [ADR 0011](../adr/0011-runtime-dependency-budget.md) mandatory runtime dependency boundaries (Rust/SQLite core, WebKitGTK desktop, build/test/optional workers not mandatory); [ADR 0012](../adr/0012-ui-resource-measurement.md) release resource measurement before desktop footprint claims and deferred editor choice; [ADR 0013](../adr/0013-third-party-reuse-boundaries.md) reuse limited to licence-clear, runtime-fit components with blocked items excluded.
- **Checks run:** re-ran spikes 2a–2e before writing: 7/7, 19/19, 13/13, 6/6 groups and 7/7 passed, reproducing committed `observed-results.json`. 2f was not re-run (Wayland/Tauri build environment); its recorded 2026-12-16 fixture run remains the source.
- **Usage:** under 30 minutes wall-clock for this review; cost €0; still within the confirmed ~6 agent-hour discovery cap.
- **Blockers:** owner acceptance of item 3 (including ADRs 0010–0013) is required before WP00 completion and WP01 briefing. An explicit cost ceiling is still required before any live smoke test/spend.
- **Status:** WP00 remains **in progress**; no WP01+ implementation is authorized.

Next: owner acceptance/corrections of the item 3 decision review, then WP01 briefing and record of an explicit live-test cost ceiling.

### 2026-12-16 — owner review of discovery and prototypes

Owner answers recorded during the review request:

- **1a–1c drafts and 2a–2f fixture results:** confirmed as the basis for the WP00 decision review (item 3).
- **Budget defaults:** confirmed unchanged (~6 agent-hours, €0, no live accounts or credentials).
- **MVP generative routes:** both shortlisted routes are authorized as the two eligible generative routes — **OpenAI official API key / SIWC OSS** and **Anthropic official API key** (experimental routes remain opt-in per ADR 0009; no live calls are authorized by WP00).
- **Live smoke accounts:** all accounts that are available may be used once live testing is separately authorized; an **explicit cost ceiling is still missing** and must be recorded before any live test/spend.
- WP00 remains **in progress** pending the item 3 decision review; no WP01+ implementation is authorized, and no live accounts, credentials, paid calls or remote deployment are authorized by this confirmation.

Next: execute WP00 item 3 (compare Round 2 direction with observed results, record exceptions/trade-offs/ADRs, obtain acceptance).

### 2026-12-16 — prototype items 2a–2f completed (fixture evidence)

Contracts were recorded in [2-prototype-contracts.md](../discovery/2-prototype-contracts.md) before implementation. All six prototypes ran locally with synthetic fixtures only and published commands, observed results and limits under `spikes/`; summary in [2-prototype-results.md](../discovery/2-prototype-results.md):

- **2a Recovery** (`spikes/2a-recovery-prototype/`): 7/7 scenarios passed; atomic checkpoint+event rollback/commit, journal prepared/dispatched/confirm crash points, single effect row, read-back reconciliation, `uncertain`/owner decision with zero automatic retries.
- **2b Provider** (`spikes/2b-provider-prototype/`): 19/19 checks; OpenAI-style and Anthropic-style fixture adapters normalized streaming, tool call, 429 with/without reset, quota exhaustion, malformed, disconnect, auth canary sanitization and timeout; paid fallback denied.
- **2c Isolation** (`spikes/2c-isolation-prototype/`): 13/13 checks; traversal/absolute/symlink/hardlink/foreign artifact/credential denials, broker injection/expiry/revocation/lock, fail-closed redaction, zero canary hits in DB/WAL/export/log.
- **2d Storage/replay** (`spikes/2d-storage-replay/`): 6 check groups; 12 crash points around commit, integrity/WAL, online backup/restore, signed cursor replay without gaps/duplicates, tampered/cross-project/future rejection, retention resync.
- **2e Deployment/privacy** (`spikes/2e-deployment-privacy/`): 7 checks across local, LAN, private-network and HTTPS-reverse-proxy modes; startup refusals, unix socket `0600`, TLS, one-time enrollment, revocation closing SSE, fake-clock expiry, critical reauth, proxy-header trust and zero outbound connections. Real second-device verification remains deferred to the MVP per the work plan.
- **2f UI feasibility** (`spikes/2f-ui-feasibility/`): same Vite fixture in Chromium 159 and real Tauri 2/WebKitGTK 2.54.3 debug build, 3 runs each, zero errors; virtualized 20k list, highlighting, diff, resize, shortcuts, xterm and Monaco vs CodeMirror timings recorded (e.g. Monaco mount 42.5/62 ms, setValue 3.9/8 ms; xterm 2k lines 27/55 ms). Caveats: debug/compositing-disabled Tauri, synthetic input, bundle per editor not isolated.

Evidence method: local disposable fixtures, loopback TLS test certs, fake clock/IDs and generated assets; no live accounts, credentials, paid calls or remote deployment. Actual usage roughly one hour of wall-clock work (including dependency/build setup) against the ~6 agent-hour cap; cost €0. Measurements above are fixture-only timings on this host, not product benchmarks.

Status: **awaiting owner review of 1a–1c and 2a–2f, then decision review item 3.** Open questions for the owner: confirm/correct 1a–1c findings, confirm authorized OpenAI/Anthropic accounts and cost ceilings before any live smoke test, and confirm or correct the recorded budget defaults. No WP01+ work is authorized.

Next: owner review, then item 3 decision review (compare Round 2 direction with observed results, record ADR exceptions/trade-offs).

### 2026-12-16 — items 1a–1c drafted

Completed first-pass deliverables under `docs/discovery/`:

- [1a Provider matrix](../discovery/1a-provider-matrix.md): eleven routes covered with dated primary sources; OpenAI official API key/SIWC open-source token-sharing and Anthropic API key shortlisted as the two eligible generative MVP routes; Google AI Ultra plan pilot restricted to seven listed agents; harness-emulation OAuth evidenced by local TokenAppMobile and accepted as an opt-in experimental route by owner decision (ADR 0009).
- [1b Reuse and license matrix](../discovery/1b-reuse-license-matrix.md): eight reference projects with pinned revisions, licenses, obligations, recommendations and six blocked/uncertain reuse items.
- [1c Threat model](../discovery/1c-threat-model.md): nine trust boundaries, 14 assets, 55 risks with controls and fail-closed negative tests, synthetic fixture catalogue F1–F8, package coverage and 12 residual risks.

Evidence method: documentation and public primary-source review only; no live accounts, credentials or paid calls. Actual usage roughly 20 minutes wall-clock and public web queries, well inside the ~6 agent-hour cap. No measurements beyond source retrieval were produced; cost remained €0.

Status: awaiting owner review before prototypes 2a–2f. Open question for the owner: confirm authorized OpenAI/Anthropic accounts and cost ceilings before any live smoke test, and confirm/correct the budget defaults recorded above.

Next: review 1a–1c, then run prototypes 2a–2f constrained by the 1c controls and fixture catalogue, followed by decision review item 3.
