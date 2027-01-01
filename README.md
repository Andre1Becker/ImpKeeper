# ImpKeeper

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="Assets/brand/github/readme-hero-dark.png 1x, Assets/brand/github/readme-hero-dark@2x.png 2x">
  <source media="(prefers-color-scheme: light)" srcset="Assets/brand/github/readme-hero-light.png 1x, Assets/brand/github/readme-hero-light@2x.png 2x">
  <img alt="ImpKeeper – an agent runtime and orchestrator. Tasks that outlive models, sessions and limits." src="Assets/brand/github/readme-hero-dark.png">
</picture>

**An independent, Linux-native AI agent runtime and orchestrator.**

*Tasks that outlive models, sessions and limits.*

ImpKeeper was formerly named SynapBench.

> [!WARNING]
> **Early, under active development.** Discovery, foundation, security/vault, provider adapters and runtime tools are complete within their fixture-only scope; orchestration, context, knowledge, extensions and the interface are being built slice by slice. Nearly all evidence comes from offline fixtures — the MVP demonstration was accepted with stated limits on 2026-12-27, but ImpKeeper is not ready for everyday use. Current state: [MVP task list](docs/mvp-task-list.md) and [roadmap](docs/roadmap.md).

## What is ImpKeeper?

ImpKeeper is a self-hosted, Linux-native agent runtime designed as a long-term alternative to existing agent applications such as Hermes. It runs as a background service independent of any user interface, and exposes the same interface to a native Linux desktop app and a remote web UI. Work is persisted as tasks that survive model changes, session rotation, quota exhaustion, process restarts and UI disconnects.

The runtime is intended for coding (vibe coding), general tasks, browser automation, infrastructure and SSH work, smart home management, and advanced scheduling or event triggers. It is built for one self-hosted owner with multiple projects, provider accounts, concurrent tasks, agents and clients.

The primary optimization target is **outcome quality and resource use per successfully completed task**, not cost per individual model call. Retries, failed attempts, compression, subagents, verification and recovery are counted per validated success.

## Where it stands today

What exists in the repository and runs in CI — fixture-backed unless stated otherwise:

- **Durable storage and replay.** A Rust workspace with SQLite/WAL storage, atomic task state plus redacted append-only events, signed replay cursors and a read-only `impkeeper doctor` installation check.
- **Security boundary.** Policy engine, encrypted vault, secret broker, approvals, hash-chained audit log, sandbox and a TLS remote-access boundary (WP02).
- **Provider adapters.** Adapters for six providers with a capability registry, model consent, a currency-neutral live-call policy and an HTTPS transport. Owner-executed live smoke runs exist for a DeepSeek API key and for the experimental OpenAI Codex and Anthropic Claude Code subscription routes (WP03).
- **Runtime and tools.** Policy-mediated tool dispatch, MCP client (stdio and HTTP), browser, shell, dry-run and bounded worker-pool fixtures (WP04).
- **Orchestration.** Persistent queue, leases, checkpoints, journal, restart recovery, controls, delegation, session handover, quota failover, a headless `impkeeper run` runner and an `impkeeper serve` service loop with a product API with scoped reads and controls and SSE replay on a loopback route (WP05, WP06).
- **Context, knowledge and extensions.** Context engine with profiles and benchmarks, project-isolated knowledge and memory lifecycle, and extension management with lockfile, workers, hooks and approvals (WP07–WP09).
- **Interface.** The React/TypeScript Workbench has a Tauri 2 wrapper and uses Signature by default. Service-backed panels cover vault locking and unlocking, grant inspection and revocation, quota, autonomy overrides, analytics, task ETA and recommendation previews. Fixture and loopback tests cover these bindings, not a full deployment. Other views, including the activity office, still use fixtures (WP12, WP13, WP17).

The [MVP demonstration](docs/mvp-task-list.md) was accepted with limits. The [Linux beta](docs/work-plan/beta-release-ready.md) is not ready. WP10 has a performance registry and WP11 supports ranking and advisory recommendations in fixtures. Remaining work includes trace coverage, routing integration and benchmarking, Workbench controls, live verification and release packaging.

## Build from source

