# Planned slice brief — WP12 brand kit adoption (owner-supplied neon kit)

Prepared brief written on 2026-12-25 for the owner-supplied ImpKeeper brand kit. It is a **prepared brief, not an accepted proposal or commitment**: the slice still requires its own proposal commit (new ADR, package brief/evidence section, contract/documentation updates where needed), independent review, gates and CI-recorded acceptance. No UI, README, icon or product palette is changed yet.

The supplied kit was received on 2026-12-25 and stored verbatim under [`Assets/impkeeper-brand-assets/`](../../Assets/impkeeper-brand-assets/README.md) (German source README included as received). It is **not yet referenced** by the product, README, docs or tests; the existing ring-mark kit in [`Assets/brand/`](../../Assets/brand/README.md) remains the active brand until this slice is accepted.

## Source material

Stored files (byte-identical to the delivery):

| File | Size | Contents |
|---|---|---|
| `svg/impkeeper-emblem-neon.svg` | vector | Main mark: horned imp head with nose ring, neon gradient + glow filter |
| `svg/impkeeper-emblem-mono.svg` | vector | Single-colour white mark for dark backgrounds |
| `svg/impkeeper-wordmark.svg` | vector | Uppercase `IMPKEEPER` wordmark, outlined paths + glow (no font dependency) |
| `svg/impkeeper-favicon.svg` | vector, `viewBox 0 0 32 32` | Simplified mark on `#0B0D12` rounded square for small sizes |
| `png/github-banner-1280x640.png` | 1280×640 | README/GitHub banner with mock-up badges and terminal preview |
| `png/social-card-1200x630.png` | 1200×630 | Open Graph / link preview card |
| `png/app-icon-512.png`, `-256`, `-128` | 512/256/128 px | Launcher/Dock icon, transparent corners |
| `png/favicon-32.png`, `-16.png` | 32/16 px | Browser/tray favicon exports |
| `favicon.ico` | 16/32/48 | Browser fallback |
| `png/brand-sheet.png` | 1920×2440 | Overview sheet of the kit and palette |

Palette declared by the kit: Neon Pink `#FF007F`, Cyber Magenta `#E0218A`, Void Violet `#9D00FF`, Dark Slate `#0B0D12`, Pure White `#FFFFFF`. Typography: custom display wordmark as SVG paths only (no font file), JetBrains Mono for code/terminal, Inter for text/UI. Usage rules from the supplied README: neon emblem, mono emblem and wordmark only on dark backgrounds (ideally `#0B0D12`); below 48 px use `impkeeper-favicon.svg`; do not alter proportions, colours or the nose ring; no extra glow (already in the SVGs).

Design direction differs from the active brand: the current kit in `Assets/brand/` is a quiet circular signal ring with a `>_` prompt, accent `#E4507A` / light `#C7365F`, background `#0B0F17`, text `#E8ECF3`, wordmark "ImpKeeper" in Unbounded SemiBold; the supplied kit is an uppercase neon imp mark with glow and a darker slate background. Adopting it replaces the mark, wordmark, palette and README/GitHub imagery.

## Why WP12 and not a new package

