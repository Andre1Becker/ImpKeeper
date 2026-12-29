# Scope and budget

[WP12-interface](../WP12-interface.md)

## Objective and non-goals

Compare three ways to work on the same task before choosing a default. [Round 9, Q165](../../round-9-decisions.md) names the concepts. Focus keeps the conversation central and reveals details on demand. Workbench puts the file diff beside the conversation at the cost of reading width. Control Center makes dependencies and blockers visible at the cost of more competing information. The owner selected Workbench after the comparison.

This slice ends with a comparison and owner decision. No product shell, live integrations, real approvals, remote terminal, telemetry or WP13 implementation.

## Scope

Use `prototypes/wp12/` for local interactive mockups, shared sample data and tests. Limit documentation edits to this brief, the package index, roadmap and work plan. Use local HTML, CSS and JavaScript, a loopback server, browser developer tools, local accessibility checks and Git. No external resources or credentials.

Before splitting work, agree on one fixture model: active project, conversation, task, visible events, changed files, approval state and agent dependencies. Keep layout state separate. Switching views must preserve the scenario and its authority; reset explicitly restores the starting fixture. Label simulation throughout. Use one component set, not three applications ([ADR 0008](../../adr/0008-workspace-presets.md)).

## Budget

Approved cap for the concept slice: 6 agent-hours, €0 external spend, local fixtures only. Stop for review at the cap or if external access is needed. Record elapsed time, token use if available, costs and untested checks with results.
