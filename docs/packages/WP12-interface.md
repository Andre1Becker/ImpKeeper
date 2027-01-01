# WP12 — Interface concepts and shared shell

- Status: In progress. Open remainder: Live Workbench binding remainder (diffs in the live view); live management-view binding and controls; grant UI binding (interactive grants); manual accessibility, keyboard and zoom checks; packaged installers; Signature layout parity (navigation rail and screens, pink accent, pin/mute, plop motion), remaining contextual surfacing and live-view Signature binding (Rounds 28 and 34); closure and Gate D. Live vault unlock/lock is bound live under beta U3 ([records-06](evidence/WP13/records-06.md)). Status history and per-slice evidence are in the [slice evidence](evidence/WP12/evidence-01.md#status-history).
- Dependencies: WP00 accepted for concepts; WP01 contracts for the shell. The [work plan](../work-plan.md#delivery-sequence) allows design alongside WP05.
- Reviewer: project owner for scope and visual choice; independent accessibility and authorization review before shell acceptance.

- **Default template: [Signature](details/WP12-signature.md)** (Round 34 Q359). Closely reproduce the Agent OS mockup’s layout, hierarchy, navigation, spacing and visual identity in the shared web and desktop shell. This is a layout requirement, not a palette change.

## Package files

- [Objective, scope and budget](details/WP12-scope.md)
- [Acceptance tests](details/WP12-checks.md)
- [Slice history](evidence/WP12/records-01.md)
- [Result](evidence/WP12/records-02.md)
- [Evidence by topic](evidence/WP12-interface-slices.md)
- [Cross-link — U1 replay gaps on disconnect, cursor expiry and revocation (beta U1; WP13 lead, accepted with fixture/loopback evidence)](evidence/WP13/records-05.md)
- [Cross-link — live vault lock/unlock controls with masking, confirmation, audit and revoked-session refusal (beta U3 partial accepted; live vault lock/unlock, grants binding open)](evidence/WP13/records-06.md)
- [Cross-link — U4 live quota-usage read-only panel and management binding gap analysis (beta U4 partial accepted; live quota-usage read panel delivered, management writes and stale-write tokens open)](evidence/WP13/records-07.md)
- [Cross-link — U5 live analytics read route and inspector binding with per-surface gap analysis (beta U5 partial accepted; WP13 lead, interface mirror only; context/compression/subagent/wait/ETA surfaces and UI export open)](evidence/WP13/records-08.md)
- [Cross-link — U5 continued task ETA read route and live ETA inspector with per-surface gap analysis (beta U5 partial accepted; WP13 lead, interface mirror only, 2027-01-01)](evidence/WP13/records-09.md)
- [Cross-link — U4 continued project autonomy override management route and live panel with per-family gap analysis (beta U4 partial; WP13 lead, interface mirror only, accepted 2027-01-01)](evidence/WP13/records-10.md)
- [Cross-link — U3 continued interactive grants read route and live panel with per-item gap analysis (beta U3 partial; WP13 lead, interface mirror only, accepted 2027-01-01)](evidence/WP13/records-11.md)
- [Result — U6 per-task advisory recommendation preview route with per-item gap analysis (beta U6 partial accepted; WP12 lead; product API contract-version-32 preview route delivered, composer UI binding open)](evidence/WP12/records-03.md)
- [Result — U8 Signature default template, Settings → Layout visible elements and contextual surfacing with per-item gap analysis (beta U8 partial accepted; fixture/loopback evidence; Signature default template, visible elements with restore defaults and fail-closed stored state, persistent safety bar and bounded changed-files contextual surfacing delivered per interface contract 66; full Agent OS layout parity, pin/mute, plop motion and remaining surfacing open)](evidence/WP12/records-04.md)
- [Accepted partial slice — U6 continued: composer binding of the recommendation preview with per-item gap analysis (beta U6 partial accepted with fixture/loopback evidence; composer model/effort fields, preview display, explicit accept/override; candidate catalog route and submission capture open)](evidence/WP12/records-05.md)
- [Cross-link — U2 bounded redacted file-change diffs in the service (beta U2 partial accepted; WP04 lead, interface mirror only, live-view diff replay open)](evidence/WP04/records-03.md)
- [Cross-link — U2 continued: file-change task event and live-view diff replay (beta U2; WP04 lead, interface contract 71 and orchestrator contract 55, proposed)](evidence/WP04/records-04.md)
