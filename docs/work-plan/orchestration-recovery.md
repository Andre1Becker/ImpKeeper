# Orchestration and recovery acceptance checks

Part of the [SynapBench work plan](../work-plan.md).

Apply [Round 5](../round-5-decisions.md) to work that spans sessions, attempts and workers; [Round 12](../round-12-decisions.md) adds unbounded waits for model clarification questions. These are planned tests, not execution results.

- WP00/WP01: Interrupt a fixture service after a simulated remote effect succeeds but before local confirmation. Prove a single effect after recovery. Withhold authoritative read-back and require reconciliation without blind replay. Verify state and event history agree.
- WP04/WP05: Reject a cycle, isolate optional failures, join parallel branches and enforce delegation depth, budget and concurrency. Race two writers against the same file and retain both changes for conflict review. Reject a success claim without evidence.
- WP05/WP06: Restart with eligible, paused, stopped, cancelled and blocked tasks. Test each wait reason, stale leases, expired approvals and revoked grants. Verify only eligible work resumes. Steer during execution and invalidate only affected steps and approvals.
- WP05/WP07: Rotate sessions and change providers mid-task. Verify task identity, evidence and pending effects survive. Test a retry and fresh attempt without repeating confirmed operations.
- WP05/WP10: Use a simulated clock and synthetic events to test duplicate triggers, daylight-saving transitions, missed runs, deadlines and cancellation. Verify no idle model calls. Compare a healthy long build with repeated identical failures and enforce a bounded stop.
- WP05/WP13 (Round 12): Pose a clarification question from a fixture model and advance the injected clock past any configured timeout. Verify the task stays in the persisted waiting-input state across restart and disconnect with no automatic timeout, default answer, denial or inferred approval, and resumes only on an owner answer, steer or cancel. Advance the same clock on an approval request to verify its fail-closed expiry is unchanged.
- WP13/WP15: With emergency stop active, restart the service and host. Confirm no task, schedule or model call starts. Release as owner, select one eligible task and verify all others remain halted. Compare the recovery report with the journal.
