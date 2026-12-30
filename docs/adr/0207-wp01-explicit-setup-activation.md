# ADR 0207: Require explicit setup activation on every installation

- Status: Accepted (Round 25 Q297/Q300/Q303; beta Phase 1 S1).
- Scope: CLI and service/runner task execution; CLI and product API project/profile creation.

## Context

A migrated legacy database, a new database and a failure before the first setup transaction commits can all have an empty `setup_record` table. A schema version, file name, registry presence or task history cannot establish setup authorization. Keeping the old missing-record exemption would keep the interruption window open.

## Decision

Require the existing durable activated setup record; an absent record is incomplete. Use the same non-interactive setup manifest for unattended installs and operator-led upgrades. The operator reviews a dry run, names the existing configuration and opts into activation. Matching existing material is adopted without replacing it; conflicts fail closed. Runtime admission only trusts the committed activation; it does not depend on how the installation was provisioned. Do not infer eligibility or add a new schema version, hidden switch, legacy marker or fallback.

## Consequences

Previously unactivated installations must stop old workers and complete an explicit upgrade before running tasks or creating projects/profiles. Existing activated installations need no action. The workflow retains existing state and credentials when compatible, but some legacy installations need operator reconciliation before they can activate. Manifest dry runs do not activate or call providers. See the [operator procedure](../contracts/setup-contracts.md#operator-led-upgrade).
