# Superseded package summaries at 178cccd

Historical index entries, not current status. See the [roadmap](../roadmap.md).

Last reviewed: 2026-12-27. Accepted slices are fixture-backed unless a package records live evidence. The standing owner approval closes no package, gate or live-evidence gate.

## Roadmap rows

| Package | State | Open remainder |
|---|---|---|
| [WP00 Discovery](../packages/WP00-discovery.md) | Complete | — |
| [WP01 Foundation](../packages/WP01-foundation.md) | Complete | Remaining installation doctor checks (Round 23); remaining first-run steps (Round 25; `project new`/`profile new` terminal wizards accepted with fixture evidence; non-interactive and terminal `impkeeper setup` accepted with fixture evidence, review fixes not re-reviewed; `doctor.setup` check and the closing `doctor` run of `setup` accepted with fixture evidence; activation enforcement for a started setup accepted with fixture evidence; interactive start of the first-run wizard from a bare `impkeeper` accepted with fixture evidence; read-only setup progress route and live setup notice accepted with fixture evidence; optional provider step in the setup manifest accepted with fixture evidence; core setup step audit, resume and activation evidence (beta S1) accepted with fixture evidence; optional privacy and budget setup sections with safe skip defaults (beta S2) accepted with fixture evidence; remote-root refusal, indexing filters and the recorded empty extension default (beta S3) accepted with fixture evidence; effective autonomy and audited persistent overrides (slice 14, beta S4) accepted with fixture evidence, no production effect yet; guarded setup writes over the product API (slice 15, beta S5) accepted with fixture evidence; vault, owner-auth, route, consent and emergency-stop doctor checks (slice 16, beta S7) accepted with fixture evidence, [CI run 52450048850](https://github.com/Andre1Becker/ImpKeeper/actions/runs/52450048850)) |
| [WP02 Security and vault](../packages/WP02-security-vault.md) | Complete | Independent security review (Gate E); data classes and disclosure profiles (Q278, with WP03); emergency-stop follow-ups (live evidence and grant-store binding) |
| [WP03 Provider adapters](../packages/WP03-provider-adapters.md) | Complete (fixture scope; live smoke runs recorded) | Live evidence for changed routes; live plan-quota usage probe (Round 29); data classes (Q278, with WP02) |
| [WP04 Runtime and tools](../packages/WP04-runtime-tools.md) | Complete (fixture scope) | Real toolchain execution; steering invalidation on dispatch paths other than runner and service loop; live smoke evidence |
| [WP05 Orchestrator](../packages/WP05-orchestrator.md) | In progress | Production caller for Q275 reversible file changes (library-host only; policy and budget gate in place, ADR 0183); Goal ETA (Q253), attempt and slot ETA history; closure and Gate C |
| [WP06 Quota and failover](../packages/WP06-quota-failover.md) | In progress — all five scope items delivered | Live quota, billing and reset tests with real payloads; separately authorized paid fallback; WP15 review; closure and Gate C |
| [WP07 Context engine](../packages/WP07-context-engine.md) | In progress | Live provider, embedding, compression and ranking evidence; runner wiring and telemetry display of compression-compatibility signals (Round 26); WP15 review; closure and Gate C |
| [WP08 Knowledge and memory](../packages/WP08-knowledge-memory.md) | In progress | Live embedding and ranking evidence; WP09 integration; `experience` records (Q281); WP15 review; closure and Gate D |
| [WP09 Extension manager](../packages/WP09-extension-manager.md) | In progress — all five scope items delivered | real third-party execution, Git/registry fetching and SDKs; WP15 review; closure and Gate D |
| [WP10 Telemetry and analytics](../packages/WP10-telemetry-analytics.md) | In progress | Remaining event/trace instrumentation; Model Performance Registry; analytics beyond the first project-window read model (other dimensions and metrics, export/canary, UI/product API binding); scheduled and automatic retention, deletion of non-event telemetry tables |
| [WP11 Adaptive router](../packages/WP11-adaptive-router.md) | Planned — brief drafted | Rule baseline, empirical scoring and benchmarks after WP03/06/07/10; per-task model recommendation (Round 24) |
| [WP12 Interface](../packages/WP12-interface.md) | In progress | Live Workbench binding remainder: diffs in the live view; live management-view binding and controls; live vault unlock/lock; manual accessibility, keyboard and zoom checks; packaged installers; interface levels and contextual surfacing (Round 28); closure and Gate D |
| [WP13 Live UI and dashboards](../packages/WP13-live-ui-dashboards.md) | In progress | Live streaming/replay UI, management views and dashboards beyond the accepted slices; closure and Gate D; first-run setup views (beta S6) accepted with fixture evidence, CI 52439117583 (doctor report open) |
| [WP14 Self-optimization](../packages/WP14-self-optimization.md) | Planned — brief drafted | Proposals, regression detection, rollback; Suggest default |
| [WP15 Integration and release](../packages/WP15-integration-release.md) | In progress | End-to-end scenario suite; release contract and readiness matrix; independent security/architecture review; packaging, upgrade/restore; Hermes migration (Q135); disaster recovery and degraded modes (Q280) |
| [WP16 Mobile companion](../packages/WP16-mobile-companion.md) | Proposed — not implemented | Needs the versioned product API/event-stream contract; its planned re-authentication steps are withdrawn (Round 32) |
| [WP17 Activity office and achievements](../packages/WP17-activity-office-achievements.md) | In progress — four fixture slices accepted | Live integration and Android parity; later slices proposed |
| [WP18 Conversations](../packages/WP18-conversations.md) | In progress — slices 1–3 accepted with fixture evidence; slice 4a accepted with fixture evidence; slice 4b accepted with fixture evidence (tasks in chat done, model-initiated tools open; slice 5a task proposals accepted with fixture evidence, slice 5b (proposals in the chat window) accepted with fixture evidence, slice 5c (confirmed task results in chat) accepted with fixture evidence, H1a (chat tool request boundary) accepted with fixture evidence, H2 (one bound read requested by a reply) accepted with fixture evidence, H3 (approval, denial and confirmed result in the chat history) accepted with fixture evidence) | Next priority after the MVP (Round 33): lean projects and agent profiles, conversation core, chat window, tools and tasks in chat; then the first-run wizard (WP01) |

## Package directory

| Brief | State |
|---|---|
| [WP00 — Discovery](../packages/WP00-discovery.md) | Complete |
| [WP01 — Foundation](../packages/WP01-foundation.md) | Complete; Round 25 non-interactive and terminal `impkeeper setup` accepted with fixture evidence (review fixes not re-reviewed) the `doctor.setup` check and the `project new`/`profile new` terminal wizards likewise; activation enforcement (slice 6) accepted with fixture evidence; interactive start of the first-run wizard (slice 7) accepted with fixture evidence; core setup step audit, resume and activation evidence (slice 11, beta S1) accepted with fixture evidence; privacy and budget setup sections with safe skip defaults (slice 12, beta S2) accepted with fixture evidence; remote-root refusal, indexing filters and the recorded empty extension default (slice 13, beta S3) accepted with fixture evidence; effective autonomy and audited persistent overrides (slice 14, beta S4) accepted with fixture evidence, no production effect yet; guarded setup writes over the product API (slice 15, beta S5) accepted with fixture evidence; remaining doctor coverage (slice 16, beta S7) accepted with fixture evidence, [CI run 52450048850](https://github.com/Andre1Becker/ImpKeeper/actions/runs/52450048850) |
| [WP02 — Security and vault](../packages/WP02-security-vault.md) | Complete |
| [WP03 — Provider adapters](../packages/WP03-provider-adapters.md) | Complete (fixture scope; live smoke runs recorded) |
| [WP04 — Runtime and tools](../packages/WP04-runtime-tools.md) | Complete (fixture scope) |
| [WP05 — Orchestrator](../packages/WP05-orchestrator.md) | In progress |
| [WP06 — Quota and failover](../packages/WP06-quota-failover.md) | In progress — all five scope items delivered |
| [WP07 — Context engine](../packages/WP07-context-engine.md) | In progress |
| [WP08 — Knowledge and memory](../packages/WP08-knowledge-memory.md) | In progress |
| [WP09 — Extension manager](../packages/WP09-extension-manager.md) | In progress — all five scope items delivered |
| [WP10 — Telemetry and analytics](../packages/WP10-telemetry-analytics.md) | In progress |
| [WP11 — Adaptive router](../packages/WP11-adaptive-router.md) | Planned — brief drafted |
| [WP12 — Interface concepts and shared shell](../packages/WP12-interface.md) | In progress |
| [WP13 — Live UI and dashboards](../packages/WP13-live-ui-dashboards.md) | In progress — first-run setup views (beta S6) accepted with fixture evidence |
| [WP14 — Self-optimization](../packages/WP14-self-optimization.md) | Planned — brief drafted |
| [WP15 — Integration and release](../packages/WP15-integration-release.md) | In progress |
| [WP16 — Mobile companion](../packages/WP16-mobile-companion.md) | Proposed — not implemented |
| [WP17 — Activity office and achievements](../packages/WP17-activity-office-achievements.md) | In progress — four fixture slices accepted |
| [WP18 — Conversations (chat)](../packages/WP18-conversations.md) | In progress — slice 1 implemented; slice 2 accepted with fixture evidence; slice 3 accepted with fixture evidence; slice 4a accepted with fixture evidence; slice 4b accepted with fixture evidence (tasks in chat done, model-initiated tools open; slice 5a task proposals accepted with fixture evidence, slice 5b (proposals in the chat window) accepted with fixture evidence, slice 5c (confirmed task results in chat) accepted with fixture evidence, H2 (one bound read requested by a reply) accepted with fixture evidence, H3 (approval, denial and confirmed result in the chat history) accepted with fixture evidence) |

## Former template guidance

```markdown
One link per accepted slice into `evidence/WPxx-<slug>-slices.md`.

## Result
One link per slice result into the evidence file.
```

### Brief size rule

Keep the brief to the current state: a one- or two-sentence status with the open remainder, objective, scope, acceptance tests, budget and the proposed or in-progress slice. When a slice is accepted, move its proposal section and its result block verbatim to [`evidence/WPxx-<slug>-slices.md`](../packages/evidence/) under unchanged headings (so anchors keep their slugs), add one line each to `## Slice history` and `## Result` in the brief, and point inbound links at the evidence file. Changes, tests actually run, measurements, unresolved risks and next steps stay recorded in the evidence file; separate fixtures from live evidence and estimates from measurements.


## Former brief status lines

### WP01

- Status: Complete. Open remainder: Round 23 installation doctor: remaining checks from owning packages carried forward; Round 25 (Q296–Q311; profile templates deferred, Q307): non-interactive `impkeeper setup` with a durable setup record [accepted with fixture evidence; review fixes not re-reviewed](../packages/evidence/WP01/records-01.md#slice-2026-12-28--setup-record-and-non-interactive-impkeeper-setup-proposal); the [interactive `impkeeper setup` wizard](../packages/evidence/WP01/records-01.md#slice-2--interactive-impkeeper-setup-wizard-proposal) accepted likewise; the [`doctor.setup` check](../packages/evidence/WP01/records-01.md#slice-3--doctor-setup-check-proposal) accepted likewise; the [`project new`/`profile new` wizards](../packages/evidence/WP01/records-01.md#slice-4--project-new-and-profile-new-terminal-wizards-proposal) accepted likewise; the [closing `doctor` run](../packages/evidence/WP01/records-01.md#slice-5--closing-doctor-run-of-impkeeper-setup) accepted likewise; [activation enforcement](../packages/evidence/WP01/records-02.md#slice-6--activation-enforcement) accepted likewise; the [interactive start of the first-run wizard](../packages/evidence/WP01/records-02.md#slice-7--interactive-start-of-the-first-run-wizard) accepted likewise; [shared read-only first-run progress](../packages/evidence/WP01/records-02.md#slice-8--shared-first-run-progress) accepted with fixture evidence; browser route and UI open; [core setup step audit, resume and activation evidence](../packages/evidence/WP01/records-03.md#slice-11--interrupt-and-resume-evidence-for-the-core-setup-steps-beta-s1) (slice 11, beta S1) accepted with fixture evidence, [CI run 52368562401](https://github.com/Andre1Becker/ImpKeeper/actions/runs/52368562401); [privacy and budget setup sections](../packages/evidence/WP01/records-04.md#slice-12--privacy-and-budget-setup-sections-beta-s2) with safe skip defaults (slice 12, beta S2) accepted with fixture evidence, [CI run 52376834497](https://github.com/Andre1Becker/ImpKeeper/actions/runs/52376834497); [local root binding with remote-root refusal, profile copy and inheritance, indexing filters and extension default](../packages/evidence/WP01/records-04.md#slice-13--project-root-profile-inheritance-indexing-filters-and-extension-default-beta-s3) (slice 13, beta S3) accepted with fixture evidence, filters stored only, empty extension selection recorded and extension sections refused, [CI run 52399800342](https://github.com/Andre1Becker/ImpKeeper/actions/runs/52399800342). The local pre-push gate script (`scripts/pre-push.sh`) is recorded 2026-12-23 in the [slice evidence](../packages/evidence/WP01/evidence-01.md#local-pre-push-gate-script-scriptspre-pushsh). The full status history and per-slice evidence are in the [slice evidence](../packages/evidence/WP01/evidence-01.md#status-history). Effective project/profile autonomy and audited persistent overrides ([slice 14](../packages/evidence/WP01/records-05.md#slice-14--effective-projectprofile-autonomy-and-persistent-overrides-beta-s4), beta S4) accepted with fixture evidence, [CI run 52414363485](https://github.com/Andre1Becker/ImpKeeper/actions/runs/52414363485); no production effect yet. [Guarded setup review, step writes and activation over the product API](../packages/evidence/WP01/records-06.md#slice-15--guarded-setup-writes-review-and-activation-over-the-product-api-beta-s5) (slice 15, beta S5), sharing the CLI setup logic, accepted with fixture evidence, [CI run 52429874823](https://github.com/Andre1Becker/ImpKeeper/actions/runs/52429874823). Read-only doctor checks for vault, owner-authentication metadata, provider routes, provider consent and emergency stop ([slice 16](../packages/evidence/WP01/records-07.md#slice-16--remaining-read-only-doctor-coverage-beta-s7), beta S7) accepted with fixture evidence, [CI run 52450048850](https://github.com/Andre1Becker/ImpKeeper/actions/runs/52450048850).

### WP13

- Status: In progress. Open remainder: Live streaming/replay UI, management views and dashboards beyond the accepted slices; closure and Gate D. The first-run setup views (beta S6) are accepted: the live view renders resume, review, confirmed step writes, activation, a new project and profile and an optional jump to the task form (fixture and mocked-browser evidence, [CI run 52439117583](https://github.com/Andre1Becker/ImpKeeper/actions/runs/52439117583)). Status history and per-slice evidence are in the [slice evidence](../packages/evidence/WP13/evidence-01.md#status-history).

### WP18

- Status: in progress — slice 1 (projects and agent profiles) accepted with fixture evidence (CI 52168292320); slice 2 (conversation core) accepted with fixture evidence (CI 52177616022); slice 3 (chat window) accepted with fixture evidence (CI 52185801553); slice 4a (tasks from chat, backend) accepted with fixture evidence (CI 52194390241); slice 4b (tasks and approvals in chat) accepted with fixture evidence (CI 52199299506); model-initiated tools still open; slice 5a (task proposals, backend) accepted with fixture evidence (CI 52235184374); slice 5b (proposals in the chat window) accepted with fixture evidence (CI 52239385461); slice 5c (confirmed task results in chat) accepted with fixture evidence (CI 52243571974); slice 5d (confirmed results in the chat history) accepted with fixture evidence (CI 52252601860); one owner-run live chat run passed (2026-12-28); H1a (chat tool request boundary) accepted with fixture evidence (CI 52339855428); H2 (bound read through the task dispatcher) accepted with fixture evidence (CI 52351934815); H3 (approval, denial and confirmed result in the chat history) accepted with fixture evidence (CI 52360616517)

## Former evidence introductions

### WP01

Accepted and delivered slice proposals, per-slice results and the full status history, moved verbatim from the [WP01 brief](../packages/WP01-foundation.md) on 2026-12-22. The brief keeps the current status, objective, scope, acceptance tests, budget and open work; package state and open remainder are tracked in the [roadmap](../roadmap.md).

### WP02

Post-closure evidence for the [WP02 brief](../packages/WP02-security-vault.md). The package closed on 2026-12-16; its original result stays in the brief. This slice evidence is local and fixture-only, not live evidence.

### WP03

Accepted and delivered slice proposals, per-slice results and the full status history, moved verbatim from the [WP03 brief](../packages/WP03-provider-adapters.md) on 2026-12-22. The brief keeps the current status, objective, scope, acceptance tests, budget and open work; package state and open remainder are tracked in the [roadmap](../roadmap.md).

### WP04

Accepted and delivered slice proposals, per-slice results and the full status history, moved verbatim from the [WP04 brief](../packages/WP04-runtime-tools.md) on 2026-12-22. The brief keeps the current status, objective, scope, acceptance tests, budget and open work; package state and open remainder are tracked in the [roadmap](../roadmap.md).

### WP05

Accepted slice proposals, per-slice results and status history from the [WP05 brief](../packages/WP05-orchestrator.md). See the [roadmap](../roadmap.md) for open work.

### WP06

Accepted and delivered slice proposals, per-slice results and the full status history, moved verbatim from the [WP06 brief](../packages/WP06-quota-failover.md) on 2026-12-22. The brief keeps the current status, objective, scope, acceptance tests, budget and open work; package state and open remainder are tracked in the [roadmap](../roadmap.md).

### WP07

Accepted and delivered slice proposals, per-slice results and the full status history, moved verbatim from the [WP07 brief](../packages/WP07-context-engine.md) on 2026-12-22. The brief keeps the current status, objective, scope, acceptance tests, budget and open work; package state and open remainder are tracked in the [roadmap](../roadmap.md).

### WP08

Accepted and delivered slice proposals, per-slice results and the full status history, moved verbatim from the [WP08 brief](../packages/WP08-knowledge-memory.md) on 2026-12-22. The brief keeps the current status, objective, scope, acceptance tests, budget and open work; package state and open remainder are tracked in the [roadmap](../roadmap.md).

### WP09

Accepted and delivered slice proposals, per-slice results and the full status history, moved verbatim from the [WP09 brief](../packages/WP09-extension-manager.md) on 2026-12-22. The brief keeps the current status, objective, scope, acceptance tests, budget and open work; package state and open remainder are tracked in the [roadmap](../roadmap.md).

### WP10

Accepted and delivered slice proposals, per-slice results and the full status history, moved verbatim from the [WP10 brief](../packages/WP10-telemetry-analytics.md) on 2026-12-24. The brief keeps the current status, objective, scope, acceptance tests, budget and open work; package state and open remainder are tracked in the [roadmap](../roadmap.md). Separates fixture, build and live evidence; nothing here is a live result.

### WP12

Accepted and delivered slice proposals, per-slice results and the full status history, moved verbatim from the [WP12 brief](../packages/WP12-interface.md) on 2026-12-22. The brief keeps the current status, objective, scope, acceptance tests, budget and open work; package state and open remainder are tracked in the [roadmap](../roadmap.md).

### WP13

Accepted and delivered slice proposals, per-slice results and the full status history, moved verbatim from the [WP13 brief](../packages/WP13-live-ui-dashboards.md) on 2026-12-22. The brief keeps the current status, objective, scope, acceptance tests, budget and open work; package state and open remainder are tracked in the [roadmap](../roadmap.md).

### WP15

Accepted and delivered slice proposals, per-slice results and the full status history. The brief keeps the current status, objective, scope, acceptance tests, budget and open work; package state and open remainder are tracked in the [roadmap](../roadmap.md). Separates fixture, build, manual and live evidence; nothing here is a live result.

### WP17

Accepted and delivered slice proposals, per-slice results and the full status history, moved verbatim from the [WP17 brief](../packages/WP17-activity-office-achievements.md) on 2026-12-22. The brief keeps the current status, objective, scope, acceptance tests, budget and open work; package state and open remainder are tracked in the [roadmap](../roadmap.md).
