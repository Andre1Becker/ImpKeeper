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

### 2026-12-16 — items 1a–1c drafted

Completed first-pass deliverables under `docs/discovery/`:

- [1a Provider matrix](../discovery/1a-provider-matrix.md): eleven routes covered with dated primary sources; OpenAI official API key/SIWC open-source token-sharing and Anthropic API key shortlisted as the two eligible generative MVP routes; Google AI Ultra plan pilot restricted to seven listed agents; harness-emulation OAuth evidenced by local TokenAppMobile and accepted as an opt-in experimental route by owner decision (ADR 0009).
- [1b Reuse and license matrix](../discovery/1b-reuse-license-matrix.md): eight reference projects with pinned revisions, licenses, obligations, recommendations and six blocked/uncertain reuse items.
- [1c Threat model](../discovery/1c-threat-model.md): nine trust boundaries, 14 assets, 55 risks with controls and fail-closed negative tests, synthetic fixture catalogue F1–F8, package coverage and 12 residual risks.

Evidence method: documentation and public primary-source review only; no live accounts, credentials or paid calls. Actual usage roughly 20 minutes wall-clock and public web queries, well inside the ~6 agent-hour cap. No measurements beyond source retrieval were produced; cost remained €0.

Status: awaiting owner review before prototypes 2a–2f. Open question for the owner: confirm authorized OpenAI/Anthropic accounts and cost ceilings before any live smoke test, and confirm/correct the budget defaults recorded above.

Next: review 1a–1c, then run prototypes 2a–2f constrained by the 1c controls and fixture catalogue, followed by decision review item 3.
