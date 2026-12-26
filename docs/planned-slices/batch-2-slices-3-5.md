# Planned slice briefs — batch 2, slices 3–5

Working briefs prepared on 2026-12-24/25 for future fixture-backed slices. They are **prepared briefs, not accepted proposals or commitments**: each slice still requires its own proposal commit (contract bump, ADR, package brief/evidence section), independent review, gates and CI-recorded acceptance. Slice 2 of batch 2 (WP05 Q279 per-task impact budget) was closed and accepted; slices 3–5 were not started.

The briefs refer to the coordinator scratch directory used during preparation (`cache/scratch/batch2/` of the SynapBench Hermes profile, not in the repository). Version, schema and ADR numbers stated in the briefs are relative ("bump from the value at start by one") and must be rechecked against the repository state at proposal time.

## Slice 3 brief — WP05 checkpoint fork into a new task (fixture-backed)

Worktree: `/mnt/daten-4/Sourcecode/SynapBench-wp05-checkpoint-fork`
Branch: `wp05/checkpoint-fork`
Base: fresh `origin/master` at worktree creation (`git fetch origin` first).

Read `slice-playbook-batch2.md` in this directory first and follow it. English only.

## Objective

Implement Round 22 Q275 (`docs/round-22-decisions.md`, "[Q275] Checkpoint branching
= fork a task from a recorded checkpoint into a new task (new ID, its own worktree,
link to the origin, re-checked authority); journalled external effects are never
re-executed (Q67/Q111), uncertain effects block the fork until reconciliation.
\"Recorded execution replay\" stays a read-only view/fixture replay. \"Reversible
operations\" only for operations with a recorded inverse (file changes in the
worktree, WP09/WP14 rollback). WP05 slice.").

## Recorded contract direction (verify every Rust detail in your worktree)

- Bump `ORCHESTRATOR_CONTRACT_VERSION` from the value in your base by one and add
  the section + changelog row in `docs/contracts/orchestrator-contracts.md` /
  `docs/contracts/changelog/orchestrator-contracts.md`. If you add a CLI command
  (recommended for a real-process fixture scenario, follow the existing WP05 CLI
  command pattern), also bump the runner contract from the value in base by one
  and record it inline in `docs/contracts/runner-contracts.md` + sweep current
  literals. Expect a schema bump (`DB_SCHEMA_VERSION` currently 35; migration
  number next free at start, likely 0038) if new columns/tables are needed; add
  the upgrade test and sweep every current-state schema/contract literal across
  `docs/` and `crates/` (historical sections stay).
- Fork semantics: create a new task (new distinct task ID) from a recorded
  checkpoint version of an origin task in the same project. The new task carries a
  durable link to its origin (origin task id + checkpoint version, ideally a
  recorded event/checkpoint reference), gets its own isolated worktree/workspace
  field distinct from the origin's, and starts with the recorded checkpoint state
  (validated/redacted as existing checkpoints are; a checkpoint never carries
  authority or hidden reasoning). The origin task, its checkpoints, events and
  version must stay byte-for-byte unchanged.
- Re-checked authority: authority is revalidated at fork (project policy/
  isolation, approvals/consents, schema guards, emergency stop, budget/conflict
  precedence as applicable). No approval, grant, session or credential authority
  is copied or inherited from the origin; a fork with revoked/denied/expired
  authority fails closed with fixed labels and writes nothing.
- External-effect safety: journalled external effects are never re-executed by the
  fork — confirmed effects from the origin are not replayed/dispatched and must
  not appear as confirmed work in the new task; any new effect on the forked task
  needs its own journal identity and dispatch. If the origin task has an uncertain
  or unreconciled external effect (existing effect states: uncertain/reconciling)
  the fork is refused with a fixed blocking label until reconciliation completes;
  recorded re-execution/replay remains a read-only view/fixture replay and must
  never dispatch.
- Transaction/atomicity: task creation, attempt row, origin link, checkpoint state
  and events commit atomically; an injected mid-transaction failure or redactor
  failure leaves origin and fork state unchanged. Input validation bounded and
  fail-closed before any write; cross-project id isolation; deterministic fixture
  with injected clock; no sleeps.

## Allowed paths (adjust only where the design requires; report the final list)

