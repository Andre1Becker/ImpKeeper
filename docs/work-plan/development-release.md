# Development and release acceptance checks

Part of the [SynapBench work plan](../work-plan.md).

Follow [Round 10](../round-10-decisions.md). These checks apply from WP01 onward and at WP15.

- WP01: Create a package brief from the template before work starts. Verify CI blocks a failing lint, test, license or secret-scan check, rejects a live provider call in default CI and accepts a DCO-signed Conventional Commit.
- WP01/WP04/WP06: Run fixture-provider faults (429, exhausted quota, unknown reset, timeout, partial stream, malformed response) and deterministic time/DST tests. Confirm no wall-clock sleeps drive scheduler or quota tests.
- WP02/WP08/WP09: Fail a security canary test, a cross-project probe and a revoked-grant test; all must block the gate. Run parser and redaction fuzz/property checks.
- WP12/WP13: Run automated accessibility checks, keyboard-only review, both themes and a Linux WebKit smoke test. Quarantine one non-critical flaky test with an owner; verify release stays blocked when a critical test flakes.
- WP15: Build packages, sign artifacts, generate SBOM and verify checksums. Upgrade from the previous release with backup and restore; demonstrate refused downgrade without restore. Confirm release gates from Q185 and documentation set from Q186 are present.
