# Acceptance tests

[WP00-discovery](../WP00-discovery.md)

## Acceptance tests

Per `docs/work-plan.md`:

- 1a Provider matrix: covers OpenAI, Anthropic, Gemini, Mistral, Kimi and DeepSeek, Ollama, compatible endpoints and Laya/Jev decision routes; dated sources for API, CLI, third-party authentication rights, refresh, streaming, tools, structured output, usage, limits, resets and terms; separates experimental Gemini account access from API keys; distinguishes observed behavior, support, permission and unknowns; shortlists two eligible generative routes.
- 1b Reuse and license matrix: upstream source and revision, license, obligations and useful interfaces for Headroom, RTK, Hermes, LiteLLM, OpenCode, Laya, Paperclip and OpenClaw; recommends reuse, independent implementation or deferral; blocks uncertain reuse.
- 1c Threat model: maps project, UI, service, provider, tool and credential boundaries; names a control and a negative test for each risk; covers malicious tool output, secret exposure, cross-project reads, remote access and duplicate effects.
- 2a–2f prototypes: runnable and observed, with commands and results under `spikes/`.
- 3 Decision review: compares the Round 2 direction with observed results and records ADRs.
