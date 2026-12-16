# Round 3 — Providers, authentication and failover

The owner amended Q22, Q24 and Q27 and accepted the remaining recommendations together. This record updates the [original brief](agent-harness-project-brief.md) for provider scope, experimental integration work and activation consent. It is not evidence that an integration works.

| Question | Source | Decision |
|---|---|---|
| Q22 | Owner amendment | Cover OpenAI, Anthropic, Gemini, Mistral, Kimi and DeepSeek, plus Ollama and configurable OpenAI-compatible endpoints. Add Laya and Jev as first-tier System 1 decision models. Prefer OpenAI and Anthropic for the generative MVP pair subject to eligibility. |
| Q23 | Accepted recommendation | Own the adapter interface. Normalize generation, streaming, tools, structured outputs, supported modalities, effort, caching, usage, quota, errors and cancellation. Keep typed provider-specific features and optional gateways. |
| Q24 | Owner amendment | Include experimental integrations even without official third-party support. Prioritize a Gemini account adapter alongside the API-key route. Defer the support requirement for design and fixture work; record reported functionality, verified behavior, provider support and permission separately. See below. |
| Q25 | Accepted recommendation | Multiple accounts per provider with separate credentials, priorities, eligible projects, task types, models, privacy, budget, quota and switching permissions. Never pool accounts to circumvent limits. |
| Q26 | Accepted recommendation | Prefer eligible subscription capacity, suitable validated local inference, other permitted subscriptions, then explicitly authorized paid APIs. Otherwise wait. Quality and hard constraints take precedence. |
| Q27 | Owner amendment | Maintain a dynamic capability registry. Notify the user about newly available models and ask before use. Discovery does not grant consent. See the activation rules below. |
| Q28 | Accepted recommendation | Support Minimal, Low, Medium, High, Extra High and Adaptive effort. Map only to supported controls, report effective effort and allow manual overrides within policy. |
| Q29 | Accepted recommendation | Track request, token, concurrency, model, account, daily, session, weekly and subscription windows where known. Label each value reported, calculated, estimated or unknown. Never invent resets. |
| Q30 | Accepted recommendation | For known consumption, evaluate alternatives at 65%, prepare checkpoints at 80%, consider moving new work at 90% and switch or wait at exhaustion. Tune thresholds; do not interrupt healthy work on a threshold alone. |
| Q31 | Accepted recommendation | Classify failure, checkpoint, reconcile pending calls and check alternative capability, quality, context, tools, privacy, account, permissions, availability and budget. Hand over provider-neutral state and validate continuation. |
| Q32 | Accepted recommendation | On capacity exhaustion persist `waitingForQuota`, release resources, show the reason and known reset, then revalidate on resume. For unknown resets use bounded backoff with jitter and a wait limit. Allow cancellation, reprioritization, deadline, manual resume, route changes and explicit spending approval. |
| Q33 | Accepted recommendation | Enforce global, provider, account, project, task, subagent, optimization, daily and monthly limits. Reserve funds atomically before requests and reconcile actual usage. Separately billed fallback is off by default. |
| Q34 | Accepted recommendation | Offer Local only, Approved providers, Standard, Restricted and Custom project policies. Apply them to decision models too. Pause rather than weaken policy on failover. |
| Q35 | Accepted recommendation | Automatic, Quality, Balanced, Economy, Subscription-first, Local-first, Manual and Pinned modes. Preferences narrow from global to project, agent, task and request. Never override hard limits. Pinned changes require approval. |
| Q36 | Accepted recommendation | Record selected provider, model, effort, task category, requirements, alternatives and exclusion reasons, budget, quota, performance evidence and overrides. Explain observable criteria only. |
| Q37 | Accepted recommendation | Distinguish auth, permission, invalid input, throttling, quota, network, outage, unavailable model, malformed response, context and tool errors. Use temporary circuit breakers for transient failures, corrective action for persistent faults and passive health signals by default. Active checks require explicit configuration and limits. |

## First-tier decisions — WP03 and WP11

Evaluate [Laya](https://laya.studio/blog/laya-vs-jev-choosing-the-right-system-1-decision-model-for-your-ai-application) and [Jev](https://thejevai.com/laya-model) for typed classifications, scoring and escalation. Verify each endpoint independently. Compare local and hosted options where available against deterministic rules for accuracy, latency, cost and unnecessary escalations. Neither is a substitute for a generative MVP provider. A score cannot grant permission. On uncertainty or outage, fall back to eligible rules or ask the owner.

## Experimental Gemini route — WP00 and WP03

The owner reports Gemini working in Hermes. The installed Hermes Google plugin README lists `google-ai-ultra` (account sign-in) and `gemini` (API key). This identifies candidates, not the owner's actual route or third-party rights. Identify the route before claiming parity. Prototype separate sign-in, refresh, expiration, revocation and unsupported-feature behaviors with fixtures. Make experimental status visible and opt-in. Do not copy Hermes credentials, bypass access controls or silently substitute paid API usage. Resolve explicit prohibitions and authorization before live use or distribution.

## New model consent — WP03, WP11 and WP13

Compare successful catalog snapshots by provider, account and stable model identity/version. Preserve provenance for documented, advertised, tested, observed, overridden and unknown properties: capabilities, context, effort, pricing, lifecycle, performance and availability. Treat a failed refresh as missing evidence, not an empty catalog.

On discovery, show an in-app notification asking whether to use the model. Include source, account, known price or unknown cost, relevant capabilities and experimental status. Offer Enable, Not now and Decline. Persist the choice, deduplicate repeated listings and never infer approval from silence. Exclude unapproved models from inference, background evaluation, automatic routing and failover. Enabling a model does not change pinned tasks, grant spending or override project restrictions. A newly identified replacement version needs a new decision. No external notification channel or polling schedule is authorized by this decision.
