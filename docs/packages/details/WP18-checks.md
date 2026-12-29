# Acceptance tests

[WP18-conversations](../WP18-conversations.md)

## Acceptance tests

- A conversation and its history survive a browser reload and a service restart, and belong to exactly one project.
- A follow-up reply uses the earlier turns; cancel stops a running reply without losing stored history.
- A tool action from chat passes the same policy, approval, budget and emergency-stop checks as a task.
- Chat adds no permission beyond those of the project.
- Fixture evidence and live evidence are recorded separately; no live call happens without its own authorization.
