# ADR 0157 — WP05 default quota-wait backoff starts at 10 seconds

- Status: accepted 2026-12-25 (owner decision); fixture-backed only, no live provider call.
- Context: A provider route file without a `failover.wait` object used a backoff base of 1,000 ms. After a quota or rate-limit failure without a reported reset, `impkeeper serve` retried the primary route ([ADR 0146](0146-wp05-quota-wake-primary-retry.md)) after about 1 to 2 s.
- Decision: The default `base_ms` is 10,000 ms. Maximum delay (60,000 ms), attempts (5), jitter divisor and wait limit are unchanged. A provider-reported reset and an explicit `wait` object are unchanged. The runner contract moves from 28 to 29.
- Consequences: The first retry without a reported reset is due after 10 to 13 s.
