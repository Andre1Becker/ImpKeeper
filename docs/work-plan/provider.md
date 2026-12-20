# Provider acceptance checks

Part of the [SynapBench work plan](../work-plan.md).

- WP03: Test six cloud contracts, Ollama, a configurable compatible endpoint, distinct Laya and Jev decision contracts and experimental Gemini account fixtures. Simulate expiry and revocation without paid substitution.
- WP03/WP11/WP13: Add a model to a fixture catalog. Verify a single prompt across repeated refreshes and restart, no calls before consent, persistent decline, later opt-in and unchanged project, pinning and spending constraints.
- WP06: Race concurrent reservations against one budget. Exercise unknown resets, bounded waits, pinned routes, disallowed providers, transient outages and safe resumption. Verify no overspend or repeated tool effect.
- WP03 live smoke (Round 20): before any live provider call, the route-aware, currency-neutral live-call policy and live-smoke harness authorize one explicit run under the recorded API-key or subscription ceilings, record usage and cost or plan-quota use, refuse currency drift and paid fallbacks, and keep default CI live-call-free.
- WP11: Compare System 1 routing against rules with identical workloads. Test ambiguous scores, unavailable services and local-only projects. Report validated task success, total cost and latency.
