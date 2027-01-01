# WP01 — Foundation

- Status: Complete. Follow-ups: remaining installation checks (Round 23), deferred profile templates (Q307). Setup and doctor slices are fixture-backed.
- Dependencies: WP00 (complete, accepted 2026-12-16); WP10 event schema starts alongside this package; WP12 mockups may start after WP00 per the [roadmap](../roadmap.md)
- Reviewer: owner (Andre1Becker) for gate A; independent review for the event/migration contracts and CI gates before sign-off

## Package files

- [Objective, scope and budget](details/WP01-scope.md)
- [Acceptance tests](details/WP01-checks.md)
- [Slice 2026-12-28 — setup record and non-interactive `impkeeper setup` proposal; Slice 2 — interactive `impkeeper setup` wizard proposal; Slice 3 — doctor setup check proposal; Slice 4 — `project new` and `profile new` terminal wizards proposal; Slice 5 — closing `doctor` run of `impkeeper setup`](evidence/WP01/records-01.md)
- [Slice 6 — activation enforcement; Slice 7 — interactive start of the first-run wizard; Slice 8 — Shared first-run progress; Slice 9 — Setup progress route and live setup notice](evidence/WP01/records-02.md)
- [Slice 10 — provider step of the setup manifest; Slice 11 — interrupt and resume evidence for the core setup steps (beta S1)](evidence/WP01/records-03.md)
- [Slice 12 — privacy and budget setup sections (beta S2); Slice 13 — project root, profile inheritance, indexing filters and extension default (beta S3)](evidence/WP01/records-04.md)
- [Slice 14 — effective project/profile autonomy and persistent overrides (beta S4)](evidence/WP01/records-05.md)
- [Slice 15 — guarded setup writes, review and activation over the product API (beta S5)](evidence/WP01/records-06.md)
- [Slice 16 — remaining read-only doctor coverage (beta S7); Slice history; Result](evidence/WP01/records-07.md)
- [Slice 17 — doctor report route (beta S6), accepted](evidence/WP01/records-08.md)
- [Q6 — opt-in local maintainability report](evidence/WP01/records-09.md)
- [Result — U10 read-only doctor checks for extension integrity, FTS5, workers/MCP and asset compatibility with per-item gap analysis (beta U10 partial accepted; fixture evidence; doctor checks 14–17 delivered per doctor contract v1 and ADR 0217; asset version binding, package digest and record-only boundaries open)](evidence/WP01/records-10.md)
- [Slice 18 — task-bound shell dispatch applies the effective project/profile autonomy (beta S4 continued, partial accepted; later reached by the beta B3 headless `impkeeper task-dispatch shell` production caller, [WP04 records-05](evidence/WP04/records-05.md); no runner/serve/chat caller yet)](evidence/WP01/records-11.md)
- [Evidence by topic](evidence/WP01-foundation-slices.md)
