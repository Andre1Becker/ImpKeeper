# WP18 — Conversations (chat)

- Status: Complete (slices 1–5 and H1a–H4 accepted, fixture evidence; H4 live trace recorded 2026-12-29). Open remainder: browser reload and cancel are fixture/e2e only; DeepSeek routes refuse confidential project data while `training_use = used` (Q278).
- Dependencies: WP01 setup and `project new`/`profile new` contract ([Round 25](../round-25-decisions.md)); WP02 policy, approvals and audit; WP03 provider routes; WP04 runtime and tools; WP05 orchestrator; WP12 shell; WP13 product API and event stream
- Reviewer: independent review per slice; owner acceptance under the standing approval

- Presentation dependency for WP12 integration: follow [Signature](details/WP12-signature.md) in Studio and Journal, preserving the same conversation, draft and scope. No change to the completed chat contract.

## Package files

- [Objective, scope and budget](details/WP18-scope.md)
- [Acceptance tests](details/WP18-checks.md)
- [Slice 1 proposal — lean projects and agent profiles; Slice 2 proposal — conversation core; Slice 3 proposal — chat window; Slice 4a proposal — tasks from a conversation (backend and contract); Slice 4b proposal — tasks and approvals in the chat window; Slice 5a proposal — a reply may propose a task (backend and contract)](evidence/WP18/chat-01.md)
- [Slice 5b proposal — task proposals in the chat window; Slice 5c proposal — confirmed task results in the chat window; Slice 5d proposal — confirmed task results in the chat history; H1a proposal — chat tool request boundary; H2 proposal — one bound read through the task dispatcher](evidence/WP18/chat-02.md)
- [H3 proposal — approval, denial and result in the chat history; H3 follow-up — a denial visible after a page reload (proposal and result)](evidence/WP18/chat-03.md)
- [H2 follow-up — quota recheck and configured impact budget before dispatch (proposal and result)](evidence/WP18/chat-04.md)
- [Slice history](evidence/WP18/records-01.md)
- [Result; Live evidence — chat proposal and follow-up (2026-12-28); H4 follow-up across restart, model change and project switch (2026-12-29)](evidence/WP18/records-02.md)
