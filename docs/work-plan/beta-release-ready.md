# Beta Release Ready

**Linux beta: not ready.** Current implementation: C1 (wire Q275 reversible writes to a production caller; preview, fenced apply, undo and conflict refusal; checkpoint fork through serve), proposed. H4 needs an owner-authorized live trace; the proposal run does not qualify. B1 was pulled forward; its real provider terms stay open.

| Phase | IDs | Evidence so far |
|---|---|---|
| [1 Chat and setup](beta-chat-setup.md) | H1–4, S1–7 | Fixtures accepted: H1a, H2–3, S1–7. Gaps above. |
| [2 Dispatch and recovery](beta-dispatch.md) | B1–5, C1–8 | Fixtures accepted: B1, B2, B4; B3 partial. Rest open. |
| [3 Knowledge and routing](beta-routing.md) | D1–11 | Open |
| [4 Linux Workbench](beta-workbench.md) | U1–11 | Open |
| [5 Clients and optimization](beta-clients.md) | A1–5, O1–3, X1–2 | A1 required; rest conditional |
| [6 Release](beta-release.md) | R1–12 | Open; no Go |

Open means no phase exit recorded, not zero implementation. Slice acceptance is not release proof. See [rules and Go criteria](beta-rules.md) and [formal gates](../work-plan.md#delivery-sequence).
