# ADR 0144 — WP05 documented live quota injection at the adapter boundary

- Status: proposed 2026-12-24 under the standing owner approval; fixture-backed only, no live provider call.
- Context: [MVP task list](../../docs/mvp-task-list.md) item 12 and the [MVP demo runbook](../runbooks/mvp-demo.md) section 7 require an executable way to force the documented `429 insufficient_quota` response on the continuation request of a real `--provider-route` run. The loopback fixture provider stands in only for `--base-url/--model/--model-version`; there is no documented way to inject the error at the adapter boundary of the live transport without waiting for a provider to hit its quota.
- Decision:
  - Add the CLI option `--inject-quota-at-request <N>` to `synapbench run` and `synapbench serve`: 1-based N in `1..=64`, refused without `--provider-route` (including together with the loopback trio) and for out-of-range values before any store or database opens.
  - Implement the injection inside the live HTTPS transport (`synapbench_providers::live_transport::LiveHttpsTransport`). After request-target and scheme validation, the transport counts provider HTTP requests of the runner invocation and returns HTTP `429`, `Content-Type: application/json`, body `{"error":{"code":"insufficient_quota","message":"quota exhausted"}}` for the Nth request without resolving the host, opening a socket or starting TLS. Every other request of the invocation goes to the provider unchanged.
  - Count requests per runner invocation: one invocation per `synapbench run` process; in `synapbench serve` each tick's runner invocation resets the count to 1. Fresh tool turns, continuation turns and failover-handover continuation turns count in order. A process-lifetime counter was rejected because it would make the index depend on earlier ticks and retries.
  - Reuse the existing error mapping: the OpenAI-compatible adapter classifies `insufficient_quota` as `quota_exhausted`, the same failure label as a real provider quota `429`, so the accepted failover handover, wait and denied-fallback paths run unchanged.
  - Label the run when the injection fires: `RunnerOutcome` adds `injected_quota` (`true`) and `injected_quota_request` (`N`) after its fixed keys (both absent when no injection fires), the service tick carries them inside its `runner` object, and stderr prints a fixed fault-injection line stating that no provider request was made. An injected run is operator fault injection, never live provider evidence.
  - Bump the runner contract from 24 to 25. No schema, migration, event type, route, provider contract, quota/failover contract, product API contract, UI contract, crate or dependency change.
- Consequences:
  - The owner can exercise the MVP failover and denied-fallback steps against the real route files without waiting for a provider quota and without contacting the provider for the injected request.
  - The provider-side request log proves the injected request never reached any provider endpoint; provider A sees only the turns before N and provider B only the turns after N.
  - The owner-executed live run with real provider credentials and the section 11 checklist entry remain open; loopback TLS fixtures prove the mechanism only.
- Alternatives rejected:
  - A route-file injection field: it would require editing the owner's seeded route file and widen the route-file schema.
  - A provider-adapter error event injected after classification: it would not exercise the transport boundary and would look more like provider evidence.
  - An environment variable or clock/randomness trigger: non-deterministic or hidden operator state; an explicit bounded CLI flag is clearer and validated.
