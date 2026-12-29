# WP15 — Integration and release

- Status: In progress. Open remainder: end-to-end scenario suite; release contract and readiness matrix; independent security/architecture review; packaging, upgrade/restore; Hermes migration (Q135); disaster recovery and degraded modes (Q280). Status history and per-slice evidence are in the [slice evidence](evidence/WP15/evidence-01.md#status-history).
- Dependencies: all preceding packages; WP01 doctor command and contract ([ADR 0098](../adr/0098-wp01-doctor-core-checks.md)) and setup/first-run contract (Round 25); WP02 backup, vault recovery, remote access and security controls; WP03–WP09 boundaries; WP10–WP14 evidence, routing and optimization records; Round 22 Q280 (disaster recovery and degraded modes) and Q284 (offline mode, project bundle); Round 23 Q285–Q289 (doctor release checks); Round 8 Q135 (Hermes migration); Round 10 Q185/Q186 (release gates and documentation set). The first slice is fixture-backed and needs no live accounts, providers, paid calls or remote deployment.
- Reviewer: owner for scope and budget; independent security and architecture reviews before Gate E; owner-executed manual checks on the Linux desktop.

## Package files

- [Objective, scope and budget](details/WP15-scope.md)
- [Acceptance tests](details/WP15-checks.md)
- [Proposed batch — MVP live-evidence preparation; independent pre-demo review; single-task MVP sequence; Slice history; Result](evidence/WP15/records-01.md)
- [Evidence by topic](evidence/WP15-integration-release-slices.md)