Requirements: Rust 1.98.1 (pinned in `rust-toolchain.toml`), Node.js 22.12 or newer for the UI, and the WebKitGTK 4.1/GTK 3 development packages for the desktop wrapper. Everything below runs offline; live provider calls are disabled by default.

```sh
# Build and test the Rust workspace
cargo build --workspace --locked
cargo test --workspace --all-targets --locked

# Create a database, run the fixture demo and check the installation
cargo run --locked -p impkeeper-cli -- migrate --db target/demo.sqlite
cargo run --locked -p impkeeper-fixture -- demo --db target/demo-events.sqlite
cargo run --locked -p impkeeper-cli -- doctor --db target/demo.sqlite

# List all commands, including the WP02–WP05 fixture scenarios
cargo run --locked -p impkeeper-cli -- --help

# Build and preview the fixture-backed web UI
(cd ui && npm ci && npm run build && npm run preview)

# Or pack the built UI for a service host (target/package/)
(cd ui && npm ci) && python3 scripts/package-ui.py
```

The [CI workflow](.github/workflows/ci.yml) is the complete list of reproducible checks. UI commands, the desktop build and smoke tests are described in [`ui/README.md`](ui/README.md); live provider smoke runs need owner authorization and follow the [live-smoke runbook](docs/runbooks/live-smoke.md).

## Design principles

- **Independent runtime.** ImpKeeper owns its orchestration, tasks, sessions, context, provider abstraction, security and UI; existing agent applications are not required ([ADR 0001](docs/adr/0001-independent-runtime.md)).
- **Authority is enforced by the runtime.** Policy, approvals, permissions and project boundaries are enforced in code, never by model instructions or prompt text ([ADR 0003](docs/adr/0003-runtime-enforced-authority.md)).
- **Security and isolation first.** Project roots, credentials, tools and remote access are isolated. Secrets are injected by a broker into authorized targets and never placed in model prompts, logs, checkpoints or telemetry.
- **Correctness and recovery.** Current task state and redacted append-only events commit atomically in SQLite/WAL ([ADR 0002](docs/adr/0002-state-and-events.md)). Checkpoints record progress; uncertain external effects are reconciled rather than blindly retried, and duplicate effects are avoided ([ADR 0004](docs/adr/0004-task-recovery.md)).
- **Context rebuilt from authoritative sources.** Deterministic filtering, caching and structured results come first; semantic compression and session rotation are controlled fallbacks ([ADR 0005](docs/adr/0005-context-authority.md)).
- **Local-first and self-hosted.** No mandatory cloud account, container runtime, external database, hosted sync or product telemetry. Persistent data and diagnostics stay on owner infrastructure; local inference via Ollama remains an option.
- **Cautious self-optimization.** Proposals for persistent behavior changes require evidence, regression tests and a rollback path; `Suggest` is the default and nothing applies automatically ([ADR 0006](docs/adr/0006-optimization-authority.md)).
- **Extensible without diluting authority.** Skills, plugins, MCP, hooks and workflow templates are separate extensions; installation, activation and execution are distinct steps ([ADR 0007](docs/adr/0007-extension-lifecycle.md)).

## Target capabilities

The following describes the target design for 1.0, not the current state; the [project brief](docs/agent-harness-project-brief.md) and decision records hold the detailed requirements.

