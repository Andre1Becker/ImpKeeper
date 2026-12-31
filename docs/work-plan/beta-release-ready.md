# Beta Release Ready

**Linux beta: not ready.** Next implementation: U6 ([proposed 2026-12-31, partial](../packages/evidence/WP12/records-03.md): product API 32 preview route; composer UI binding open). U5 partial accepted 2026-12-31 with fixture/loopback evidence (analytics read route + live `LiveAnalytics` panel; context/compression/subagents/waits/ETA and UI export open). U4 partial accepted 2026-12-31 with fixture/loopback evidence (live quota-usage read binding; other families open). U3 partial accepted 2026-12-31 with fixture/loopback evidence (live vault lock/unlock; grant UI binding open). U2 partial accepted 2026-12-31 with fixture/loopback evidence (bounded redacted diff route; live-view replay open). U1 accepted 2026-12-31 with fixture/loopback evidence. H4 live trace recorded 2026-12-29 (Mistral; DeepSeek refuses confidential project data while `training_use = used`). B1 was pulled forward; its real provider terms stay open.

| Phase | IDs | Evidence so far |
|---|---|---|
| [1 Chat and setup](beta-chat-setup.md) | H1–4, S1–7 | [Exit review: blocked](beta-chat-setup.md#phase-exit-review). S1 activation boundary, S6 browser resume and H2 dispatch recheck accepted under standing approval; no phase exit recorded. |
| [2 Dispatch and recovery](beta-dispatch.md) | B1–5, C1–8 | Fixtures accepted: B1, B2, B4, C1, C4, C6; B3, C2 partial. Rest open. |
| [3 Knowledge and routing](beta-routing.md) | D1–11 | Fixtures accepted: D1–D3, D5–D7, D9–D11; D4 partial. |
| [4 Linux Workbench](beta-workbench.md) | U1–11 | Fixture/loopback accepted: U1; partial: U2–U5; U6 proposed partial (composer UI open); U7–U11 open. |
| [5 Clients and optimization](beta-clients.md) | A1–5, O1–3, X1–2 | A1 required; rest conditional |
| [6 Release](beta-release.md) | R1–12 | Open; no Go |

Open means no phase exit recorded, not zero implementation. Slice acceptance is not release proof. See [rules and Go criteria](beta-rules.md) and [formal gates](../work-plan.md#delivery-sequence).
