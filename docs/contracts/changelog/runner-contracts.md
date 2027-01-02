# Runner contract changelog

Version history of the [runner contract](../runner-contracts.md). The contract documents state only the current version; each slice that changes them adds one row here and updates the affected topic section. ADRs record the decisions and the [WP05 slice evidence](../../packages/evidence/WP05-orchestrator-slices.md) records tests and CI runs.

The pre-restructure text, with per-version status prose, is kept in Git at [`31508bf4:docs/contracts/runner-contracts.md`](https://github.com/Andre1Becker/ImpKeeper/blob/31508bf46a46b03f7836f6e727f5dbc653c52491/docs/contracts/runner-contracts.md).

Schema is the SQLite schema version at the implementing commit.

| Version | Date | ADR | Change | Schema | New migration | New event type |
|---|---|---|---|---|---|---|
| 1 | 2026-12-21 | [0090](../../adr/0090-wp05-headless-task-runner.md) | Add the headless single-task runner with a durable dispatch gate (`d28b9ab`) | 32 | — | — |
| 2 | 2026-12-21 | [0091](../../adr/0091-wp05-runner-restart-recovery.md) | Add the durable two-phase execution boundary and restart recovery (`a83f484`) | 32 | — | — |
| 3 | 2026-12-21 | [0092](../../adr/0092-wp05-service-loop.md) | Add the single-project service loop over the durable queue (`99271b9`) | 32 | — | — |
| 4 | 2026-12-21 | [0093](../../adr/0093-wp05-service-product-api.md) | Expose the read-only product API from `impkeeper serve` on loopback (`e2d14e8`) | 32 | — | — |
| 5 | 2026-12-21 | [0094](../../adr/0094-wp05-waiting-wake.md) | Wake due quota waiting tasks in the service (`2d68c63`) | 32 | — | — |
| 6 | 2026-12-21 | [0095](../../adr/0095-wp05-verified-report-citation.md) | Verify report citations against the project source in the report worker (`6534d44`) | 32 | — | — |
| 7 | 2026-12-21 | [0096](../../adr/0096-wp05-runner-broker-credential.md) | Resolve the provider credential through the WP02 broker and WP03 consent gate (`212b415`) | 32 | — | — |
| 8 | 2026-12-22 | [0099](../../adr/0099-wp05-runner-failover.md) | Fail over quota failures after a confirmed read to an alternative route (`08776e9`) | 32 | — | — |
| 9 | 2026-12-22 | [0100](../../adr/0100-wp05-quota-wait-wake.md) | Wake due `waiting_for_quota` tasks in the service (`52d6ed2`) | 32 | — | — |
| 10 | 2026-12-22 | [0101](../../adr/0101-wp05-broker-loopback-tls.md) | Add brokered loopback HTTPS (`a9633a1`) | 32 | — | — |
| 11 | 2026-12-22 | [0102](../../adr/0102-wp05-production-https-route.md) | Add the production HTTPS route and HTTPS failover targets (`67042c7`) | 32 | — | — |
| 12 | 2026-12-22 | [0108](../../adr/0108-wp05-service-write-api.md) | Add the opt-in write-capable product API (`--api-write`) (`bbd1170`) | 32 | — | — |
| 13 | 2026-12-22 | [0110](../../adr/0110-wp05-service-shared-approval-source.md) | Share one approval store between the service loop and the product API (`9d4ac4f`) | 32 | — | — |
| 14 | 2026-12-22 | [0111](../../adr/0111-wp05-service-lan-tls.md) | Add the LAN TLS product API boundary (`d66d2c1`) | 32 | — | — |
| 15 | 2026-12-22 | [0112](../../adr/0112-wp05-cli-provider-route.md) | Add the operator provider route file, vault unlock source and durable broker grants (`955657c`) | 32 | — | — |
| 16 | 2026-12-23 | [0118](../../adr/0118-wp02-durable-approval-store.md) | Persist approvals durably across service restart (`5d8eb74`) | 33 | `0033_approval_store.sql` | — |
| 17 | 2026-12-23 | [0126](../../adr/0126-wp05-cli-failover-route.md) | Add provider route file version 2 with operator failover routes (`09a8373`) | 34 | — | — |
| 18 | 2026-12-23 | [0129](../../adr/0129-wp05-service-transport-modes.md) | Add Unix-socket and reverse-proxy service modes (`39f99ea`) | 34 | — | — |
| 19 | 2026-12-23 | [0130](../../adr/0130-wp05-enrollment-token-command.md) | Add `impkeeper enrollment` issue, show and reissue (`0a68287`) | 34 | — | — |
| 20 | 2026-12-23 | [0131](../../adr/0131-wp05-certificate-generation-command.md), [0132](../../adr/0132-wp05-enrollment-token-store.md) | Add certificate generation and the durable enrollment-token store (`f3b824e`) | 34 | — | — |
| 21 | 2026-12-24 | [0139](../../adr/0139-wp02-operator-vault-consent-seeding.md) | Add `impkeeper vault` and `impkeeper provider-consent` (`a82e8b9`) | 35 | — | — |
| 22 | 2026-12-24 | [0140](../../adr/0140-wp05-runner-dispatch-authority-safe-points.md) | Add dispatch-authority safe points between execution phases (`aca1ea8`) | 35 | — | — |
| 23 | 2026-12-24 | [0141](../../adr/0141-wp05-lease-fenced-continuation-and-wait-mutation.md) | Lease-fence continuation dispatch and wait and failover mutation (`4c4bf5e`) | 35 | — | — |
| 24 | 2026-12-24 | [0143](../../adr/0143-wp05-provider-compatible-tool-loop.md) | Make the report tool loop provider-compatible (`8f64311`) | 35 | — | — |
| 25 | 2026-12-24 | [0144](../../adr/0144-wp05-documented-live-quota-injection.md) | Add documented quota injection at the adapter boundary (`824a227`) | 35 | — | — |
| 26 | 2026-12-24 | [0146](../../adr/0146-wp05-quota-wake-primary-retry.md) | Retry the primary route on the due quota wake (`053d30b`) | 35 | — | — |
| 27 | 2026-12-25 | [0154](../../adr/0154-wp09-operator-extension-commands.md) | Add the operator extension commands (`4dcdead`) | 37 | — | — |
| 28 | 2026-12-25 | [0156](../../adr/0156-wp13-serve-web-ui.md) | Serve the web UI with `--api-ui-dir` (`1d2f465`) | 37 | — | — |
| 29 | 2026-12-25 | [0157](../../adr/0157-wp05-quota-wait-default-base-10s.md) | Raise the default failover wait `base_ms` from 1,000 to 10,000 ms (`ad59e23`) | 37 | — | — |
| 30 | 2026-12-25 | [0158](../../adr/0158-wp13-pause-at-retained-checkpoint.md) | Keep the service running when a task control releases the claim (`b4c196e`) | 37 | — | — |
| 31 | 2026-12-25 | [0159](../../adr/0159-wp05-quota-wake-retry.md) | Bound the quota-wake retry and keep serving after refused wakes (`4a06b41`) | 37 | — | — |
| 32 | 2026-12-26 | [0163](../../adr/0163-wp10-provider-token-usage-evidence.md) | Record provider-reported token usage of runner turns (`1d24bfd`) | 37 | — | — |
| 33 | 2026-12-26 | [0168](../../adr/0168-wp05-cancel-in-flight-provider-call.md) | Cancel an in-flight provider call on a released claim or the emergency stop | 37 | — | — |
| 34 | 2026-12-26 | [0171](../../adr/0171-wp05-autonomous-read-and-approval-resume.md) | Approve the routine report read by default (`--ask-read` opts out) and requeue a granted approval wait in the service loop | 37 | — | — |
| 36 | 2026-12-27 | [0177](../../adr/0177-wp02-vault-credential-scan.md) | Add `impkeeper vault scan` over retained files | 37 | — | — |
| 37 | 2026-12-27 | [0178](../../adr/0178-wp05-automatic-impact-admission.md) | Park an over-budget report read in the `budget` wait before dispatch | 37 | — | — |
| 38 | 2026-12-27 | [0179](../../adr/0179-wp05-checkpoint-fork.md) | Continue a forked task from the family's confirmed report read | 38 | — | — |
| 39 | 2026-12-29 | [0200](../../adr/0200-wp07-runner-compression-compatibility.md) | Deliver the retained canonical handover context to the target model through the compression-compatibility gate and record an applied context compression as a `compression` step outcome | 49 | — | — |
| 40 | 2026-12-30 | [0209](../../adr/0209-wp18-linked-task-dispatch-revalidation.md) | Re-run the shared chat route gate for a conversation-linked task at phase entry and before every provider turn, and add `serve --impact-budget` for the existing host-policy impact budget | 51 | — | — |
| 41 | 2027-01-02 | [0231](../../adr/0231-ft01-runner-tool-turn-loop.md) | FT-01: offer one repository-confined read tool (`read_repository_file`) beside `read_test_report` in a bounded tool-turn loop with pre-dispatch path confinement and fixed refusals, `{"repository_read": ...}` receipt, repository step-2/3 checkpoint evidence, `ContinueRepository` restart resume and a real durable confirmation state passed to `finish_waiting` (implementation `7851717e`, CI run [53265516557](https://github.com/Andre1Becker/ImpKeeper/actions/runs/53265516557)) | 51 | — | — |
| 42 | 2027-01-02 | [0232](../../adr/0232-ft01b-multi-read-tool-loop-budget.md) | FT-01b: multi-read runner tool loop with the fixed turn cap `MAX_REPOSITORY_READ_CALLS = 4` and fixed reported-usage token/cost budget refusing `tool_loop_budget`/`tool_turn_limit` before any read or dispatch, durable per-call IDs `synreadNN` with collision-free per-call journal keys/payloads and restart/handover replay under the same IDs, whole-turn `parallel_tool_calls` refusal, bounded byte-range reads over 4 KiB (`offset`/`length`, `read_range_invalid`, honest `offset`/`truncated` flags), goal/model/tool-result text bounds with deterministic truncation and fail-closed `redaction_failed` (implementation `a53ee9f5`, CI run [53277478123](https://github.com/Andre1Becker/ImpKeeper/actions/runs/53277478123)) | 51 | — | — |
| 43 | 2027-01-02 | [0233](../../adr/0233-ft04a-worktree-patch-diff.md) | FT-04a: host-supplied isolated Git worktree allocation from a base commit (`run_next_task_with_worktree`, dirty-target refusal, clean same-commit reuse, host cleanup), reversible multi-file `apply_repository_patch` tool through the gated file-change path with worktree confinement and read-only precheck before the dispatch journal write, bounded redacted Git diff of only applied paths, patch journal/checkpoint evidence and `ContinuePatch` restart replay without a repeated apply (implementation `ef1eec1b`, CI run [53293536225](https://github.com/Andre1Becker/ImpKeeper/actions/runs/53293536225)) | 51 | — | — |
| 44 | 2027-01-02 | [0234](../../adr/0234-ft04b-offline-cargo-build.md) | FT-04b: offline multi-file dependency-free Cargo build/test in the sandbox (`cargo-build`/`cargo-test` argv-only shell commands, read-only host cargo-home root, writable `<worktree>/.impkeeper-cargo-target`, bounded 2048-byte diagnostics with honest truncation and `output_oversize` hard bound, compile limits and kept socket denial) plus the model `run_cargo_command` worktree-loop tool with per-call durable journal keys/checkpoints and `ContinueCargo` restart replay without re-running a command (implementation `5f535bc3`, CI run [53310299047](https://github.com/Andre1Becker/ImpKeeper/actions/runs/53310299047)) | 51 | — | — |
