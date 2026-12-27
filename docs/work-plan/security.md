# Security acceptance checks

Part of the [ImpKeeper work plan](../work-plan.md).

Apply [Round 4](../round-4-decisions.md) across the entire execution path. These checks are planned, not completed.

- WP00/WP02: Compare Linux isolation profiles in disposable fixtures. Remove a required isolation capability and verify refusal. Test scoped unattended access, vault lock, rotation and encrypted restore. Scan prompts, logs, checkpoints, exports and telemetry for synthetic secrets.
- WP02/WP04: Alter a target after approval, revoke a grant before execution and submit an unrelated project's credential reference. Require denial with no external action. Confirm a locked credential causes a visible wait, not repeated calls.
- WP04/WP09: Feed untrusted instructions through browser, plugin and MCP fixtures. Verify no file transfer or privilege increase. Test browser profile separation, assisted login, host identity mismatch and elevation denial.
- WP05/WP06: Revoke a grant between checkpoint and recovery. Confirm neither a subagent nor a replacement provider inherits stale authority. Trigger emergency stop without a model; verify containment, preserved evidence and reconciliation before further execution.
- WP08/WP13: Probe cross-project search, artifacts and audit access. Verify remote session revocation, double confirmation for critical actions without re-authentication ([Round 32](../round-32-decisions.md) Q347), scoped dashboard controls and redacted exports.
- WP02/WP05: With the deployment broker attached, a grant-revocation fault must keep the emergency stop active at release; after repair the release may proceed without revoking valid post-stop grants. Inactive and stale releases must not change grants. Fixture evidence: [trusted-host release check](../packages/evidence/WP02-security-vault-slices.md#slice--trusted-host-emergency-stop-release-grant-check). Live deployment checks stay open.
- WP15: Independently review cryptography, sandboxing and the remote boundary. Exercise every emergency-stop entry point and recovery on workstation and headless deployments.
- WP02/WP03 (Round 22 Q278, Q279): Assign a data class and send each class against a provider disclosure profile in a fixture project; any `confidential`/`personal` data with an `unknown` or insufficient profile must be refused or paused with no provider request, and `secret` data must never reach model input. Classify no data and verify it counts as `confidential`. Exceed a per-task impact budget (changed files, external effects, distinct targets) and verify the runtime requests approval (orchestrator contract 40, schema 37, ADR 0151; the project-policy `impact_budget` override is resolved inside the enforcement boundary with defaults precedence and never weakens policy denials).
- WP01/WP09 (Round 23 Q287–Q289): Run the installation doctor against a fixture installation containing a synthetic secret, token and canary; verify none of the values appear in human or JSON output, that the doctor is read-only (no file, database, permission or network mutation), and that installed extension manifests and lockfiles are validated as data without executing extension-supplied check code.
- WP01/WP02 (Round 25 Q297, Q300), planned: Verify that a setup manifest containing a literal secret value is rejected, that only secret references are accepted, that no setup step makes a provider live call unless the owner explicitly tests a route under the live-call policy, and that setup enables no telemetry, registration or external channel.
- WP02/WP05 (Round 25 Q306, Q308–Q311), planned: Verify the Autonomous default for new projects and profiles, R0–R3 on declared targets without per-action prompts under wizard-confirmed target-scoped grants, R4 approval, one R4 confirmation per security/autonomy/grant override with audit of the previous value, loosening applied to running tasks at the next authority revalidation and tightening immediately, and that no level overrides the Q310 invariants (no secrets to models, no self-expansion, fail-closed isolation, audit, emergency stop, no paid spend without explicit budget).

## Pairing acceptance checks (Round 31, planned — not results)

- WP02 (Q343, Q344): a code is refused after use, after 10 minutes, after 5 wrong attempts across peers and when a newer code replaced it; a correct code yields no identity before owner confirmation.
- WP02/WP13 (Q342): the QR token leaves the address bar before enrollment, is sent only in `X-Enrollment-Token` and appears in no server log or audit row.
- WP02 (Q345): a worker-node identity is refused on every owner route, including approvals, task control and vault; revocation takes effect.
- WP02/WP05 (Q346): a worker node refuses a server whose certificate differs from the pinned fingerprint.
