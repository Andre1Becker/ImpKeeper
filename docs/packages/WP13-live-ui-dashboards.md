# WP13 — Live UI and dashboards

- Status: In progress. Open: remaining [Workbench](../work-plan/beta-workbench.md) replay and second-device verification, grant issuance, device and policy controls, remaining management views and dashboards (context, compression, subagents, waits, export), closure and Gate D.
- Dependencies: WP01 event envelope, event types and signed replay cursor; WP02 remote boundary (per-device sessions, CSRF/Origin, allowed projects, TLS/local-socket modes, audit and redaction); WP05 task lifecycle, checkpoints, steering, approvals and recovery; WP06 quota/cost telemetry, provider limits and failover records; WP07 context/cache inspector contract and rotation records; WP08 knowledge read-model view contract; WP09 extension registry and telemetry boundaries; WP12 shared design system, shell structure, view contract and fixture-replay client; WP10 analytics and WP11 scoring for the analytics and optimization dashboards; WP14 for optimization proposals; WP16 consumes this package's versioned product API/event-stream contract (Round 14 Q219, Round 15 Q225).
- Reviewer: owner for scope and budget; independent security/data-integrity review before event-stream, approval and control slices are accepted; independent accessibility review before live UI slices are accepted.

- **Default template: [Signature](details/WP12-signature.md)** (Round 34 Q359). Bind live data and controls within the Agent OS mockup’s layout. Match Home, Inbox, Mission Control, Stats and the Studio inspector; do not introduce a separate live dashboard shell.

## Package files

- [Objective, scope and budget](details/WP13-scope.md)
- [Acceptance tests](details/WP13-checks.md)
- [Slice proposal — first-run setup views in the live view (beta S6); Slice history; Cross-package slices](evidence/WP13/records-01.md)
- [Result](evidence/WP13/records-02.md)
- [Accepted slice — doctor report in the live setup view (beta S6)](evidence/WP13/records-03.md)
- [Cross-link — U10 doctor asset compatibility check (beta U10 partial accepted; WP01 lead; no contract-version binding or desktop check)](evidence/WP01/records-10.md)
- [Accepted slice — first-connect resume against a loopback service (beta S6)](evidence/WP13/records-04.md)
- [Accepted slice — U1 replay gaps on disconnect, cursor expiry and revocation (beta U1; fixture/loopback evidence)](evidence/WP13/records-05.md)
- [Accepted partial — U3 live vault lock/unlock controls with masking, confirmation, audit and refused revoked sessions (beta U3; fixture/loopback)](evidence/WP13/records-06.md)
- [Accepted partial — U4 quota-usage read-only panel with golden capture and per-family gap analysis (beta U4; fixture/loopback; other families open)](evidence/WP13/records-07.md)
- [Accepted partial — U5 analytics read route and inspector binding with per-surface gap analysis (beta U5; WP13 lead)](evidence/WP13/records-08.md)
- [Accepted partial — U5 continued task ETA read route and live ETA inspector (beta U5; WP13 lead; context/compression/subagents/waits/UI export open)](evidence/WP13/records-09.md)
- [Accepted partial — U4 continued project autonomy override route and live panel with `expected_version` stale refusal (beta U4; WP13 lead; other families open)](evidence/WP13/records-10.md)
- [Accepted partial — U3 grants route/panel (beta U3; fixture/loopback; issuance open)](evidence/WP13/records-11.md)
- [Cross-link — U6 recommendation preview route (beta U6 partial accepted; WP12 lead; composer binding: [records-05](evidence/WP12/records-05.md))](evidence/WP12/records-03.md)
- [Cross-link — U2 bounded redacted file-change diffs (beta U2 partial accepted; WP04 lead; product API read shape, live-view replay open)](evidence/WP04/records-03.md)
- [Cross-link — U2 continued: file-change task event and live-view diff replay (beta U2 partial accepted; WP04 lead; metadata event, on-demand diff preview)](evidence/WP04/records-04.md)
- [Cross-link — WP10 D6 analytics dimensions and redacted export (accepted with fixture evidence)](evidence/WP10/records-05.md)
- [Cross-link — WP11 D11 per-task advisory recommendation record and preview (accepted with fixture evidence)](evidence/WP11/records-03.md#result-accepted-with-fixture-evidence)
- [Evidence by topic](evidence/WP13-live-ui-dashboards-slices.md)
