# Self-hosting fast-track audit (FT-00)

Audited state: local `master` at `23731cb8a3d09042386819e151aeadc7514ab78b` (preparation commit preserved; untracked `.serena/` left untouched). Scope: read-only source audit, one focused offline fixture test per production path, no credentials, live provider calls, spending or runtime configuration changes. This records mechanics, not live provider evidence.

## Result

ImpKeeper cannot yet develop itself through the production harness. The shortest path is blocked first by two disconnected production edges:

- **`serve` chat path first edge:** after the model returns a tool call, no scoped tool result is fed back to the model in the same reply. The reply makes one `call_streaming` turn with only `propose_task` and `read_test_report` offered; `read_test_report` ends the turn and submits a separate linked task (`submit_read`). There is no multi-turn tool loop, no chat checkpoint, and no chat quota handover.
- **Headless runner path first edge:** route selection hardcodes one `OpenAiCompatible` adapter/route kind, and the model tool loop offers only the fixed `read_test_report` tool. The model cannot dispatch a repository read, reversible edit or test command; `file-change` and `task-dispatch` are separate operator CLI callers, not integrated into the model loop.

Existing machinery is reusable: durable task/lease/effect-journal/approval/steering/impact gates, the one-tool report exchange with denial zero-effect, quota-error failover with idempotent read reconciliation, durable quota waits and restart tests.

## Path trace (caller symbols and evidence)

Evidence labels: **live** (real provider/owner evidence), **fixture** (offline loopback/scripted evidence), **source only** (code inspected, not exercised on this path), **missing** (no production path).

### `serve` chat path

Entry: `serve_command` (`crates/impkeeper-cli/src/serve.rs:652`) attaches `ChatService` (`serve.rs:1045-1057`); HTTP chat routes call `ProductChatSource` methods in `crates/impkeeper-orchestrator/src/chat.rs`.

| Edge | Production caller | State and evidence |
|---|---|---|
| Route selection | `ChatService::send` (`chat.rs:591`), `Shared::admit_route` (`chat.rs:170`), `route_gate` (`crates/impkeeper-orchestrator/src/failover.rs:356`) | Single candidate hardcoded to `ProviderKind::OpenAiCompatible` (`failover.rs:390`) with `supports_tools: false` (`failover.rs:403`). `ChatConfig.models` shares one `base_url`/`provider_auth` (`serve.rs:1049`); no failover configuration. Fixture for gate refusals; source only for route capability. |
| Model response | `Reply::run` (`chat.rs:925`) → `provider_client` (`crates/impkeeper-orchestrator/src/runner.rs:1273`) → `call_streaming` (`chat.rs:975`) | `provider_client` always builds `ProviderAdapter::openai_compatible` (`runner.rs:1279`). Fixture (`a_requested_read_is_one_linked_task_with_one_confirmed_effect`); live text-only H4 on Mistral (no tools or failover). |
| Tool dispatch | Event scan (`chat.rs:988-1005`) | At most one valid call is accepted: unknown calls are skipped until one valid `propose_task` or bound read is found, then later calls are ignored; proposal and read are mutually exclusive. Offered tools are `propose_task` and `read_test_report` (`chat.rs:939-945`). Fixture (`conversations` test suite). |
| Scoped read/write | `Reply::submit_read` (`chat.rs:869`) → `finish_turn_with_task` | Read creates a linked task; no write tool in chat. Fixture for one confirmed read and zero-effect denial cases. |
| Tool result to model / next turn | `Reply::run` (`chat.rs:925-1069`) | **Missing on chat path.** One provider call only; no tool-result message and no second model turn in the reply. Source only. |
| Checkpoint | `ChatService` | **Missing for chat turns.** Turn history persists; no reply checkpoint. Fixture for history across restart (`replies_stream_survive_a_restart_and_cancel_keeps_history`). |
| Quota handover | `Reply::run` error mapping (`chat.rs:1019-1029`) | **Missing.** `ChatConfig` has no failover; failures become a failed turn label with no route handover or durable continuation. Source only. |
| Restart | `ChatService::open` (`chat.rs:244`; interrupts streaming turns at `:253`) | Interrupts streaming turns on open; history/turns survive. Fixture restart tests; live H4 restart text only. No reply resume/handover. |

### Headless runner path (`impkeeper run` and `serve` service loop)

