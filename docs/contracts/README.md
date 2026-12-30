# Contracts

Public contracts between ImpKeeper packages. The format is decided in [ADR 0116](../adr/0116-contract-document-format.md):

- A contract document states only the current contract: a short field table (constants, schema, owner, latest change, history links), a scope section and topic sections. A slice edits the affected topic section; it does not append a per-version section or extend a status line.
- Version history lives in `changelog/<contract-file-name>.md`, one table row per version.
- A contract does not restate another package's contract; it lists the integration in a `Cross-package integration` section and links the owning contract.
- Before committing a restructure, run `scripts/check-contract-restructure.py` against the base revision and the owning documents; it must report `OK`.

Contracts already in this format:

- [Conversations](conversation-contracts.md).
- [Adaptive routing](adaptive-routing-contracts.md) (WP11 rule-based and empirical route ranking, escalation, matched comparison and per-task advisory recommendation).
- [First-run setup](setup-contracts.md).
- [Project and agent profile registry](registry-contracts.md) ([changelog](changelog/registry-contracts.md)).
- [Orchestrator](orchestrator-contracts.md) ([changelog](changelog/orchestrator-contracts.md)).
- [Interface](interface-contracts.md) ([changelog](changelog/interface-contracts.md)), with topic files [desktop wrapper, accessibility and scenarios](interface-platform-contracts.md), [task views, ETA and quota display](interface-task-view-contracts.md), [read-only management views](interface-management-view-contracts.md), [Activity office and achievements](interface-activity-contracts.md), [live connection, submission, task controls and steering](interface-live-contracts.md), [live approvals, route scope, emergency stop and extensions](interface-live-governance-contracts.md).
- [Telemetry](telemetry-contracts.md) ([changelog](changelog/telemetry-contracts.md)).
- [Runner](runner-contracts.md) ([changelog](changelog/runner-contracts.md)), with topic files [provider credentials and routes](runner-provider-contracts.md), [failover, quota wake and quota injection](runner-failover-contracts.md), [tool loop, safe points and usage evidence](runner-execution-contracts.md), [service product API, transports and web UI](runner-service-contracts.md), [operator commands](runner-operator-contracts.md).

The other contracts still use the earlier append-only format and move over in separate slices.