`crates/synapbench-core/src/`, `crates/synapbench-storage/src/`
(migrations.rs, orchestrator.rs, new/extended module), root
`migrations/00NN_*.sql` if needed, `crates/synapbench-orchestrator/src/`
(lib.rs and/or new module), `crates/synapbench-cli/src/` if adding the operator
command plus its tests (`crates/synapbench-cli/tests/`), focused tests under
`crates/synapbench-storage/tests/` and `crates/synapbench-orchestrator/tests/`,
existing test literal sweeps, docs (contracts + changelogs + compatibility
literals, runbooks if current-state literals move), new ADR +
`docs/adr/README.md`, `docs/packages/WP05-orchestrator.md`,
`docs/packages/evidence/WP05-orchestrator-slices.md`, `docs/roadmap.md`,
`docs/mvp-task-list.md`, `docs/packages/README.md`,
`docs/work-plan/orchestration-recovery.md`. No `ui/`, no live calls, no new
dependency.

## Acceptance (fixture-backed, injected clock, no sleeps)

1. Happy path: fork from a recorded checkpoint creates exactly one new task with a
   new task ID, durable origin link (origin task ID + checkpoint version), new
   attempt row, distinct own-worktree field and the validated checkpoint state;
   origin task status/version/events/checkpoint rows are unchanged; the fork event
   ordering is deterministic and hand-checked.
2. Authority re-check: revoked/denied/missing policy or approval, foreign project,
   missing/invalid checkpoint version, schema mismatch and active emergency stop
   each fail closed with fixed labels before any write.
3. External-effect safety: forked task from an origin with a confirmed effect
   dispatches zero inherited effects and never re-executes the confirmed action
   (negative fixture effect receiver asserts zero calls); an origin with an
   uncertain/unreconciled effect refuses the fork with the fixed blocking label;
   after reconciliation the fork succeeds (or is refused only for still-open
   effects); a forked task's own new effect journal row is independent and can be
   confirmed/reconciled normally.
4. Atomicity/rollback: injected failure leaves no partial task/attempt/link/event;
   failed fork does not change origin.
5. Deterministic two-process or two-connection race/origin-mutation test proving no
   stale fork can attach to a changed origin task; persistence across reopen.
6. If schema changed: upgrade `previous → current` test preserves rows and schema
   guards fail closed on drift/partial tables; event/state canary absence check.
7. All gates in the playbook pass for real; remote CI recorded.

## Budget and boundaries

Maximum 4 agent-hours within the WP05 package cap, €0 external spend, local
fixtures and disposable SQLite databases only. No live calls, no network, no
schedules/background jobs, no new dependency, no UI. Stop at the cap or if a
broader schema/contract decision than recorded above is needed.

## Carry-forward (record in ADR consequences and the brief)

Reversible-operation registry beyond checkpoint fork (WP09/WP14 rollback),
product-API/UI fork action, recorded-replay UI, ETA, activity-office inspector,
WP05 closure and Gate C, live evidence.

## Slice 4 brief — WP02/WP03 data classes and per-route disclosure profiles (fixture-backed)

Worktree: `/mnt/daten-4/Sourcecode/SynapBench-wp02-data-classes-disclosure`
Branch: `wp02/data-classes-disclosure`
Base: fresh `origin/master` at worktree creation (`git fetch origin` first).

Read `slice-playbook-batch2.md` in this directory first and follow it. English only.

## Objective

Implement Round 22 Q278 as recorded in
`docs/adr/0087-data-classification-disclosure-profiles.md`: data classes
`public`, `internal`, `confidential`, `personal`, `secret`; unclassified project
data counts as `confidential`; `secret` class data never reaches model input.
Every provider route carries a disclosure profile (region/residency, retention,
use for training, source and date) in the WP03 capability registry; missing
information is `unknown`, never guessed. WP02 policy evaluates data class × route
disclosure profile × project policy (Q34) before every model call, including
decision models and subagents, and pauses rather than weakening the policy.
Unknown terms block `confidential` and higher data until a sourced profile exists.
Disclosure profiles are sourced statements, not legal advice. No live term
fetching or owner legal review in this slice.

## Recorded contract direction (verify every Rust detail in your worktree)

- Contracts: bump `PROVIDER_CONTRACT_VERSION` (currently 6) by one for the
  disclosure profile in the capability registry, and bump or extend the security
  policy contract/section for data-class evaluation (check whether
  `docs/contracts/security-contracts.md` carries a versioned constant; if it does,
  bump it by one from base; if not, add the section and record the convention in
  the ADR). Record a new ADR only if this slice decides a new trade-off; ADR 0087
  already records the decision and must be linked. Sweep every current-state
  provider/security contract literal across `docs/` and `crates/`.
