# Round 33 — Chat as the central surface

On 2026-12-27 the owner noted that there is no chat window and that it should be the central means of communication in projects and agent profiles. The repository planned only parts: a quiet chat as design goal (project brief), the presentation level "Chat" ([Round 28](round-28-decisions.md)) and a composer that submits or steers tasks (WP12/WP13). No plan covered a persistent conversation with model replies and follow-ups. The owner accepted all recommendations ("Alles Empfehlung"). No implementation, live call, spend or schedule is authorized by this round.

| Question | Source | Decision |
|---|---|---|
| Q351 | Accepted recommendation | **Conversations and tasks.** A project has several persistent conversations. A conversation can start tasks, and their progress appears in its history. |
| Q352 | Accepted recommendation | **Profiles and scope.** The agent profile supplies persona, model and permissions. Every conversation belongs to exactly one project; there are no conversations without a project for now. |
| Q353 | Accepted recommendation | **Tools.** Chat may read and act within the project's permissions. Approvals appear in the conversation history. |
| Q354 | Accepted recommendation | **First stage.** Text with streamed replies, stored history, model choice and cancel. Attachments, branching and voice come later. |
| Q355 | Accepted recommendation | **Order.** First a lean create-and-select for projects and agent profiles, then chat, then the full first-run wizard ([Round 25](round-25-decisions.md)). |

## Planned acceptance checks (not results)

- A conversation and its history survive a browser reload and a service restart, and belong to one project.
- A follow-up reply uses the earlier turns; cancel stops a running reply without losing the stored history.
- A tool action from chat passes the same policy, approval, budget and emergency-stop checks as a task.
- Chat adds no permission beyond those of the project.