Entry: `run_command` (`crates/impkeeper-cli/src/run.rs:118`) → `run_next_task` (`runner.rs:1625`) → `run_invocation`/`run_claimed`/`run_fresh`/`run_continue`; `serve_loop` forwards the same request per tick.

| Edge | Production caller | State and evidence |
|---|---|---|
| Route selection | `parse_provider_route` (`crates/impkeeper-cli/src/provider_route.rs:309`), `valid_failover` (`runner.rs:680`), `provider_client` (`runner.rs:1273`) | Route file requires provider string `"openai_compatible"` (`provider_route.rs:33`, `:323`); failover routes and candidates hardcode `ProviderKind::OpenAiCompatible` (`provider_route.rs:483-550`); `valid_failover` rejects other kinds (`runner.rs:690`, `:713`); adapter is hardcoded `ProviderAdapter::openai_compatible` (`runner.rs:1279`). Fixture: real CLI loopback TLS tool loop for `deepseek-flash` and `mistral-small-2603` (`provider_tool_loop.rs:21`, `:36`, `:51`). Anthropic/Codex production routes **missing** (source only adapters/OAuth components). No DeepSeek→Claude→Codex→Mistral priority engine; route-file order is the only order. |
| Model response | `run_report` provider turn (`crates/impkeeper-runtime/src/lib.rs:992`, `:1032`) | Fixture (loopback provider tool loop, runner failover). |
| Tool dispatch | `run_report` tool spec (`runtime lib.rs:1006-1020`), policy/approval/credential/dispatch gates (`:1036-1087`), runner `dispatch_gate` (`runner.rs:2344`) | Only `read_test_report` is dispatched. Gate composes policy, approval, lease heartbeat, steering safe points, redaction and effect journal. Fixture (`runner_failover`, `task_dispatch` gate tests). |
| Scoped read/write | `report_job` (`run.rs:102`), `file_change` CLI (`crates/impkeeper-cli/src/file_change.rs:1`), `task_dispatch` CLI (`crates/impkeeper-cli/src/task_dispatch.rs:1`) | Read-only report worker is integrated in the runner. Reversible file changes and shell/extension dispatch exist only as separate operator CLI callers; no model-callable repository read/edit/command tool. Fixture for CLI callers; **missing** in model loop. |
| Tool result to model / next turn | `push_report_exchange` (`runtime lib.rs:969`), `continue_after_report` (`:1182`), `run_report_continuation` (`:1153`) | Tool result is replayed as a `Role::Tool` message with matching id and drives a second provider turn requiring a JSON citation; only one report exchange, then text only. Fixture (`provider_tool_loop`, `runner_failover`). |
| Checkpoint | `orch.checkpoint` initial (`runner.rs:2094`), report-read draft (`runner.rs:2438`, saved at `:2443`), completion checkpoint in `finish_completed` (`runner.rs:3708`, checkpoint at `:3747`) | Fixture: failover run records 3 checkpoints and confirmed read journal. |
| Quota handover | `finish_waiting` (`runner.rs:3210`), `finish_failover` (`runner.rs:3322`), `failover.rs`/`storage/failover.rs`, `load_handover_context` (`runner.rs:2730`) | Failover triggers only for `ErrorKind::QuotaExhausted` after a **confirmed effect** (`runner.rs:3223`) with no earlier handover; first-turn quota exhaustion only waits. Handover snapshot passes only the objective as authority entry (`runner.rs:3361-3365`) plus task status, checkpoint version/step, `dispatched`/`uncertain` journal rows recorded as `uncertain_effect`, and loop stop (`crates/impkeeper-storage/src/context_handover.rs:158-241`). Plan/progress, pending work, diff references, tool receipts, test results and remaining budget are **missing** from handover context. Fixture (`runner_failover`, `provider_route_failover`). |
| Quota classification | `classify_error_code` / `classify_http_error` (`crates/impkeeper-providers/src/adapters.rs:2465`, `:2619`) | Recognised quota codes/402 → `QuotaExhausted`; bare 429 and `rate_limit_*` → `RateLimited`; 401/403 → auth kinds; 400 → `InvalidRequest`. No context-overflow `ErrorKind`; no provider-specific Anthropic/Codex/Mistral exhaustion mapping beyond the shared label list. `RateLimited` waits instead of failing over. Fixture for injected `insufficient_quota`; source only for other provider payloads. |
| Restart | Durable journal/lease/handover/wait rows (`storage/src/failover.rs:172`, `runner.rs:1413`) | Fixture: queued handover attempt resumes on route B in a fresh invocation; denied-fallback quota wait wakes after restart and completes on primary. Live restart evidence covers text-only H4, not provider failover. |

