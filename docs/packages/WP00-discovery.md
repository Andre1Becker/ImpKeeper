# WP00 — Discovery and ADRs

- Status: in progress
- Dependencies: none
- Reviewer: owner (Andre1Becker) for gate A; independent review before stack confirmation

## Objective and non-goals

Establish cited evidence for provider capabilities and permissions, reference-project reuse and licensing, the threat model, and the technical feasibility of the proposed stack before any implementation package starts.

Non-goals: production code, live provider accounts or credentials, paid calls, remote deployment, real devices, or binding stack decisions before the prototypes and decision review complete.

## Scope

Allowed files: `docs/discovery/`, `docs/adr/`, `docs/packages/`, and disposable experiment code under `spikes/`.

Allowed tools: public web search and primary-source retrieval, local read/write tools, local disposable runtimes and fixtures. No live accounts, no provider credentials, no spending, no remote deployment, no installation of packages outside local spikes.

Public contracts to agree before parallel work: none yet; prototype interfaces (adapter contract, checkpoint/event schema, policy boundary) are recorded in their own discovery notes before 2a–2f start.

## Acceptance tests

Per `docs/work-plan.md`:

- 1a Provider matrix: covers OpenAI, Anthropic, Gemini, Mistral, Kimi and DeepSeek, Ollama, compatible endpoints and Laya/Jev decision routes; dated sources for API, CLI, third-party authentication rights, refresh, streaming, tools, structured output, usage, limits, resets and terms; separates experimental Gemini account access from API keys; distinguishes observed behavior, support, permission and unknowns; shortlists two eligible generative routes.
- 1b Reuse and license matrix: upstream source and revision, license, obligations and useful interfaces for Headroom, RTK, Hermes, LiteLLM, OpenCode, Laya, Paperclip and OpenClaw; recommends reuse, independent implementation or deferral; blocks uncertain reuse.
- 1c Threat model: maps project, UI, service, provider, tool and credential boundaries; names a control and a negative test for each risk; covers malicious tool output, secret exposure, cross-project reads, remote access and duplicate effects.
- 2a–2f prototypes: runnable and observed, with commands and results under `spikes/`.
- 3 Decision review: compares the Round 2 direction with observed results and records ADRs.

## Budget

Recorded 2026-12-16 before execution, using the owner's recommended defaults (clarify request timed out without an answer):

- Time: cap of about 6 agent-hours of discovery work.
- Cost: €0; no paid calls, no live provider accounts, no credentials.
- Environment: public primary sources and local files only; network access limited to public documentation retrieval; no remote deployment or live services.
- Actual usage will be recorded per package in the Result section; estimates are labelled separately.

## Result

In progress — see `docs/discovery/` for deliverables. To be completed at gate A.
