# SynapBench

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="Assets/brand/github/readme-hero-dark.png 1x, Assets/brand/github/readme-hero-dark@2x.png 2x">
  <source media="(prefers-color-scheme: light)" srcset="Assets/brand/github/readme-hero-light.png 1x, Assets/brand/github/readme-hero-light@2x.png 2x">
  <img alt="SynapBench – an agent runtime and orchestrator. Tasks that outlive models, sessions and limits." src="Assets/brand/github/readme-hero-dark.png">
</picture>

**An independent, Linux-native AI agent runtime and orchestrator.**

*Tasks that outlive models, sessions and limits.*

> Project status, phases and gates are tracked in the [roadmap](docs/roadmap.md) and [work plan](docs/work-plan.md).

## What is SynapBench?

SynapBench is a self-hosted, Linux-native agent runtime designed as a long-term alternative to existing agent applications such as Hermes. It runs as a background service independent of any user interface, and exposes the same interface to a native Linux desktop app and a remote web UI. Work is persisted as tasks that survive model changes, session rotation, quota exhaustion, process restarts and UI disconnects.

The runtime is intended for coding (vibe coding), general tasks, browser automation, infrastructure and SSH work, smart home management, and advanced scheduling or event triggers. It is built for one self-hosted owner with multiple projects, provider accounts, concurrent tasks, agents and clients.

The primary optimization target is **outcome quality and resource use per successfully completed task**, not cost per individual model call. Retries, failed attempts, compression, subagents, verification and recovery are counted per validated success.

## Design principles

- **Independent runtime.** SynapBench owns its orchestration, tasks, sessions, context, provider abstraction, security and UI; existing agent applications are not required ([ADR 0001](docs/adr/0001-independent-runtime.md)).
- **Authority is enforced by the runtime.** Policy, approvals, permissions and project boundaries are enforced in code, never by model instructions or prompt text ([ADR 0003](docs/adr/0003-runtime-enforced-authority.md)).
- **Security and isolation first.** Project roots, credentials, tools and remote access are isolated. Secrets are injected by a broker into authorized targets and never placed in model prompts, logs, checkpoints or telemetry.
- **Correctness and recovery.** Current task state and redacted append-only events commit atomically in SQLite/WAL ([ADR 0002](docs/adr/0002-state-and-events.md)). Checkpoints record progress; uncertain external effects are reconciled rather than blindly retried, and duplicate effects are avoided ([ADR 0004](docs/adr/0004-task-recovery.md)).
- **Context rebuilt from authoritative sources.** Deterministic filtering, caching and structured results come first; semantic compression and session rotation are controlled fallbacks ([ADR 0005](docs/adr/0005-context-authority.md)).
- **Local-first and self-hosted.** No mandatory cloud account, container runtime, external database, hosted sync or product telemetry. Persistent data and diagnostics stay on owner infrastructure; local inference via Ollama remains an option.
- **Cautious self-optimization.** Proposals for persistent behavior changes require evidence, regression tests and a rollback path; `Suggest` is the default and nothing applies automatically ([ADR 0006](docs/adr/0006-optimization-authority.md)).
- **Extensible without diluting authority.** Skills, plugins, MCP, hooks and workflow templates are separate extensions; installation, activation and execution are distinct steps ([ADR 0007](docs/adr/0007-extension-lifecycle.md)).

## Capabilities

The following describes the target design; the [project brief](docs/agent-harness-project-brief.md) and decision records hold the detailed requirements.

