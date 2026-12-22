# ADR 0106 — WP02 same-origin browser stream acceptance

- Status: accepted under the standing owner approval after implementation CI [51051039181](https://github.com/Andre1Becker/SynapBench/actions/runs/51051039181) passed on `b5e35cb`; independently reviewed (findings applied) and locally verified
- Decision scope: the WP02 remote boundary CSRF/Origin check for GET stream subscriptions (`crates/synapbench-security/src/remote.rs` `authenticate`), the [security contracts](../contracts/security-contracts.md) remote boundary wording and the [product API contracts](../contracts/product-api-contracts.md) authorization-boundary wording; no product API wire version, schema, event type or crate dependency change

## Context

The accepted WP02 remote boundary requires an allowlisted `Origin` header and the session `X-CSRF-Token` on stream subscriptions (contract versions up to 4). A browser making a same-origin GET `fetch` sends no `Origin` header (the Fetch standard adds `Origin` for CORS requests and non-GET/HEAD requests only) and JavaScript cannot set `Origin` itself, while the browser does send the forbidden `Sec-Fetch-Site: same-origin` header. A real browser client of the accepted product API event stream would therefore always be refused with `403 csrf or origin check failed`, and a cross-origin browser fetch cannot work because the boundary sends no CORS headers.

## Decision

- Keep the allowlisted `Origin` requirement for every request that carries an `Origin` header, and keep the session `X-CSRF-Token` requirement unchanged.
- Treat a **GET stream request** (method `GET`, path ending `/events`) with an absent `Origin` as satisfying the origin check only when the `Sec-Fetch-Site` header is `same-origin` (case-insensitive) and the `X-CSRF-Token` matches the session token. The `Sec-Fetch-Site` fetch-metadata header is sent by browsers and cannot be set by page JavaScript; a non-browser client could send it, but still needs the session CSRF token, which a cross-site page cannot read or send (no CORS allowance exists). A missing, same-site, cross-site or `none` signal, a non-allowlisted `Origin` (even with `Sec-Fetch-Site: same-origin`), or a missing/wrong CSRF token still answers `403 {"error":"csrf or origin check failed"}` with the existing audit reason `csrf_or_origin_invalid`.
- State-changing requests keep requiring an allowlisted `Origin`: the absent-`Origin` signal is never accepted on non-GET routes (browsers always send `Origin` on non-GET requests). Non-browser clients that send neither `Origin` nor a matching same-origin GET stream signal keep needing an allowlisted `Origin`, so the accepted fixture and TLS tests are unchanged.

## Consequences

- A same-origin browser page can subscribe to the product API event stream with its HttpOnly session cookie and in-memory CSRF token; a cross-site page cannot set `Sec-Fetch-Site` or the CSRF token and stays refused, and state-changing requests from browsers still carry `Origin` and hit the allowlist check.
- The WP12 live workspace (ADR 0105) works against a same-origin reverse-proxy deployment without CORS headers; no `synapbench serve` CLI or product API wire version changes.
- The rule is a deliberate widening of the Origin check for same-origin GET stream requests only; an independent security review reviewed the boundary change (state-changing scoping, signal variants and audit coverage covered by fixture tests) and its findings were applied before slice acceptance. The boundary does not record a separate origin-source decision for accepted streams; the existing stream audit entries stay unchanged.

## Alternatives rejected

- Accepting any request without an `Origin` header: a non-browser client could then skip the Origin check (it still needs the CSRF token, but the origin allowlist would silently stop applying); the browser-set same-origin signal keeps that boundary.
- Adding CORS headers and a cross-origin API base: wider origin surface and an additional browser security policy change for a deployment where the UI and API share an origin.
- Letting the client set an explicit `Origin` header: `Origin` is a forbidden header name in browsers; the value could not be set from page JavaScript.
