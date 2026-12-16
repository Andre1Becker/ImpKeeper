# Round 2 — Architecture and licensing

The owner accepted all Round 2 recommendations. Q11 takes effect now. Q12–Q21 define the design direction; WP00 must validate the technical choices before implementation. This record does not authorize network changes, live accounts or spending.

| Question | Source | Decision |
|---|---|---|
| Q11 | Accepted recommendation | Adopt [Apache-2.0](../LICENSE), resolving Q4. Prefer explicit patent and contribution terms over MIT's simpler redistribution rules. Use [contribution guidelines](../CONTRIBUTING.md) without a mandatory CLA. |
| Q12 | Accepted recommendation | Use Rust for the runtime, API, CLI and desktop backend. Use TypeScript for UI and Playwright. Permit Python for justified optional workers only, not as a core dependency. |
| Q13 | Accepted recommendation | Build one modular service. Separate browser, shell, untrusted plugin and MCP execution into isolated processes. Require measurements before extracting services. |
| Q14 | Accepted recommendation | Use a monorepo. Add apps, crates, shared UI and client packages, workers, migrations, tests, benchmarks, spikes and docs incrementally, not as empty scaffolding. |
| Q15 | Accepted recommendation | Use SQLite with WAL, migrations, tested backups and FTS5. Keep credential references in storage, secrets in the encrypted vault, large artifacts on disk and project knowledge in versioned files with a derived index. Evaluate vectors separately. |
| Q16 | Accepted recommendation | Commit state changes and redacted append-only events atomically. Use current state for queries, not full event sourcing. See [ADR 0002](adr/0002-state-and-events.md). |
| Q17 | Accepted recommendation | Share one versioned REST/JSON API with OpenAPI clients and SSE for live events. Use HTTPS remotely. Consider local Unix sockets and add WebSockets only for justified bidirectional needs. Keep desktop and web features equivalent except OS integrations. |
| Q18 | Accepted recommendation | Offer local, LAN, private network and HTTPS reverse-proxy modes at setup. Require explicit network selection, secure owner enrollment, remote TLS, authentication and revocable sessions. No default passwords, automatic public exposure, mandatory cloud account or relay. |
| Q19 | Accepted recommendation | Prototype Tauri 2 and a shared React/TypeScript UI with Vite, Tailwind, Radix, Motion, TanStack Query and Zustand. Compare Monaco and CodeMirror under Linux WebKit before selecting an editor. |
| Q20 | Accepted recommendation | No required containers, cluster, Redis, PostgreSQL, Elasticsearch, external vector store, cloud registration, hosted sync or analytics service. Optional integrations must not block a basic installation. |
| Q21 | Accepted recommendation | Store persistent data and diagnostics on owner infrastructure by default. No automatic external product telemetry or sync. Send only necessary authorized context to model providers. Preserve local inference as an option. |
