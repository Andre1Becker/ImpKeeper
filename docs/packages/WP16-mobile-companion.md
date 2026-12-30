# WP16 — Mobile companion (Android)

- Status: proposed — brief drafted; not implemented; no implementation, package scope or budget beyond the first-slice proposal is authorized; needs the WP02 passkey amendment and the versioned product API/event-stream contract. Planned re-authentication steps were withdrawn (Round 32).
- Amendment (2026-12-26): [Round 32](../round-32-decisions.md) Q347 withdraws every re-authentication requirement, including the passkey step and the WP02 passkey amendment this brief refers to below. A step-up on the phone needs a new owner decision.
- Dependencies: WP02 remote/passkey contract amendment ([ADR 0039](../adr/0039-mobile-passkey-reauth.md), Round 14 Q215, Round 15 Q221/Q222), WP13 versioned product API/event-stream contract, WP12 shared design-token source and generated contract types (Round 14 Q219). The first slice is fixture-backed and needs no live accounts, providers or product server.
- Reviewer: owner for scope and budget; independent security and accessibility review before slice acceptance; passkey/relying-party review with WP02.

- Design dependency: inherit [Signature](details/WP12-signature.md) as the default from WP12. Adapt its hierarchy and tokens to Android controls and narrow screens, not a scaled desktop grid.

## Package files

- [Objective, scope and budget](details/WP16-scope.md)
- [Acceptance tests](details/WP16-checks.md)
## Result

Not started; brief proposed only. No code, test or contract change exists yet.