## Provider matrix (required priority order)

| Provider route | Production route/wire | Tool capability | Consent and billing | Quota classification | Evidence |
|---|---|---|---|---|---|
| DeepSeek API | Works through `openai_compatible` route + `OpenAiChat` adapter; `deepseek-` model ids disable thinking in tool conversations (`adapters.rs:548-556`) | Tool loop works in fixture; adapter replays tool history | Broker credential + capability registry consent; failover billing opt-in | Shared quota codes, e.g. `insufficient_quota` → `QuotaExhausted` | Fixture (`provider_tool_loop.rs:21`, `:51`) |
| Anthropic Claude (subscription Claude Code) | Adapter + OAuth token store exist (`adapters.rs:226`; `cli/subscription_auth.rs`; `cli/live_smoke.rs:491-493`) but no production runner/chat route selection; route file rejects non-compatible provider | `AnthropicMessages` builds tool definitions but rejects replayed tool history (`adapters.rs:409-421`), so the second tool turn fails closed | Per-account experimental opt-in exists in subscription/live-smoke paths only; not wired to runner/chat | Shared classifier only; subscription exhaustion payloads not mapped | Source only / fixture live-smoke components; production route missing |
| OpenAI Codex (subscription) | `openai_subscription`/Responses experimental adapter exists (`adapters.rs:193`; live smoke/quota probe) but no production runner/chat route; route file rejects non-compatible provider | `OpenAiResponses` builds tools but rejects replayed tool history (`adapters.rs:409-421`) | Per-account experimental opt-in in subscription paths only; no silent paid fallback | Shared classifier only; no Codex plan-quota exhaustion mapping | Source only / fixture live-smoke components; production route missing |
| Mistral API | Works through `openai_compatible` route + `OpenAiChat` adapter; fixture enforces Mistral request rules | Tool loop and quota handover tool exchange work in fixture | Broker credential + registry consent; failover billing opt-in | Shared quota codes | Fixture (`provider_tool_loop.rs:36`, `:51`) |

Routing priority is not implemented as policy: `provider_route` orders primary plus operator-listed failover routes, and chat lists models on one route/account. Consent is enforced per provider call through the broker/capability gate (`runner.rs:1273-1310`); stored route policy can narrow paid fallback (`failover.rs:298-340`). The mandatory default order DeepSeek → Claude → Codex → Mistral must be encoded by the later routing slice; it is not authority for a live account or paid substitution.

## Safety blockers and gaps

1. Production runner/chat hardcode `OpenAiCompatible` adapter/provider kind, so Claude and Codex cannot complete a tool task through the runner; `supports_history` only allows replayed tool exchanges on `OpenAiChat`.
2. The model tool loop exposes only `read_test_report`; repository read/edit/command tooling is CLI-only and not bound to the model loop, so no tested diff can be produced yet.
3. Failover is limited to `QuotaExhausted` after a confirmed read; first-turn quota exhaustion, `RateLimited`, auth failures, context overflow and chat replies do not automatically continue on the next eligible route.
4. Handover context drops plan/progress, pending work, diff references, tool receipts, test results and remaining budget; only the objective and task/checkpoint metadata reach the target route.
5. Chat has no tool-result continuation, no checkpoint and no failover; interrupted streams are failed on restart.
6. Route-gate candidates declare `supports_tools: false` and a single hardcoded provider; route policy cannot yet express the required four-route priority.
7. No live provider evidence exists for four-route job execution or real session-limit handover; all failover evidence is fixture/fault-injection.
8. No budget gate exists inside the report/tool loop (`PolicyRequest.budget_exhausted` is hardcoded `false` at `crates/impkeeper-runtime/src/lib.rs:1044`; `DispatchControls` has no budget field), so over-budget tool-loop refusal needs new plumbing rather than reusing the existing gate.
9. The effect journal is marked `dispatched` before the job runs (`runner.rs:2392-2415`, then `runtime lib.rs:1082-1098`); any repository-confinement or path denial for a new tool must be checked before `dispatch_gate` or it would already write a dispatched row.
10. `finish_continuation` passes `confirmed = true` literally to `finish_waiting` (`runner.rs:3190-3202`); a generalized multi-turn loop must pass the real confirmation state to keep failover-after-confirmed-effect sound.

