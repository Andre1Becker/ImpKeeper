# Development and release acceptance checks

Part of the [SynapBench work plan](../work-plan.md).

Follow [Round 10](../round-10-decisions.md). These checks apply from WP01 onward and at WP15.

- WP01: Create a package brief from the template before work starts. Verify CI blocks a failing lint, test, license or secret-scan check, rejects a live provider call in default CI and accepts a DCO-signed Conventional Commit.
- WP01/WP04/WP06: Run fixture-provider faults (429, exhausted quota, unknown reset, timeout, partial stream, malformed response) and deterministic time/DST tests. Confirm no wall-clock sleeps drive scheduler or quota tests.
- WP02/WP08/WP09: Fail a security canary test, a cross-project probe and a revoked-grant test; all must block the gate. Run parser and redaction fuzz/property checks.
- WP12/WP13: Run automated accessibility checks, keyboard-only review, both themes and a Linux WebKit smoke test. Quarantine one non-critical flaky test with an owner; verify release stays blocked when a critical test flakes.
- WP15: Build packages, sign artifacts, generate SBOM and verify checksums. Upgrade from the previous release with backup and restore; demonstrate refused downgrade without restore. Confirm release gates from Q185 and documentation set from Q186 are present.
- WP15 (Round 22 Q280, Q284): Create a consistent encrypted whole backup (database, artifacts, project configuration), restore it into an empty installation, and simulate provider outage, locked vault, storage error and UI-down degraded modes; confirm no backup schedule runs unless the owner enables it. Exercise an offline-mode release scenario (local-only policy, no network), export and import a project bundle without secrets or active leases, and verify a fork/replay check has no live side effect. Distributed workers, GPU/VRAM scheduling, portable state beyond the bundle and natural-language configuration are deferred to the post-1.0 Later phase and are not release checks for 1.0.
