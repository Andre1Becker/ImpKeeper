# WP12 · Evidence 36

[Previous](evidence-35b.md) · [Index](../WP12-interface-slices.md)

## Interface contract documentation restructure

- Objective: apply ADR 0116 to the interface contract without changing the current UI or live request boundary.
- Scope and budget: one documentation-only slice, limited to the contract, changelog, contracts index, WP12 brief and evidence. Use local Git, Python and the repository docs-link test; no providers or live services.
- Acceptance: preserve normative topic text, consolidate mirror-only history, move verification inventories, retain all 23 version entries and pass the fact-preservation and docs-link checks.

## Interface contract documentation restructure result

- Measurement: 138,698 to 111,171 bytes (19.9% smaller); longest line 11,537 to 4,225 characters. All 23 version entries are backed by Git history.
- Local evidence: the fact-preservation checker matched 1,362 entries; the docs-link test passed; unchanged topic sections were compared verbatim. Independent review corrected stale live read/write statements and two mirror-only changelog descriptions. The restructure was rebased onto the published version 23 contract before pushing. The checker does not verify prose equivalence.
- No runtime, fixtures, schema or version constants changed. The other contracts remain separate slices.

## Interface contract topic split

- Objective: apply ADR 0116 again after the append-only growth since the first restructure, and split the contract into topic files like the runner contract. Documentation only; no version constant, schema or behaviour change.
- Measurement: main file 212,552 to 43,250 bytes; main and six topic files together 188,675 bytes. Test coverage and golden-capture records moved to the verification inventory above.
- Independent review: every old sentence without a verbatim match and every new sentence was judged; no rule was lost. The findings were applied: three cross-references broken by the split, older contradictions with the code (pause action, live request list, `impkeeper serve` write routes, flake-policy title count) and weakened refusal and accessibility rules.
- Local evidence: `scripts/check-contract-restructure.py` and the `docs_links` test passed, and a fragment check over tracked Markdown found no broken anchor into the interface files. The checker does not verify prose equivalence.

## Accepted slice — Achievement notice motion, Settings window and compact Vault view

Owner layout request of 2026-12-27, accepted under the standing owner approval. Fixture shell only.

- The achievement notice slides in from the right, stays about 6 s (paused on hover or focus) and slides out; reduced motion removes the movement; hiding it does not mark notices seen.
- One Settings dialog groups Appearance, Motion, Layout and Shortcuts; these controls left the top bar and inspector.
- The Vault view uses a one-line state summary and a grid of narrow credential cards.

Checks on the final tree (`ui/`): `format:check`, `lint`, `typecheck` passed; `npm test` 527/527; `policy:check` ok; `test:e2e` 112/112 including desktop parity. 760 px showed no horizontal overflow. Part of the source changes entered `master` early with `d30874d`; this commit completes them.
