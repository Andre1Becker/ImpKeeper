# Agent Harness — Project Kickoff

**Version:** 0.1 · 16 December 2026 · Architecture and implementation brief (English translation)

## 1. Mission and requirements

Build an independent, Linux-native, web-based agent runtime as a long-term alternative to Hermes. Support vibe coding, smart home management, infrastructure, browser automation and general tasks. Optimize outcome quality and resource use per successfully completed task, not just cost per model call.

- Give the native Linux desktop app and remote web UI the same interface. Run the background service independently of the UI.
- Support Anthropic, OpenAI, Mistral, Gemini, Kimi and DeepSeek, optionally Ollama for local inference. Design for API keys and OAuth only through officially supported provider interfaces. Support multiple accounts, configurable budgets and automatic failover.
- Persist tasks; support subagents, scheduling, event triggers, checkpoints, automatic resumption and session rotation.
- Integrate Headroom/RTK-style optimization, adaptive model selection, telemetry, self-optimization, a credential vault, skills, plugins and MCP.
- Isolate projects strictly. Only general knowledge and working preferences may be shared through memory.

## 2. Target architecture

```mermaid
flowchart TD
  UI[Linux Desktop / WebUI] --> API[Authenticated API / Event Stream]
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

**Proposed stack:** Rust runtime, Tokio, Axum, SQLite/WAL with migrations, optional sqlite-vec, Tauri 2, React/TypeScript, Tailwind/Radix, Motion, WebSocket/SSE, `systemd --user`, Playwright as an isolated browser worker and Linux Secret Service. Use Tree-sitter/LSP for code indexing. Prefer a modular monorepo and interchangeable adapters over monolithic provider logic. Use snake_case in Rust and camelCase in TypeScript/JSON. Validate the stack through a prototype and an architecture decision record (ADR).

### Runtime and data model

Project, Task, TaskAttempt, Session, Agent, Checkpoint, Event, ToolCall, Artifact, ProviderAccount, ModelCapability, QuotaSnapshot, CredentialRef, Extension, Policy, OptimizationProposal. Track IDs, schema versions, timestamps and project ownership explicitly. Append events only; redact sensitive content before storage. Task states: `queued`, `running`, `waitingForApproval`, `waitingForQuota`, `retrying`, `paused`, `completed`, `failed`, `cancelled`. Use leases and heartbeats, idempotent transitions, bounded retries and crash recovery. Protect external effects with idempotency keys or reconciliation. Never blindly repeat an action with an uncertain outcome.

## 3. Mandatory functional specification

### Providers, routing and limits

Normalize streaming, tool calls, structured results, usage, errors and capabilities through adapters. Maintain a dynamic model capability registry rather than hard-coding model names. Configure API keys and OAuth separately. Support refresh, account selection, session and weekly limits and reset times only where available. Label unknown limits as unknown. Distinguish HTTP 429, Retry-After and documented quota signals. Never bypass limits or authentication unofficially.

Score capabilities, task complexity, context needs, caching, price, latency, historical success and remaining quota. Prefer small models for simple queries, medium models for routine coding and strong reasoning models for architecture and difficult bugs. Validate results and control escalation. Make time and cost budgets configurable. Allow subscription quota to take priority; use paid API fallbacks only within explicit authorization. At a limit, checkpoint and select a compatible provider or pause until reset. Back off when the reset time is unknown. Preserve task state.

### Context, session rotation and memory

Apply deterministic filters first: deduplication, structured tool results, CLI output filtering (Git, builds, tests, logs), selective file access, code indexing, lazy loading, prompt caching and dynamic context budgets. Use semantic compression only when needed, preferably locally or at low cost. Keep redacted raw data accessible by project-scoped reference. Preserve errors, warnings, relevant facts and sources. Never compress protected instructions. Include compression costs when measuring savings.

Monitor context utilization, compression history, repetition and outcome quality. Initial configurable heuristics: compress at 65% utilization, rotate after three compressions or quality loss, prepare failover at 80% of a known limit and change strategy after two identical errors. At rotation, hand over the goal, completed steps, remaining work, decisions, references, test results and unresolved side effects. Start a new session with the best suited model; do not automatically load the entire prior history.

Global memory holds only general preferences, knowledge and working practices. Keep project facts exclusively in project files and a project-isolated search index. Retain task checkpoints until completion or the retention deadline. Session context is temporary. Never fall back to another project's retrieval results. Derive project knowledge from versioned sources rather than maintaining a conflicting second memory.

### Tools, extensions and security

Support skills (`SKILL.md`), plugins, MCP (stdio and Streamable HTTP), hooks, agent and workflow templates, provider adapters, output filters and context processors. Scopes: global, project, agent, task and session. Support lazy loading, dependencies, version pinning, updates, rollback, a registry and compatibility adapters for Hermes, Claude Code and Codex. Read `AGENTS.md` and `CLAUDE.md`. Project rules override defaults, never security policy. Isolate external plugins and require a permissions manifest. Treat tool output and websites as untrusted data. Prompt injection must not grant permissions.

Vault coverage: website logins, cookies, SSH keys and passphrases, devices, API/OAuth credentials, databases, MQTT, Git, certificates and optionally TOTP. The secret broker injects credentials directly into authorized tools, never into model prompts. Evaluate XChaCha20-Poly1305, Argon2id and Linux Secret Service; use established cryptographic libraries. Provide encrypted backups, locking, rotation where supported, secret-free audits, expiry warnings and OAuth refresh. Bind grants to scope and target, allowlist domains, expire grants and require approval for sensitive actions. Keep secrets out of logs, memory, skills, checkpoints and telemetry. Redact before persistence and model submission. Isolate browser and shell, minimize privileges and secure remote access with authentication and TLS. Optional external vaults: KeePassXC, Bitwarden, OpenBao.

### Telemetry and self-optimization

Measure by project, task, session, agent, model, provider, tool and skill: elapsed and waiting time, input/output/reasoning/cache tokens where reported, estimated versus actual cost, tool calls, errors, retries, timeouts, success rate, compressions, rotations, failovers, context utilization and outcome quality. Label savings as estimates against a reproducible baseline. Provide correlation IDs, tracing, session replay, filters, export and retention rules.

Observe → analyze → propose a change → regression-test → adopt or roll back. Check `AGENTS.md`, skills, global memories, system prompts, routing, context strategy, tool selection and subagent workflows for duplication, contradictions, obsolete rules and inefficiency. Refresh project knowledge from authoritative files. Derive skills from recurring workflows; version external skills as local variants. Never alter user instructions, security rules or project isolation. Require approval for security-sensitive changes. Bound optimization costs and prioritize quality over token savings.

### UI and UX

Design an original interface inspired by Claude Code and Codex: quiet chat, activity stream, collapsible sidebar and inspector, resizable panels, no unnecessary full-page scrolling, dark/light/system modes, small radii (0–6 px), Inter/JetBrains Mono, command palette, keyboard navigation and reduced motion. Start with informative rather than decorative animations of 120–250 ms.

Stream available reasoning summaries and observable actions only for Thinking, plus text, tool status/duration/output, live diffs, subagent activity, compression, failover, checkpoints, rotation, known limit countdowns, errors, retries and completion. Collapse details by default. Offer Steer, Pause, Stop, Resume, Approval and model override. Show model, context, tokens, cost and task state in the status bar. Views: Workspace, Orchestrator, Analytics, Providers, Extensions, Knowledge, Vault, Optimization, Scheduler, Settings. Support reconnect and event replay. Closing the UI must not stop tasks.

## 4. Work packages and model effort recommendations

These recommendations apply to **development agents**, not runtime routing. Check actual versions and effort levels before execution. Map Claude effort to a supported level. Use a cheaper model for any package if it reliably passes acceptance tests. No fixed delivery promise.

| Package | Depends on | Model / effort | Deliverable |
|---|---|---|---|
| WP00 | – | GPT-6.2 Sol / Extra High | Discovery and ADRs |
| WP01 | 00 | GPT-6.2 Sol / High | Foundation |
| WP02 | 01 | Claude Opus / High | Policy and vault |
| WP03 | 01,02 | GPT-6.2 Sol / High | Provider adapters |
| WP04 | 01,02,03 | GPT-6.2 Sol / High | Runtime and tools |
| WP05 | 04 | GPT-6.2 Sol / Extra High | Orchestrator |
| WP06 | 03,05 | Claude Opus / High | Quota and failover |
| WP07 | 04,05 | GPT-6.2 Sol / High | Context engine |
| WP08 | 02,05,07 | Claude Sonnet / High | Knowledge and memory |
| WP09 | 02,04,08 | Claude Sonnet / High | Extension manager |
| WP10 | 01; Integration 03–09 | GPT-6.2 Sol / Medium | Telemetry and analytics |
| WP11 | 03,06,07,10 | GPT-6.2 Sol / Extra High | Adaptive router |
| WP12 | 00,01 | Claude Opus / High | UI design and shell |
| WP13 | 04–10,12 | Claude Sonnet / High | Live UI and dashboards |
| WP14 | 08–11 | GPT-6.2 Sol / Extra High | Self-optimization |
| WP15 | all preceding packages | GPT-6.2 Sol / High; independent Opus review / High | Integration and release |

### Package briefs and acceptance criteria

**WP00 — Discovery and ADRs.** Check official API, OAuth, CLI, quota, reset, streaming, tool calling and usage terms for all six providers. Assess Headroom, RTK, Hermes, LiteLLM, OpenCode, Laya, Paperclip and OpenClaw for reusable components, interfaces and licenses. Prepare a threat model and ADRs on stack, data model, security boundaries and reuse. **Acceptance:** Deliver a sourced capability and license matrix and runnable risk prototypes. Never promise an unverified feature.

**WP01 — Foundation.** Set up the Rust/TypeScript workspace, typed contracts, database migrations, event bus, fixtures, CI linting, formatting and tests. Separate development, test and production. **Acceptance:** Reproduce the build, migration and event replay in CI.

**WP02 — Policy and vault.** Implement the threat model controls, secret broker, credential scopes, secure remote authentication, sandbox and approvals. **Acceptance:** Keep canary secrets out of prompts, logs and exports. Deny cross-project access and unauthorized targets. Test backup and restore.

**WP03 — Provider adapters.** Define the shared interface and capability registry. Implement six adapters, officially supported API key/OAuth flows, refresh, account management, streaming and normalized errors. **Acceptance:** Run fixture contract tests for all six and live smoke tests for authorized accounts. Flag unsupported authentication methods.

**WP04 — Runtime and tools.** Build the streaming agent loop, tool registry, structured results, MCP, shell, browser, file operations, cancellation and approvals. **Acceptance:** Reproduce coding and smart home dry runs. Test tool timeouts and prompt injection. Allow no unauthorized action.

**WP05 — Orchestrator.** Build the persistent queue, task state machine, subagents with separate context budgets, scheduler, checkpoints and idempotent recovery. **Acceptance:** Kill the process mid-task, restart and resume without duplicate effects. Test pause, cancel and steer.

**WP06 — Quota and failover.** Handle quota status, Retry-After, reset scheduling, backoff, budget caps and account/provider switching. **Acceptance:** Simulate 429 and quota errors, unknown resets and exhaustion of all providers. Test automatic resumption and require authorization for paid fallback.

**WP07 — Context engine.** Implement token budgeting, RTK-style filters, Headroom-style compression, prompt caching, raw data references and rotation. **Acceptance:** Benchmark against an unoptimized baseline. Preserve relevant errors and facts. Under the initial policy, rotate on the fourth compression request and continue from a checkpoint.

**WP08 — Knowledge and memory.** Implement general global memory, project indexing, retrieval, lifecycle and deletion rules. **Acceptance:** Never retrieve project A’s canary in B. Find relevant project data and replace stale index entries when documentation changes.

**WP09 — Extension manager.** Implement manifests, scopes, registry, versioning, lazy loading and compatibility adapters. **Acceptance:** Install, disable and roll back global and project skills, MCP integrations and plugins. Enforce permissions and keep unused tools out of model context.

**WP10 — Telemetry and analytics.** Provide event and trace schemas early, then instrument all modules. **Acceptance:** Trace an entire task, aggregate accurately and distinguish measurements from estimates. Test redaction and export.

**WP11 — Adaptive router.** Filter by capability, budget and quota. Establish a rule-based baseline before empirical scoring. **Acceptance:** Benchmark simple and complex tasks. Compare success rate, cost, tokens and duration. Escalate when quality falls short.

**WP12 — UI design and shell.** Present three distinct mockups for user selection before implementation. Build the design system and responsive Tauri/web shell. **Acceptance:** Verify keyboard-first use, small radii, progressive disclosure, reduced motion and no unnecessary page scrolling.

**WP13 — Live UI and dashboards.** Implement the activity stream, tool results, diffs, subagent status, context monitor, provider limits and all management views including vault, extensions, analytics, scheduler and optimization. **Acceptance:** Verify live updates, reconnect, event replay and continued execution after UI closure. Never invent Thinking content.

**WP14 — Self-optimization.** Generate proposals with version history, quality and cost comparisons, controlled adoption and rollback. **Acceptance:** Optimize a redundant skill, detect a regression and roll back. Preserve security rules and user instructions. Keep project knowledge out of global memory.

**WP15 — Integration and release.** Run coding, smart home, SSH and browser end-to-end scenarios, security review, load and recovery tests. Deliver a Linux package, systemd service, backup, optional Hermes import, English README and operations guide. **Acceptance:** Demonstrate fresh installation, upgrade, restore, remote access, quota failover, rotation and isolated project work.

## 5. Execution order and parallel work

- Gate A: WP00–01. WP12 design can start in parallel after WP00.
- Gate B: WP02–04. Start WP10 event schema and basic telemetry alongside foundation work from WP01.
- Gate C: WP05–07. Agree on shared contracts, then run WP06 and WP07 in parallel after WP05.
- Gate D: WP08–11. Start WP09 after WP08 and WP11 once telemetry and quota data are available. Develop WP13 incrementally as each API stabilizes.
- Gate E: WP14–15. Require independent security and architecture reviews before release.

**MVP:** One end-to-end task with two officially usable providers, a secure tool call, a persistent checkpoint, live UI and simulated failover. Then complete all six providers and remaining functionality. Avoid microservices until a need is demonstrated.

## 6. Working rules for development agents

Start each package as a separate task with an objective, dependencies, allowed files and tools, acceptance tests and resource budget. Load only relevant project rules and skills. Record architectural decisions in ADRs. Agree on public contracts before parallel implementation. Keep changes small, clean and reviewable. No hidden fallbacks, invented APIs or secrets in the repository or logs. Select tests by risk rather than count. At completion document changes, tests, measurements, outstanding risks and next steps. Independently review critical packages. Delegate simple documentation and fixture work to Sonnet or a suitable cheaper model at low or medium effort.

## 7. Open decisions and risks

The project name, license, target distributions, remote deployment and stack are not finally approved. OAuth and quota interfaces vary; third parties may not be allowed to use subscription authentication. Do not design bypasses. Model names and effort availability have not been verified live. Reuse and licenses of reference projects remain unchecked. Cryptography and sandbox designs require independent security review. Thresholds are initial heuristics, not measured optima. Substantiate quality and token savings with project benchmarks.

**First assignment:** Execute WP00. Deliver a sourced capability and license matrix, ADRs, threat model and technical prototypes. Only then make binding implementation decisions.
