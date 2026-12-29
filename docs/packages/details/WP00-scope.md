# Scope and budget

[WP00-discovery](../WP00-discovery.md)

## Objective and non-goals

Establish cited evidence for provider capabilities and permissions, reference-project reuse and licensing, the threat model, and the technical feasibility of the proposed stack before any implementation package starts.

Non-goals: production code, live provider accounts or credentials, paid calls, remote deployment, real devices, or binding stack decisions before the prototypes and decision review complete.

## Scope

Allowed files: `docs/discovery/`, `docs/adr/`, `docs/packages/`, and disposable experiment code under `spikes/`.

Allowed tools: public web search and primary-source retrieval, local read/write tools, local disposable runtimes and fixtures. No live accounts, no provider credentials, no spending, no remote deployment, no installation of packages outside local spikes.

Public contracts to agree before parallel work: none yet; prototype interfaces (adapter contract, checkpoint/event schema, policy boundary) are recorded in their own discovery notes before 2a–2f start.

## Budget

Recorded 2026-12-16 before execution, using the owner's recommended defaults (clarify request timed out without an answer):

- Time: cap of about 6 agent-hours of discovery work.
- Cost: €0; no paid calls, no live provider accounts, no credentials.
- Environment: public primary sources and local files only; network access limited to public documentation retrieval; no remote deployment or live services.
- Actual usage will be recorded per package in the Result section; estimates are labelled separately.
