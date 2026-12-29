# MVP acceptance scenario

[work-plan](../work-plan.md)

## MVP acceptance scenario — recover a coding task remotely

The demonstration was [accepted on 2026-12-27 with stated limits](../packages/evidence/WP15/evidence-04.md#mvp-demonstration-acceptance-2026-12-27); the [MVP task list](../mvp-task-list.md) has no open MVP item. This closes no package or gate. The scenario stays as the reference for reruns.

Demonstration: ask the runtime to identify a failing test in a fixture project and cite the relevant line. Allow one read-only tool to inspect a saved test report. This exercises the full recovery path without granting shell access or modifying a real project.

1. Submit the task in project A. Show its ID and progress in the live UI. Deny a request for project B's report and keep its canary out of model input, events and exports.
2. Use an officially supported route to provider A. Record the approved tool result and checkpoint. Close the UI and restart the service after the checkpoint.
3. Inject a documented quota error at the adapter boundary on continuation. Resume the same task through authorized provider B without repeating the completed call. Separately deny fallback and verify the task waits without spending.
4. From a second device, authenticate over TLS to the headless service, reconnect to the same task and replay events. Verify one completed tool call, one final answer citing the correct line and no lost progress. Compare the trace with an uninterrupted run. Label the injected failure separately from live provider evidence.
5. Deny anonymous and revoked clients access to tasks, controls and event streams. Disconnect the remote browser during a running task and verify progress continues. Record the setup procedure and results. A localhost-only demonstration cannot pass the MVP gate.

**Pass condition:** retain a reproducible fixture, expected answer, redacted trace, restart procedure, denial results and usage report. Both providers need authorized live smoke evidence; offline fixtures alone demonstrate only the control flow. If either account is unavailable, report the gap rather than lowering the gate.
