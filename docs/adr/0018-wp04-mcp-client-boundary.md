# ADR 0018 — Bound the WP04 MCP client to the recorded `2026-07-28` revision

- Status: accepted (WP04 MCP slice, 2026-12-17)
- Context: [Round 8](../../docs/round-8-decisions.md) Q124 requires an MCP client with stdio and Streamable HTTP, version negotiation, tool/resource/prompt discovery, brokered authentication, timeouts, cancellation and lazy connection, with serving disabled by default. The current MCP specification revision on 2026-12-17 is `2026-07-28`, which removed sessions, the GET stream endpoint and server-initiated requests in favour of per-request `_meta` metadata and `server/discover`. The [WP04 brief](../packages/WP04-runtime-tools.md) requires recording the versioned specification before implementation and keeping scope fixture-only.

## Decision

- Implement a fixture-scoped MCP client for the modern `2026-07-28` revision only, recorded in the [MCP contract](../contracts/mcp-contract.md) with dated primary sources. The negotiation handshake is `server/discover` plus `-32022` supported-version selection; there is no `initialize` session.
- Defer legacy `2025-11-25` and earlier handshake compatibility. Dual-era probing adds era detection and legacy session semantics without an in-scope legacy server; a modern `-32022` error never falls back to `initialize`.
- Keep the transport inside `synapbench-runtime::mcp` using the standard library JSON-RPC framing (stdio newline-delimited, loopback Streamable HTTP over TCP). No new dependencies are introduced.
- Execute HTTP requests inside the WP02 broker worker closure for the exact endpoint identity so secret values never reach the client; bound responses, pagination, schemas and tool text; fail closed on identity mismatch, schema rejection, deadline expiry, cancellation or oversized input.
- Keep MCP serving disabled (`MCP_SERVING_ENABLED = false`). Serving and extension activation remain later scope.
- Run the stdio fixture server under the WP02 `mcp` sandbox profile; the Streamable HTTP fixture is loopback-only inside the fixture process.

## Consequences

- The slice can prove lazy connection, negotiation, discovery, brokered auth, denial, deadlines, cancellation, cleanup and untrusted-content handling against real stdio and HTTP fixtures with deterministic clocks.
- Legacy servers and real remote MCP servers with OAuth/TLS are unsupported; `x-mcp-header` mirroring, `$ref` schema resolution, `resources/read`, `prompts/get`, subscriptions and `input_required` remain carry-forward.
- The protocol version constant is versioned in one place; a future revision bump requires contract and fixture updates plus a renewed review of the changed wire shape.