- **Providers and routing.** Anthropic, OpenAI, Mistral, Gemini, Kimi and DeepSeek, plus optional Ollama and configurable compatible endpoints. Officially supported API key and OAuth flows only, multiple accounts per provider, normalized streaming/tool-call/usage/error contracts, dynamic capability registry, configurable budgets, quota-aware routing, automatic failover across authorized routes and checkpointed waits at unknown reset times. Paid API fallback only with explicit authorization; provider limits are never bypassed.
- **Persistent tasks and orchestration.** Queue, task state machine, attempts, sessions, subagents with separate context budgets, scheduler, event triggers, checkpoints, restart/resume, pause/cancel/steer and idempotent recovery.
- **Context engine.** Token budgeting, structured tool results, CLI output filtering, code indexing with Tree-sitter/LSP, lazy loading, prompt caching, redacted project-scoped raw references, semantic compression only when needed and session rotation with structured handover.
- **Knowledge and memory.** Global memory holds only general preferences, knowledge and working practices. Project facts live exclusively in versioned project files with a derived, project-isolated index; project A's data is never retrievable from project B.
- **Tools and extensions.** Shell, file operations, browser automation (isolated Playwright worker), MCP (stdio and Streamable HTTP), skills (`SKILL.md`), plugins, hooks, agent and workflow templates, provider adapters, output filters and context processors. `AGENTS.md` and `CLAUDE.md` are read; compatibility adapters for Hermes, Claude Code and Codex are targets, not claimed support.
- **Vault and remote access.** Encrypted credential vault with a secret broker, scoped and expiring grants, approvals, audit logs, encrypted backups and emergency stop. Remote access over TLS with explicit network selection, secure owner enrollment, revocable device sessions and no default passwords or automatic public exposure. The same service supports workstations and headless servers.
- **Interface.** One shared design system for the Tauri 2 desktop app and the web UI: quiet chat, activity stream, inspector, collapsed-by-default details, live diffs, subagent activity, approval inbox, selectable interface levels and workspace presets, keyboard-first navigation, dark/light/system themes and reduced motion. The UI can disconnect without stopping tasks, and reconnects replay events from a cursor. An Android mobile companion is proposed (WP16).
- **Telemetry and analytics.** Project-scoped measurements at request, tool, phase, task, attempt, session, agent and project level, with every value labelled measured/provider-reported, calculated, estimated or unknown. Hidden chain-of-thought is never stored or shown; default collection excludes prompts and raw outputs.
- **Self-optimization.** Observe → analyze → propose → regression-test → adopt or roll back, covering instructions, skills, routing, context strategy and subagent workflows without changing user instructions, security rules or project isolation.

## Architecture

The target architecture from the [project brief](docs/agent-harness-project-brief.md):

```mermaid
flowchart TD
  UI[Linux Desktop / WebUI] --> API[Authenticated API / SSE Event Stream]
  API --> OR[Orchestrator / Scheduler]
  OR --> RT[Agent Runtime / Session Manager]
  RT --> CX[Context Engine / Knowledge]
  RT --> MR[Model Router / Quota Manager]
  MR --> PA[Provider Adapters]
  RT --> TE[Tool Engine / Extensions]
  TE --> SB[Policy Engine / Secret Broker]
  SB --> VA[Encrypted Vault]
  RT --> DB[Persistent Task and Event Store]
  CX --> DB
  MR --> DB
  TE --> DB
  DB --> AN[Telemetry / Analytics]
  AN --> SO[Self-Optimization Engine]
  SO --> OR
```

**Implemented stack:** a Rust 2024-edition Cargo workspace (`impkeeper-core`, `-storage`, `-security`, `-providers`, `-runtime`, `-orchestrator`, `-context`, `-knowledge`, `-extensions`, `-cli`, `-fixture`) using SQLite with WAL and FTS5 (bundled `rusqlite`), `rustls` for TLS and `clap` for the CLI; a shared React 19/TypeScript UI built with Vite, and a Tauri 2/WebKitGTK desktop wrapper around the same bundle. Further stack elements from the brief — `systemd --user` service with config in `~/.config/impkeeper/` and data in `~/.local/share/impkeeper/`, versioned REST/JSON with OpenAPI — remain the direction for parts not built yet. Browser, shell, plugin and MCP execution run in separate processes; Python is permitted only for justified optional workers, never as a core dependency.

## Roadmap

Package status, acceptance checks and gates live in the [roadmap](docs/roadmap.md) and [work plan](docs/work-plan.md); per-slice evidence is in the [package briefs](docs/packages/README.md).

| Phase | Work packages | State |
|---|---|---|
| Discovery | WP00 provider/license/threat discovery, ADRs, prototypes | Complete |
| Foundation | WP01 workspace/contracts/CI, WP10 event schema, WP12 UI concepts | WP01 complete; Workbench shell selected |
| Security and runtime | WP02 policy and vault, WP03 provider adapters, WP04 runtime and tools | Complete (fixture scope); live smoke runs recorded |
| Orchestration | WP05 orchestrator, WP06 quota and failover, WP07 context engine | In progress |
| MVP demonstration | Selected WP02–WP10, WP12 and WP13 slices | Accepted with stated limits (2026-12-27) |
| Product completion | WP08 knowledge, WP09 extensions, WP10 analytics, WP11 router, WP12 interface, WP13 live UI, WP16 mobile, WP17 activity office | WP08–WP13 and WP17 in progress; WP16 proposed |
| Conversations | WP18 project chat | Complete within [documented limits](docs/packages/WP18-conversations.md) |
| Optimization | WP14 self-optimization (Suggest default) | Planned — brief drafted |
| Release | WP15 integration, packaging, upgrade/restore, independent reviews | In progress |