The earlier owner-supplied brand kit refresh was a WP12 interface slice ([WP12 brief](../packages/WP12-interface.md), [evidence](../packages/evidence/WP12-interface-slices.md#brand-assets-refresh--2026-12-19-accepted-under-standing-owner-approval)). Round 22 Q272 also extends existing packages instead of opening new ones. The slice stays a WP12 slice with WP15 touchpoints (release/packaging documentation, GitHub repository settings).

## Objective

Adopt the supplied kit as the ImpKeeper brand: store a complete, documented and reproducible asset tree, replace every active brand reference (README, web favicons/PWA icons, shell inline mark, desktop icon, `docs/brand.md`, `Assets/Info.md`), and resolve the open licensing and copy questions before any public use.

## Open decisions to settle in the proposal (blocking)

1. **Asset license and the MIT badge.** The supplied README states that no license is fixed yet, while the banner and sheet carry an `MIT` badge; the project is Apache-2.0 (Round 2, `CONTRIBUTING.md` requires third-party material source/license/notices). The owner decides whether the mark/name falls under Apache-2.0 or a separate brand notice. Do not publish the MIT-badged images as-is.
2. **Banner and social-card copy.** The supplied banner shows `Python / Go` and a `MIT` badge, plus `impk start --all`, `ImpKeeper v1.0.0`, `Active Agents: 4 | Status: Ready` mock-up text that does not match the Rust workspace/current CLI and license. Correct or regenerate banner/social card (and the sheet if kept) from the supplied SVGs before they are referenced from the README or GitHub.
3. **Tagline.** Choose the canonical tagline between the supplied `AI Agent Orchestration & Runtime` and the active README/brand wording `an agent runtime and orchestrator. Tasks that outlive models, sessions and limits.`, and keep README, docs and social copy consistent.
4. **Light theme.** The kit is dark-background only; the current product and README have light-theme surfaces (theme-switching README hero, shell accent `#C7365F` on light, axe/contrast tests in Playwright and desktop smoke). Decide the light-theme treatment (derived light accent/logo/hero variants or documented dark-only README hero) and prove contrast with the existing automated checks.
5. **Regeneration source.** The supplied kit has no generator sources (the active kit has `Assets/brand/source/build.py` and `render.mjs`). Either port the supplied SVGs into a checked-in generator or document a render script for the PNG/ICO outputs so the tree stays reproducible; do not ship derived bitmaps without a recorded origin.
6. **Coverage to derive.** Supplied assets do not cover everything the active kit serves: Linux `hicolor` tree (16–512, `scalable`, `symbolic` tray), `apple-touch-icon.png`, PWA icons 192/512, app-icon flat/small variants, horizontal/stacked logo combinations, README dark/light heroes (@1x/@2x) and the 1280×640 social preview. Derive them from the supplied SVGs (or trim the reference set and record the change) and record sizes/rules.
7. **Product palette scope.** The 2026-12-19 refresh deliberately changed no product palette or theme token. Decide whether the neon palette replaces the design-system accent tokens or only the brand assets/docs; if tokens change, re-run contrast, axe and desktop smoke evidence.

## Proposed slices

1. **Kit tree and docs (assets only, no UI change).** Replace `Assets/brand/` with the adopted kit layout and generator/render source, keep `Assets/impkeeper-brand-assets/` removed or clearly retired, rewrite `Assets/brand/README.md` and `docs/brand.md` in English (palette, mark rules, size choices, reuse), update `Assets/Info.md`, remove the planned-replacement note from `docs/brand.md`, add the ADR, fix/correct the banner, social card and sheet per open decisions 1–4.
2. **Product and README surfaces.** README header and tagline, `ui/apps/web/public/brand/` mirrors and `ui/apps/web/index.html`, `Shell.tsx` inline mark and `components.css` accent colours (dark/light), `ui/apps/desktop/src-tauri/icons/icon.png`; any token or colour change updates affected tests; record the manual GitHub social-preview upload as an owner action in WP15.
3. **Verification and acceptance.** Asset invariant checks (expected files/dimensions, no stale old-brand colours or assets referenced), docs links and anchors, commit policy, UI gates (`format:check`, `lint`, `typecheck`, `npm test`, `policy:check`, `build`, `test:e2e` including axe), desktop build and smoke with refreshed `observed-results.json`, remote CI recorded, WP12 brief/evidence/roadmap/MVP list/package index updates.

## Allowed paths

`Assets/`, `docs/brand.md`, `docs/planned-slices/`, `docs/packages/WP12-interface.md`, `docs/packages/evidence/WP12-interface-slices.md`, `docs/packages/README.md`, `docs/roadmap.md`, `docs/work-plan.md`, `docs/mvp-task-list.md`, `docs/adr/` (new ADR + index), `README.md`, `ui/apps/web/public/brand/`, `ui/apps/web/index.html`, `ui/packages/design-system/src/components/Shell.tsx`, `ui/packages/design-system/src/styles/components.css`, related design-system/app tests and fixtures as needed, `ui/apps/desktop/src-tauri/icons/`, `ui/apps/desktop/smoke/observed-results.json`, WP15 brief/evidence if the GitHub/release checklist is touched. No Rust crate, schema, contract version or dependency change expected; no UI behaviour beyond brand rendering.

## Acceptance

1. One adopted asset tree under `Assets/brand/` with the supplied SVG/PNG/ICO content plus derived variants, documented in English, generated or reproducible from checked-in sources.
2. Licensing and copy decisions recorded in the ADR and docs; no `MIT` badge or wrong language/version mock-up text remains in referenced public images; project remains Apache-2.0 consistent.
3. README, web favicons/PWA icons, shell mark, Tauri icon and `docs/brand.md` reference the new assets only; no stale old-brand colours, paths or assets remain in tracked docs (historical archive/evidence untouched).
4. All links/anchors and `Assets/Info.md` resolve; `docs_links` passes.
5. UI gates pass: `format:check`, `lint`, `typecheck`, `npm test`, `policy:check`, `build`, `test:e2e` (incl. axe/contrast for both themes), `desktop:build`, `desktop:smoke` with refreshed observed results (or a recorded justification when no UI file changes).
6. Commit policy passes; remote CI recorded for proposal, implementation and acceptance commits.
7. Manual owner action (GitHub Settings → Social preview upload) recorded in the WP15 release checklist, not claimed as verified.

## Budget and boundaries

Maximum 4 agent-hours, €0 external spend, local assets and local builds only. No live calls, network fetching of new assets/fonts, new runtime dependency (render tooling only if pinned and already available), no product palette/theme token change unless decided in the proposal.

## Carry-forward

GitHub social-preview upload, packaged installer/Linux desktop icon checks in WP15, Android/mobile icon variants (WP16), manual assistive-technology/OS-keyboard/native-zoom checks, and any brand usage in future WP17 office/dashboard surfaces.
