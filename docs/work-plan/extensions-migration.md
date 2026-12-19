# Extension and migration acceptance checks

Part of the [SynapBench work plan](../work-plan.md).

Apply [Round 8](../round-8-decisions.md). Local management is an MVP requirement; Git installation, registry services, SDKs and migration are separate increments. An import target is not a verified compatibility claim. The following are planned checks, not results.

- WP00/WP04: Check applicable MCP specifications and upstream formats against versioned sources. Exercise both client transports, negotiation, invalid schemas, timeout and cancellation with isolated fixtures. Confirm serving is disabled and unrelated servers never connect.
- WP02/WP08/WP09 (MVP): Install a local skill disabled, inspect its requests, activate for project A, load it only on demand and disable it. Verify no script executes on import or instruction load, no access from B and no residual tool availability after revocation. Test core operation with no extensions.
- WP09: Test Git pins, lockfile reproduction from cache, missing dependencies, tampered packages, blocked versions, worker failure and rollback. Ensure a permission increase blocks activation until reviewed and rollback cannot restore revoked access. Test update notifications without automatic installation.
- WP05/WP09: Exercise hook recursion, cancellation, budgets and dry runs. Run a parameterized workflow with parallel steps, a checkpoint and a required approval through the existing orchestrator. Verify no duplicate dispatch on restart.
- WP09/WP13: Stage registry, SDK and developer-mode checks separately. Test offline operation, public browsing without an account, provenance display, isolated sample packages and no real credentials. Report compatibility by component and version.
- WP15: Use a disposable Hermes fixture. Compare source contents before and after preview, selective import, discard and successful completion. Verify no secret transfer, no automatic schedule activation, no project leakage, renewed MCP authorization and a report of unsupported items.
