# WP09 — Extension manager

- Status: In progress — all five scope items delivered; pinned third-party extension isolation (beta D3) is accepted with fixture evidence in [records-04](evidence/WP09/records-04.md). Open remainder: real third-party execution, Git/registry fetching and SDKs, MCP extension credential-grant host surface; WP15 review; closure and Gate D. Status history and per-slice evidence are in the [slice evidence](evidence/WP09/evidence-01.md#status-history).
- Dependencies: WP02 project isolation, policy, grants, approval references and credential boundaries ([security contracts](../contracts/security-contracts.md)); WP04 tool registry, process-worker isolation and MCP client boundary ([MCP contract](../contracts/mcp-contract.md), [ADR 0018](../adr/0018-wp04-mcp-client-boundary.md)); WP05 orchestrator for later workflow and hook slices ([WP05 brief](WP05-orchestrator.md)); WP07 context-overhead accounting ([context-engine contracts](../contracts/context-engine-contracts.md)); WP08 project isolation and scope-before-search patterns ([project-knowledge contracts](../contracts/project-knowledge-contracts.md)). The first slice is fixture-backed and needs no live providers, accounts, credentials, registries, network access, package managers or executable extension code.
- Reviewer: owner for scope and budget; independent review of install-versus-activation separation, permission request versus grant, scope narrowing and cross-project isolation, lazy loading and revocation residue, and the no-execution guarantee before slice acceptance.

## Package files

- [Objective, scope and budget](details/WP09-scope.md)
- [Acceptance tests](details/WP09-checks.md)
- [Carried forward from the operator extension commands](evidence/WP09/records-01.md)
- [Closure readiness review](evidence/WP09/records-02.md)
- [Slice history; Result](evidence/WP09/records-03.md)
- [Pinned third-party extension isolation (beta D3)](evidence/WP09/records-04.md)
- [Scoped retrieval with extension activation (beta D2)](evidence/WP08/records-03.md)
- [Cross-link — U10 doctor checks for extension integrity and workers/MCP with per-item gap analysis (beta U10 partial accepted; WP01 lead, WP09 mirror only; record-only verification, no worker spawn or MCP call)](evidence/WP01/records-10.md)
- [Evidence by topic](evidence/WP09-extension-manager-slices.md)