**MVP acceptance scenario:** a complete coding task must survive a restart, fail over from provider A to provider B on a simulated quota error without repeating completed effects, be reconnected from a second device over TLS with event replay, deny cross-project access and unauthorized clients, and produce a usage report — with authorized live smoke evidence for both providers, not fixtures alone.

## Repository layout

| Path | Contents |
|---|---|
| [`crates/`](crates/) | Rust workspace: core, storage, security, providers, runtime, orchestrator, context, knowledge, extensions, CLI and fixture crates |
| [`migrations/`](migrations/) | Versioned SQLite schema migrations |
| [`ui/`](ui/README.md) | Shared design system, web shell and Tauri 2 desktop wrapper |
| [`fixtures/`](fixtures/) | Synthetic fixture projects and data for reproducible tests |
| [`prototypes/`](prototypes/), [`spikes/`](spikes/README.md) | UI prototypes and disposable discovery experiments |
| [`scripts/`](scripts/) | Commit policy check and probes |
| [`docs/agent-harness-project-brief.md`](docs/agent-harness-project-brief.md) | Original requirements and target architecture |
| [`docs/mvp-task-list.md`](docs/mvp-task-list.md) | MVP acceptance state and post-MVP follow-ups |
| [`docs/roadmap.md`](docs/roadmap.md) | Package status, phases, gates and risks |
| [`docs/work-plan.md`](docs/work-plan.md) | MVP scenario, delivery sequence and open decisions; topic acceptance checks in `docs/work-plan/` |
| [`docs/packages/`](docs/packages/README.md) | Work package briefs with per-slice evidence |
| [`docs/contracts/`](docs/contracts/) | Versioned interface contracts between packages |
| [`docs/adr/`](docs/adr/README.md) | Architectural decision records |
| [`docs/round-*-decisions.md`](docs/round-1-decisions.md) | Planning round decision records |
| [`docs/discovery/`](docs/discovery/README.md) | Discovery evidence: provider matrix, reuse/licenses, threat model |
| [`docs/runbooks/`](docs/runbooks/live-smoke.md) | Operator runbooks |
| [`Assets/`](Assets/Info.md) | Brand kit (neon imp emblem, app icon, logos, favicons, GitHub hero and social preview, master SVGs and generator) |
| [`GLOSSARY.md`](GLOSSARY.md) | Shared domain vocabulary |
| [`CONTRIBUTING.md`](CONTRIBUTING.md) | Contribution rules |
| [`AGENTS.md`](AGENTS.md) | Rules for development agents working in this repository |

## Contributing

Read [CONTRIBUTING.md](CONTRIBUTING.md) and the [work plan](docs/work-plan.md) before opening a change; discuss changes to scope, security boundaries or public interfaces first.

- Write in English and keep each change focused.
- Provide reproducible checks and actual results; distinguish simulated behavior from live tests and state untested risks.
- Use synthetic examples only. Never commit credentials, private project data or sensitive logs.
- Identify third-party material with its source, license and required notices.
- Use Conventional Commits with a DCO `Signed-off-by` trailer (following [Round 10](docs/round-10-decisions.md)); contributions are licensed under Apache-2.0.

Please do not report security vulnerabilities in public issues; avoid posting credentials or exploitable details publicly.

## License

Licensed under the [Apache License 2.0](LICENSE). You retain your copyright; contributions are accepted under the same license as described in [Section 5](LICENSE) and in [CONTRIBUTING.md](CONTRIBUTING.md).

The ImpKeeper name and the brand assets in [`Assets/brand/`](Assets/brand/README.md) are not covered by Apache-2.0; see [`Assets/brand/LICENSE.md`](Assets/brand/LICENSE.md).
