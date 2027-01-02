# Beta Release Ready

**Linux beta: not ready.** Next action: FT-02 (four provider routes via the runner). B3 deferred. Accepted partial (fixtures): FT-01 [WP05 records-06](../packages/evidence/WP05/records-06.md), [slice 8](../packages/evidence/WP04/records-11.md) browser/dry-run task scope, [slice 7](../packages/evidence/WP04/records-10.md) resident memory, [slice 6](../packages/evidence/WP04/records-09.md) external stdio MCP, [slice 5](../packages/evidence/WP04/records-08.md) real host toolchain, [slice 4](../packages/evidence/WP04/records-07.md) worker limits and lease expiry, [slice 3](../packages/evidence/WP04/records-06.md) steering/impact gating, the [task-dispatch caller](../packages/evidence/WP04/records-05.md), [S4](beta-chat-setup.md) partial/continued ([record](../packages/evidence/WP01/records-11.md)), U2 diff replay ([record](../packages/evidence/WP04/records-04.md)).

| Phase | IDs | Evidence so far |
|---|---|---|
| [1 Chat and setup](beta-chat-setup.md) | H1–4, S1–7 | [Exit review: blocked](beta-chat-setup.md#phase-exit-review). S1 activation boundary, S6 browser resume, H2 dispatch recheck accepted; no phase exit recorded. |
| [2 Dispatch and recovery](beta-dispatch.md) | B1–5, C1–8 | Fixtures accepted: B1, B2, B4, C1, C4, C6; B3, C2 partial. Live provider terms and remaining checks open. |
| [3 Knowledge and routing](beta-routing.md) | D1–11 | Fixtures accepted: D1–D3, D5–D7, D9–D11; D4 partial; D8 benchmark open. |
| [4 Linux Workbench](beta-workbench.md) | U1–11 | Fixture/loopback accepted: U1; partial: U2–U6 (U2 diff replay, U3 vault + grants, U4 quota + autonomy, U5 analytics + ETA), U8, U10; U7, U9, U11 open. |
| [5 Clients and optimization](beta-clients.md) | A1–5, O1–3, X1–2 | A1 required; rest conditional |
| [6 Release](beta-release.md) | R1–12 | Open; no Go |

Open means no phase exit recorded, not zero implementation. Slice acceptance is not release proof. See [rules and Go criteria](beta-rules.md) and [formal gates](../work-plan.md#delivery-sequence).