- Data model in core/security: `DataClass` ordered enum with serde/as_str and
  fail-closed parsing; `disclosure profile` struct with region/residency,
  retention, training use, source (provenance) and date fields, each term either a
  validated bounded value or `unknown`; source/date required when any term is
  known; bounded token grammar and lengths; strict validation. Unclassified
  defaults to `confidential`; `secret` is always refused before model input.
- Capability registry storage (`crates/synapbench-providers/src/capability.rs` and
  the shared `synapbench-storage` migrations): durable per-provider-route
  disclosure profile set/read/clear with project scope as appropriate, strict
  schema guard, fail-closed validation, upgrade test if a migration
  (`DB_SCHEMA_VERSION` currently 35 → next, number = next free at start) is added
  and full current-state schema literal sweep. Nothing is guessed: absent/unknown
  terms read as `unknown`.
- Policy evaluation (WP02): a deterministic pure evaluation over data class ×
  route disclosure profile × project policy (`ProjectPolicy` in
  `synapbench-core::quota` and/or `synapbench-security::policy`; confirm exact
  location) returning a fixed outcome (allow / pause-require-approval / deny) with
  fixed refusal labels covering at least: `secret` always blocked; `LocalOnly`
  blocks every remote route; `ApprovedProviders` only allows listed/approved
  routes; `Standard`/`Restricted`/`Custom` mapped explicitly and documented;
  unknown region, retention or training term blocks `confidential` and higher
  (including `personal`) while `public`/`internal` remain allowed if the route is
  otherwise permitted; `personal` never weaker than `confidential`. Pausing is not
  weakening: no fallback to a less restrictive class or route.
- Enforcement before every model call: wire the check into the provider/model-call
  path used by the runner (and decision models/subagents) so that a blocked or
  unknown-terms call performs zero provider requests and records the pause/refusal
  deterministically (no authority from model text; no bypass via retry, restart,
  subagent or another route unless that route itself satisfies the policy).
  Use the loopback fixture provider/transport for proof; zero live calls.

## Allowed paths (adjust only where the design requires; report the final list)

`crates/synapbench-core/src/` (data class/types, quota policy if needed),
`crates/synapbench-security/src/` (policy.rs and/or new module),
`crates/synapbench-providers/src/` (capability.rs, client/decision/runner path as
needed), `crates/synapbench-storage/src/` (migrations.rs, new/extended module),
root `migrations/00NN_*.sql` if needed, `crates/synapbench-orchestrator/src/`
(runner/service enforcement calls), focused tests in these crates and existing
contract literal sweeps, docs (`docs/contracts/provider-contracts.md`,
`docs/contracts/security-contracts.md`, compatibility literals, relevant
runbooks), new ADR only if needed + `docs/adr/README.md`, `docs/packages/WP02-security-vault.md`,
`docs/packages/WP03-provider-adapters.md`,
`docs/packages/evidence/WP02-security-vault-slices.md`,
`docs/packages/evidence/WP03-provider-adapters-slices.md`, `docs/roadmap.md`,
`docs/mvp-task-list.md`, `docs/packages/README.md`,
`docs/work-plan/security.md`, `docs/work-plan/provider.md`. No `ui/`, no live
calls, no network, no new dependency.

## Acceptance (fixture-backed, no sleeps)

1. Data-class model tests: enum order/labels/serde, unclassified default
   `confidential`, invalid parse fail-closed, `secret` always refused before
   model input for every policy/profile combination.
2. Disclosure profile validation and storage: bounded fields, missing terms read
   as `unknown`, source/date required when known, set/read/clear round-trip,
   persistence across reopen, cross-project isolation, schema guard/upgrade test
   if migration added, invalid stored row fail-closed.
3. Policy matrix tests: every data class × profile combination (known vs unknown
   region/retention/training) × project policy produces the documented fixed
   outcome/labels; unknown terms block `confidential` and higher, allow
   `public`/`internal` where policy permits; LocalOnly blocks remote; no weaker
   fallback.
4. Enforcement tests with a rule-enforcing loopback fixture provider that counts
   requests: blocked/unknown calls make zero requests and persist the documented
   pause/refusal; allowed calls proceed; subagent/decision-model paths obey the
   same gate; restart/retry does not bypass; a canary secret never reaches the
   fixture request bytes or stored rows.