- **Providers and routing.** Anthropic, OpenAI, Mistral, Gemini, Kimi and DeepSeek, plus optional Ollama and configurable compatible endpoints. Officially supported API key and OAuth flows only, multiple accounts per provider, normalized streaming/tool-call/usage/error contracts, dynamic capability registry, configurable budgets, quota-aware routing, automatic failover across authorized routes and checkpointed waits at unknown reset times. Paid API fallback only with explicit authorization; provider limits are never bypassed.
- **Persistent tasks and orchestration.** Queue, task state machine (`queued`, `running`, `waitingForApproval`, `waitingForQuota`, `retrying`, `paused`, `completed`, `failed`, `cancelled`), attempts, sessions, subagents with separate context budgets, scheduler, event triggers, checkpoints, restart/resume, pause/cancel/steer and idempotent recovery.
- **Context engine.** Token budgeting, structured tool results, CLI output filtering, code indexing with Tree-sitter/LSP, lazy loading, prompt caching, redacted project-scoped raw references, semantic compression only when needed and session rotation with structured handover. Example initial policy: compress at 65% utilization, rotate after three compressions instead of a fourth.
- **Knowledge and memory.** Global memory holds only general preferences, knowledge and working practices. Project facts live exclusively in versioned project files with a derived, project-isolated index; project A's data is never retrievable from project B.
- **Tools and extensions.** Shell, file operations, browser automation (isolated Playwright worker), MCP (stdio and Streamable HTTP), skills (`SKILL.md`), plugins, hooks, agent and workflow templates, provider adapters, output filters and context processors. `AGENTS.md` and `CLAUDE.md` are read; compatibility adapters for Hermes, Claude Code and Codex are targets, not claimed support.
- **Vault and remote access.** Encrypted credential vault with a secret broker, scoped and expiring grants, approvals, audit logs, encrypted backups and emergency stop. Remote access over TLS with explicit network selection, secure owner enrollment, revocable device sessions and no default passwords or automatic public exposure. The same service supports workstations and headless servers.
- **Interface.** One shared design system for the Tauri 2 desktop app and the web UI: quiet chat, activity stream, inspector, collapsed-by-default details, live diffs, subagent activity, approval inbox, selectable workspace presets, keyboard-first navigation, dark/light/system themes and reduced motion. The UI can disconnect without stopping tasks, and reconnects replay events from a cursor.
- **Telemetry and analytics.** Project-scoped measurements at request, tool, phase, task, attempt, session, agent and project level, with every value labelled measured/provider-reported, calculated, estimated or unknown. Hidden chain-of-thought is never stored or shown; default collection excludes prompts and raw outputs.
- **Self-optimization.** Observe → analyze → propose → regression-test → adopt or roll back, covering instructions, skills, routing, context strategy and subagent workflows without changing user instructions, security rules or project isolation.

## Architecture direction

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

**Proposed stack:** Rust (Tokio, Axum) for the runtime, API, CLI and desktop backend; SQLite with WAL, migrations, tested backups and FTS5; Tauri 2 with a shared React/TypeScript UI (Vite, Tailwind, Radix, Motion, TanStack Query, Zustand); versioned REST/JSON + OpenAPI with SSE for live events; `systemd --user` with config in `~/.config/synapbench/` and data in `~/.local/share/synapbench/`; one modular monorepo with browser, shell, plugin and MCP execution isolated in separate processes. Python is permitted only for justified optional workers, never as a core dependency.

## Roadmap

Current status, acceptance checks and gates live in the [roadmap](docs/roadmap.md) and [work plan](docs/work-plan.md). The program is organized into these phases:

| Phase | Work packages |
|---|---|
| Discovery | WP00 provider/license/threat discovery, ADRs, storage/recovery/isolation/provider/UI prototypes |
| Foundation | WP01 workspace/contracts/CI, WP10 event schema, WP12 UI mockups |
| Security and runtime | WP02 policy and vault, WP03 provider adapters, WP04 runtime and tools |
| Orchestration | WP05 orchestrator, WP06 quota and failover, WP07 context engine |
| MVP demonstration | Selected WP02–WP10, WP12 and WP13 slices |
| Product completion | WP08 knowledge/memory, WP09 extensions, WP10 analytics, WP11 adaptive router, WP13 live UI |
| Optimization | WP14 self-optimization (Suggest default) |
| Release | WP15 integration, packaging, upgrade/restore, independent reviews |

**MVP gate:** a complete coding task must survive a restart, fail over from provider A to provider B on a simulated quota error without repeating completed effects, be reconnected from a second device over TLS with event replay, deny cross-project access and unauthorized clients, and produce a usage report — with authorized live smoke evidence for both providers, not fixtures alone.

## Repository layout

| Path | Contents |
|---|---|
| [`docs/agent-harness-project-brief.md`](docs/agent-harness-project-brief.md) | Original requirements and target architecture |
| [`docs/roadmap.md`](docs/roadmap.md) | Consolidated phases, gates and risks |
| [`docs/work-plan.md`](docs/work-plan.md) | Work plan index: MVP scenario, delivery sequence, open decisions; topic acceptance checks in `docs/work-plan/` |
| [`docs/round-*-decisions.md`](docs/round-1-decisions.md) | Planning round decision records |
| [`docs/adr/`](docs/adr/README.md) | Architectural decision records |
| [`docs/discovery/`](docs/discovery/README.md) | Discovery evidence: provider matrix, reuse/licenses, threat model |
| [`docs/packages/`](docs/packages/README.md) | Work package briefs |
| [`spikes/`](spikes/) | Disposable prototype experiments |
| [`Assets/`](Assets/Info.md) | Brand kit (symbol, app icon, logos, favicons, GitHub hero and social preview) |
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
