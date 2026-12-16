# Round 6 — Context engineering, knowledge and memory

The owner accepted all Round 6 recommendations together. The objective is the smallest context sufficient for a reliable result, not the lowest token count. Numerical defaults are starting hypotheses, not benchmark results. See [ADR 0005](adr/0005-context-authority.md) and the [work plan](work-plan.md).

| Question | Source | Decision |
|---|---|---|
| Q75 | Accepted recommendation | Own the context engine. Integrate task-aware filtering, reconstruction, retrieval, caching, budgeting, preservation checks and rotation. External optimizers remain optional adapters. Evaluate reuse in WP00. |
| Q76 | Accepted recommendation | Protect security, system and user instructions, active project rules, confirmed decisions, objectives, acceptance criteria, pending approvals and uncertain effects. Preserve relevant errors exactly. If mandatory context cannot fit, change eligible model, restructure or ask; never silently truncate. |
| Q77 | Accepted recommendation | Deduplicate, remove redundant formatting, normalize structured output, filter known commands, reference repeats, select relevant sections and retrieve indexed material before optional System 1 ranking or semantic compression. Rotate when needed. |
| Q78 | Accepted recommendation | Register filters for Git, Rust, JavaScript, Python, builds, containers, Linux commands, logs, search, structured data, databases, browser, infrastructure and MCP. Specify signatures, recognition, preserved fields, size bounds, versions, fallback, fixtures, savings and failure cases. Treat unknown formats conservatively. |
| Q79 | Accepted recommendation | Retain significant redacted originals as project-scoped artifacts under access and retention rules. Track identity, type, representation, availability and integrity. Retrieve originals, ranges, errors, fields or comparisons without repeating operations. |
| Q80 | Accepted recommendation | Evaluate extractive, dedicated local, local language, inexpensive authorized cloud and current task models for compression. Consider sensitivity, density, reuse, latency, cost and loss risk. Skip when benefit is insufficient. No external processing for local-only content. |
| Q81 | Accepted recommendation | Allocate context dynamically by capacity, task phase, complexity, cost, history, expected tools, next steps and generation needs. Reassign unused space; protected content is not capped by its suggested share. |
| Q82 | Accepted recommendation | Measure pressure against usable input after reservations. Consider growth rate and tune thresholds by model, provider, agent and workload. See defaults below. |
| Q83 | Accepted recommendation | Rotate on the fourth semantic compression request under the initial policy. Consider earlier rotation for persistent pressure, missed instructions, rediscovery, quality loss, unsuitable models, provider changes or a shift in work. Preserve task identity and show reason and resource impact. |
| Q84 | Accepted recommendation | Build a versioned handover from authoritative runtime records. Models may add semantic context, never reconstruct authority, balances, effects or status. Validate before resuming. |
| Q85 | Accepted recommendation | Separate persistent general memory, project knowledge, retained task state, temporary session context, agent assignment context and retained artifacts. Track origin, scope, creation, verification, sources, confidence, sensitivity, retention and relevant revision history. |
| Q86 | Accepted recommendation | Detect reusable preferences and offer Save globally, Save for this project or Ignore. Require approval for global promotion by default. Distinguish explicit and inferred preferences, temporary instructions, conventions, procedures and facts. Repetition never makes project facts global. |
| Q87 | Accepted recommendation | Version-controlled project files are authoritative. Invalidate outdated sections, reindex changes, update references and flag material unresolved contradictions. Rebuilding the index must not destroy knowledge. |
| Q88 | Accepted recommendation | Scope before searching. Combine exact, full-text, symbol, dependency, optional semantic, metadata, recent-change, artifact and decision retrieval. Deduplicate and rank sources within budget. Require no embedding model or vector service. |
| Q89 | Accepted recommendation | Evaluate Tree-sitter, LSP, Git, FTS5, dependency graphs and optional embeddings. Retrieve definitions, references, callers, signatures, types, imports, tests, changes, diagnostics and impact summaries. Load language services on demand with resource limits. |
| Q90 | Accepted recommendation | Incrementally invalidate by hash, metadata, revision, branch, worktree, creation, deletion, rename, available pending edits and language rules. Support exclusions and rebuilds. Exclude generated, dependency, cache and sensitive content by default. Check freshness on demand; watching requires explicit configuration. |
| Q91 | Accepted recommendation | Keep stable instructions and tool definitions before task-specific and volatile data when supported. Serialize consistently, use provider cache controls and measure reads and writes. Never prefer reuse over current rules, permissions or task instructions. |
| Q92 | Accepted recommendation | Expose a context inspector with composition, authorized source sections, rules, skills, tools, deduplication, retrieval, compression, usage estimates versus reports, cache, estimated savings and rotation reasons. Support manual rotation. Exclude secrets, protected internals and private reasoning. |
| Q93 | Accepted recommendation | Compare unoptimized, deterministic-only, filtering plus retrieval, filtering plus semantic compression and full adaptive configurations. Measure end-to-end outcomes including retry and recovery overhead. See benchmark coverage below. |
| Q94 | Accepted recommendation | Offer Automatic, Maximum quality, Balanced, Economy, Local only, Coding, Research, Infrastructure, Debug and Custom profiles at global, project, agent and task scope. Profiles cannot weaken security, privacy or preservation rules. |

## Initial context policy

Soft shares of total capacity: protected instructions 10%, project knowledge 10%, task state and decisions 15%, code and documents 25%, recent conversation 10%, tool results 10%, generation and working reserve 20%. Exclude the reserve once when calculating usable input capacity.

| Usable input occupied | Action |
|---|---|
| Below 40% | Normal operation |
| 40% to below 55% | Increase selective retrieval |
| 55% to below 65% | Strengthen deterministic filtering |
| 65% to below 75% | Evaluate compression and apply only if justified |
| 75% to below 85% | Prepare checkpoint and rotation |
| 85% to below 95% | Prefer rotation before expensive continuation |
| 95% or more | Block unsafe context growth |

## Shared handover contract — WP05, WP06 and WP07

At a safe point, checkpoint and reconcile pending operations. Preserve unresolved effects as blockers. Build and validate a versioned handover containing task ID, confirmed objective and acceptance criteria; completed, current and pending steps; settled and unresolved decisions; relevant files, artifacts, source references and constraints; completed, failed and pending checks; approval references, uncertain effects, active children and dependencies; resource usage and remaining budget; blockers and next action.

Revalidate live grants, budget, provider eligibility and emergency-stop status. Select an eligible model and restore only the context needed for the same task. Never treat a prior approval reference as a grant or substitute the full transcript for validation.

## Benchmark coverage

Exercise repository investigation, repetitive builds, failing tests, large diffs, long coding sessions, browser snapshots, infrastructure logs, documentation research, parallel agents, provider failover, changed documents and cross-project probes. Keep privacy and authorization controls identical even in the unoptimized baseline.

Record validated completion and quality, input/output/compression tokens, cache usage, inference cost, local CPU and memory, duration, lost information, repeated operations, recovery success and rotation frequency. Distinguish estimates from observations. Count failed attempts and compression work, not just the final request.