5. Deterministic fixture/integration scenario with hand-checked ordering; failure
   paths leave state unchanged.
6. All gates in the playbook pass for real; remote CI recorded.

## Budget and boundaries

Maximum 4 agent-hours, €0 external spend, local fixtures and disposable SQLite
databases only. No live calls, live term retrieval, network, schedules/background
jobs, new dependency or UI. Stop at the cap or if a broader decision is needed.

## Carry-forward (record in ADR consequences and the brief)

Sourced real-provider disclosure profiles and owner review of live terms (Gate E),
UI/product-API exposure of class and profile labels, classification of tool
results/artifacts beyond the default, additional decision-model/subagent wiring
gaps found, WP02 passkey amendment, WP16 passkey, live evidence.

## Slice 5 brief — WP10 automatic retention application and non-event telemetry deletion (fixture-backed)

Worktree: `/mnt/daten-4/Sourcecode/SynapBench-wp10-retention-apply`
Branch: `wp10/retention-apply`
Base: fresh `origin/master` at worktree creation (`git fetch origin` first).

Read `slice-playbook-batch2.md` in this directory first and follow it. English only.

## Objective

Deliver the next WP10 scope item 4 remainder named in the accepted slice
[configurable telemetry retention policy and deletion audit rows] and in
`docs/contracts/telemetry-contracts.md` ("Scheduled retention, automatic policy
application, deletion of the non-event telemetry tables and automatic deletion are
carried forward"): (1) bounded application of the stored per-project retention
policy without a per-task explicit bound (automatic policy application over a
project, still operator-invoked, dry-run by default, no background job) and
(2) deletion of the non-event telemetry tables (`task_attempts`,
`task_delegations`, `task_handovers`, `step_outcomes`,
`context_cache_observations`, `route_selection_explanations`,
`failover_decisions`, `extension_worker_runs`) for the named task/project under a
cutoff with counts and audit rows. No UI, no live calls, no network, no new
background service.

## Recorded contract direction (verify every Rust detail in your worktree)

- Bump `TELEMETRY_CONTRACT_VERSION` (currently 3 at start) by one and record a new
  version section in `docs/contracts/telemetry-contracts.md` plus a changelog row
  in `docs/contracts/changelog/telemetry-contracts.md` (`Implementing commit` cell
  `pending (filled by the acceptance commit)` in the proposal commit; filled with
  implementation SHA + CI run id at acceptance). New ADR + `docs/adr/README.md`
  row. Sweep every current-state telemetry-contract literal (and any schema
  literal if schema changes) across `docs/` and `crates/`; historical sections
  stay.
- Schema: reuse the existing `telemetry_retention_policies` row and `audit_log`
  chain; no new table is expected. If you need a migration (e.g. a missing
  timestamp column on a non-event table), bump `DB_SCHEMA_VERSION` (currently 35 →
  next free) with a registered `migrations/00NN_*.sql` and an upgrade test, and
  sweep all current-state schema literals. Prefer a no-migration design that
  derives cutoffs from existing timestamp columns; record which timestamp column
  each table uses in the contract and test it against a tampered/missing column
  (`telemetry_schema` fail-closed).
- Automatic policy application: add/extend the bounded CLI surface over a real
  existing SQLite database following the accepted `retention-policy` and
  `telemetry-prune` conventions (read-only checks before opening writable,
  `--json` compact single-line output + deterministic human lines, exit codes and
  fixed failure labels). A project-scoped command applies the stored policy's
  resolved cutoff (`now - max_event_age_seconds`, injectable/override clock for
  deterministic tests) across eligible tasks in bounded deterministic order (row
  bound, e.g. `MAX_TELEMETRY_PRUNE_ROWS = 256` per call or documented per-task
  bound), dry-run by default, `--confirm` required for deletion, audit-first
  metadata-only audit row(s) with chain verification before mutation, refusal
  when no policy/missing or non-positive bound. "Automatic" in this slice means
  the stored policy supplies the bound/scope without a manual `--before`/`--task`
  bound; the command is an explicit operator invocation (no daemon, background
  loop, timer or implicit startup deletion). Document in the runbook/ADR that
  scheduling the invocation is an operator action using existing tooling and
  record scheduled execution itself as carried forward if not wired.
- Non-event table deletion: bounded deletion of rows older than the cutoff in the
  named project/task's non-event telemetry tables listed above, with per-table
  eligible/deleted counts in the report, all in one transaction after the
  audit-first row, and no deletion outside the project/task/cutoff bound. Keep
  audit rows metadata-only (identity tokens, counts, cutoff, table names, cutoff
  seqs — never payloads/notes/prompts/secrets). Must not delete rows still needed
  by an active constraint (respect foreign keys/triggers; if an ordering is
  required, delete children before parents atomically) and must preserve
  project/task isolation. After deletion, `task_trace`/`task_usage_report`/
  `export_task_telemetry` read only retained rows consistently (document expected
  missing-data behaviour, no reconstruction). Dry-run writes nothing and opens the
  database read-only; a guard refusal leaves journal mode and file bytes
  unchanged; a confirmed call appends exactly one verified audit row before the
  deletion transaction (or the documented row per task in the project-scoped
  pass) and a broken audit chain leaves telemetry rows untouched.
- Events and canary rules stay as in v3: metadata-only, no free text, canary
  values never stored/echoed; add failure labels to the contract table.

## Allowed paths (adjust only where the design requires; report the final list)

`crates/synapbench-core/src/telemetry.rs`, `crates/synapbench-core/src/lib.rs`
(version), `crates/synapbench-storage/src/` (task_telemetry.rs, telemetry.rs,
migrations.rs, new/extended module), root `migrations/00NN_*.sql` if needed,
`crates/synapbench-cli/src/` (telemetry_prune.rs, telemetry_policy.rs or new
module + `main.rs`), focused tests under storage/orchestrator and
`crates/synapbench-cli/tests/telemetry_cli.rs`, existing literal sweeps in tests,
docs (`docs/contracts/telemetry-contracts.md`, changelog, compatibility tables,
runbooks current-state literals), new ADR + `docs/adr/README.md`,
`docs/packages/WP10-telemetry-analytics.md`,
`docs/packages/evidence/WP10-telemetry-analytics-slices.md`, `docs/roadmap.md`,
`docs/mvp-task-list.md`, `docs/packages/README.md`,
`docs/work-plan/telemetry.md`. No `ui/`, no live calls, no network, no new
dependency, no background job.

## Acceptance (fixture-backed, real-process CLI over a migrated SQLite fixture)

1. Project-scoped policy application: dry-run (read-only, zero writes/audit
   rows) and `--confirm` pass over multiple tasks with a stored policy cutoff,
   reporting deterministic bounded counts and deleting only eligible rows of the
   named project; refusal matrix (missing policy, invalid stored policy,
   non-positive cutoff, schema mismatch, wrong/absent project, row bound exceeded)
   with fixed labels and unchanged bytes for guard refusals; no policy means no
   deletion.
2. Non-event table deletion: each listed table's pre-cutoff rows for the named
   task/project are deleted exactly once with per-table counts; pre-cutoff rows of
   another project/task, post-cutoff rows and unlisted tables stay intact; a
   second identical call is a clean no-op; an injected audit-chain failure leaves
   all telemetry rows untouched; dry-run leaves DB/WAL bytes unchanged.
3. Read-path consistency: after deletion the trace/report/export run cleanly on
   the retained rows with the documented missing-data behaviour (no
   reconstruction, no other project's data), and the export still passes canary
   checks.
4. Audit rows: metadata-only exact keys, append-only triggers intact, hash chain
   verifies on reopen; canary byte scan of database + WAL proves absence of a
   fixture canary; no payload/free-text fields appear in any audit detail.
5. Schema guard still fail-closed for missing tables/columns including the
   non-event tables; upgrade test if a migration was added; deterministic
   fixture scenario with an injected clock and hand-checked counts/ordering.
6. All gates in the playbook pass for real; remote CI recorded.

## Budget and boundaries

Maximum 4 agent-hours within the WP10 scope item 4 cap (record both cap numbers in
the brief), €0 external spend, local fixtures and disposable SQLite databases
only. No live calls, network, schedules/background jobs, new dependency or UI.
Stop at the cap or if a broader schema/contract decision than recorded above is
needed; carry any unfinished part forward explicitly.

## Carry-forward (record in ADR consequences and the brief)

Scheduled/periodic execution wired into a service or trigger, requested-effort
recording and request/tool/workflow correlation ids, per-request latency/
throughput, provider price tables, WP10 instrumentation across WP03–09, Model
Performance Registry and calibration, analytics aggregation/filters/comparison/
analytics UI, other WP10 scope items, WP15 review.