### Plan review additions (2027-01-02)

Found by source inspection after the audit; no new tests. The [delivery sequence](self-hosting.md#delivery-sequence-after-audit) assigns each item.

12. `read_idem_key` contains only project, task, attempt and the fixed tool name, so repeated calls in one attempt would collide (FT-01b).
13. `finish_waiting` fails over only while the task has no earlier handover, so a chain of more than two routes cannot complete (FT-03).
14. Goal text is capped at 512 characters and model text at 4096 bytes per turn; a second tool call in one turn is `InvalidStream` (FT-01b).
15. The runner refuses a payload or receipt that redaction would change, so source files with secret-like fixtures may be unreadable (FT-01b).
16. `toolchain-run` accepts one `.rs` file, 30 seconds of compile time and 256 output bytes, and its sandbox denies sockets; Cargo builds and loopback tests need their own design (FT-04b).
17. No production Git worktree allocation exists (FT-04a).

The FT-01 objective below names budget refusal while its acceptance test excludes it. The acceptance test governed FT-01; budget refusal belongs to FT-01b, not FT-03.

The audited SHA is a pre-rebase commit outside `master` history. Runtime `lib.rs`, `runner.rs`, `chat.rs` and the provider crate are identical at `29a6aa86`.

## Commands and outcomes (offline, disposable fixtures)

- `cargo test -p impkeeper-cli --test conversations a_requested_read_is_one_linked_task_with_one_confirmed_effect --locked --offline` — passed (1 passed, 17 filtered out, 2.93s). Confirms chat read task, confirmed effect, restart history; demonstrates single-turn chat boundary.
- `cargo test -p impkeeper-orchestrator --test runner_failover quota_error_switches_to_route_b_without_repeating_the_read --locked --offline` — passed (1 passed, 40 filtered out, 5.68s). Confirms runner quota failover after confirmed read with one confirmed effect.
- No live provider calls, credentials, account changes, spending or remote CI runs were performed. Remote CI is not claimed.

## FT-01 next slice

**Objective:** turn the headless runner's single fixed report exchange into a bounded, policy-bound tool-turn loop that dispatches one repository-confined read tool and feeds its scoped result back to the model for another turn; denial, stop, steering invalidation, stale lease or exhausted budget produces zero file reads and zero journal dispatch. Keep `read_test_report` unchanged as a regression path.

**Allowed files:** `crates/impkeeper-runtime/src/lib.rs`, `crates/impkeeper-orchestrator/src/runner.rs`, `crates/impkeeper-cli/src/run.rs` and `crates/impkeeper-cli/src/serve.rs` (tool-job construction boundary), new/updated tests under `crates/impkeeper-orchestrator/tests/` and `crates/impkeeper-cli/tests/provider_tool_loop.rs`, plus one evidence record under `docs/packages/evidence/` and the beta next-action row. No route-file, storage-schema, provider-adapter or UI changes in this slice. A repository-read tool may instead be built in-process in `runner.rs`; either way the path check must precede the dispatch journal write.

**Tools and budget:** one session, local Git, graphify, locked offline Cargo tests and loopback fixtures only; no credentials, live requests, paid fallback, network, production state or schema migration. Target one focused acceptance test plus existing regression tests.

**Acceptance test:** a loopback fixture provider issues a repository-confined read tool call; the tool result is replayed with the matching tool-call id to a second model turn that produces the final answer; exactly one confirmed dispatch/journal entry exists and a restart does not repeat it. Denial/stop/steering/stale-lease cases return the fixed refusal with no file content read and no dispatched journal row; confinement/path refusal runs before the dispatch gate. Existing `read_test_report` tool-loop and failover tests still pass; DeepSeek/Mistral loopback paths still work through `openai_compatible`. Over-budget tool-loop refusal stays out of this slice (no budget plumbing exists yet) and belongs with FT-03. Anthropic/Codex route selection remains FT-02.

## Handoff

FT-00 is complete with audit evidence above. Stop before FT-01 implementation; next session executes FT-01 under standing owner approval.
