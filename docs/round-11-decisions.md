# Round 11 — WP12 visual direction and palette families

The owner answered the WP12 design interview on 2026-12-17: Q191–Q205 are decided and the design interview is closed. The local high-fidelity prototype was authorized and built. This round amends the visual aesthetic of [Round 9](round-9-decisions.md). No productive shell, live integration or other budget is authorized.

| Question | Source | Decision |
|---|---|---|
| Q191 | Accepted recommendation (interview Q1, owner answered "B, D") | Use the combination Modern Premium × Futuristic Command Center as the visual direction: polished, calm surfaces at rest, spatial depth, selective light/glow accents and animated activity when agents work. Avoid a cluttered gaming dashboard. |
| Q192 | Accepted with owner amendment (interview Q2, owner answered "C, d, e") | Use adaptive futuristic intensity across the selected levels: from the balanced C look (about 50 % Premium / 50 % Futuristic) at rest toward the strongest D look (about 30 % Premium / 70 % Futuristic) during intensive multi-agent activity. Effects show real state changes only; no artificial delays, fake progress or decorative loops. |
| Q193 | Accepted with owner selection (interview Q3, owner answered "A, B, E, F") | Retain four palette families: **Ion** (A), **Pulsar** (B), **Phosphor** (E, CRT green) and **Relay** (F, combination of Ion, Pulsar and CRT green). Do not use Ember (C). |
| Q194 | Accepted recommendation | Use **Relay** as the default dark palette; Ion, Pulsar and Phosphor remain selectable themes. |
| Q195 | Accepted recommendation | Use CRT green in Relay and Phosphor as the live/activity colour; Ion keeps cyan (`#46F5EB`) and Pulsar keeps pink (`#FF76BE`) as their live colours. |
| Q196 | Accepted recommendation | Keep the four futuristic families dark. Provide a neutral off-white light theme that carries the selected family's accent colour. |
| Q197 | Accepted recommendation | Keep error, warning and success colours fixed across palettes: red for errors, amber for warnings, green for success/verified, always paired with icon and text. |
| Q198 | Accepted recommendation | Use functional motion plus ambient effects only for real activity: feedback 80–180 ms, panels 180–320 ms, no ambient motion at rest, `prefers-reduced-motion` disables all non-essential motion. No fake progress or decorative loops. |
| Q199 | Accepted recommendation | Use **Geist** for UI text, **Geist Mono** for code, and **Phosphor Icons**; all fonts are OFL and bundled locally. |
| Q200 | Accepted recommendation | Use 8–12 px radii on panels and 6 px on controls. |
| Q201 | Accepted recommendation | Use subtle depth: 1 px inner edge highlights, soft tinted shadows and occasional light translucency without heavy blur. |
| Q202 | Accepted with owner amendment (owner answered "C") | Do not add a separate high-contrast theme; respect the system contrast setting. |
| Q203 | Accepted with owner amendment (owner answered "B, but A as an option") | Use motion catalogue B (spring transitions and shared-element morphing between views) as the default; keep catalogue A (calmer timing, no springs or morphing) as a selectable motion option. Reduced motion still disables non-essential motion. |
| Q204 | Accepted recommendation | Build one interactive, local-only browser prototype under `prototypes/wp12/hifi/`: Workbench with Relay default, a switcher for Ion, Pulsar, Phosphor and light, animated collapsible and resizable side panels, all three WP12 scenarios with fixture data, and a reduced-motion toggle. Budget cap: 3 agent-hours, €0. The productive shell needs separate approval. |
| Q205 | Accepted recommendation | Custom accent replaces only the interactive colour of the chosen palette family (AA-checked, with preview); live colours stay unchanged. |

## Palette study tokens

These are study tokens from [the colour study](../prototypes/wp12/palettes.html), not final semantic theme tokens. They have not been contrast-audited.

| Family | Base | Panel | Interactive | Live |
|---|---|---|---|---|
| Ion (A) | `#070F1D` | `#101F33` | `#78B5FF` | `#46F5EB` |
| Pulsar (B) | `#100D1C` | `#211932` | `#C6A1FF` | `#FF76BE` |
| Phosphor (E) | `#030C07` | `#091C11` | `#85FBA1` | `#43FF78` |
| Relay (F) | `#080E1D` | `#16162C` | `#78B5FF`, `#C6A1FF` | `#43FF78` |

The study is a simulation with a resting/running toggle and independent Projects and Inspector visibility switches. A temporary Chromium harness exercised all five cards across the eight toggle states (40 checks passed); 1280 px and 390 px renders were inspected visually. Neither those checks nor the screenshots prove WCAG contrast or accessibility.

## Amendments to Round 9

- **Q157** — The neutral graphite/charcoal palette, restrained teal accent, minimal-effect direction and "minimal shadow" are superseded by Q191–Q193. Typography, icon set, radii and shadow depth are re-decided in Q199–Q201. The ban on hover-only critical information and on robot avatars stays.
- **Q158** — Semantic-token themes, custom accent, density, text and code size, content width, panel visibility, reduced motion and later importable theme packages remain. Light is a neutral off-white theme with the family accent (Q196). Per Q202 there is no separate high-contrast theme; the system contrast setting is respected. Custom accent is decided in Q205: it replaces only the interactive colour, is AA-checked with a preview, and leaves live colours unchanged.
- **Q159** — Motion is decided in Q198 and Q203: feedback 80–180 ms, panels 180–320 ms, ambient effects only while a real task is active and disabled under reduced motion; catalogue B is the default, catalogue A stays selectable. Artificial delays, token animation and decorative loops stay forbidden.
- **Q162** — WCAG 2.2 AA stays required for every palette. First contrast sampling of the prototype is recorded below; it is not WCAG conformance evidence.

## Open items (next frontier)

None in the design interview; it is closed. Outside this round the owner set productive shell scope and budget open upward (no upper cap) on 2026-12-17 and treated the prototype as complete; a concrete WP01-backed shell scope and acceptance list remain to be written. Custom accent (Q205) belongs to that shell slice, not a prototype retrofit.

## Planned acceptance checks for the high-fidelity prototype (not results)

- All four palette families and the neutral light theme render the Workbench with the same fixture and no layout shift on switching.
- Left and right panels collapse, expand and resize with the chosen motion; a reduced-motion or calm-motion setting removes non-essential motion.
- All three WP12 scenarios reach the same end states as the concept slice with fixture data only.
- Text and status contrast are sampled in every family in both themes; failures are fixed rather than waived; status is never colour alone.
- Streaming shows no per-token text animation and no fake progress; hidden reasoning is never rendered.
- No external network requests, no credentials and no live provider calls.
- Custom accent changes only interactive-colour controls (with AA check and preview), leaves live colours unchanged and passes the same contrast sampling.

## High-fidelity prototype — owner go and local results (2026-12-17)

The owner gave the go for the Q204 prototype on 2026-12-17 (cap 3 agent-hours, €0 external spend). It lives in [`prototypes/wp12/hifi/`](../prototypes/wp12/hifi/index.html) and opens from `index.html` by file URL or a loopback server. Files: `index.html`, `styles.css`, `app.js`, bundled local fonts (Geist, Geist Mono, Phosphor subset) and `check.cjs`. Local build and verification ran 14:30–14:46 CET; token count unavailable.

Implemented: the Workbench shell (projects sidebar, conversation, inspector, compact status bar) with Relay default, Ion/Pulsar/Phosphor and light switcher, System/Dark/Light appearance, Expressive/Calm motion, reduced-motion simulation, animated collapsing and resizing side panels (pointer and keyboard) and the three WP12 scenarios on fixture data. Composer follow-ups are noted locally without a model call. Q205 custom accent is not part of the prototype.

Run `NODE_PATH=<directory containing playwright> node prototypes/wp12/hifi/check.cjs` with Chromium. The local run (Playwright 1.65.2, Chromium) printed:

    Minimum sampled contrast 5.21
    Functional, theme, responsive and reduced-motion checks passed
    Loopback HTTP, initial state parameters and local-only requests passed

Actually exercised: keyboard reachability with visible focus outlines; coding dialog focus on Dismiss, pending after Esc and Dismiss, deny and approve on separate runs, both file diffs; question streaming, grouped activity, announcement sequence and replay; goal blocked gate, prerequisite, finish patch, verification and reset; left/right collapse, Ctrl+B, pointer drag and arrow-key resize with `inert`; eight family/appearance combinations across all three scenarios; calm and expressive motion, simulated and system reduced motion; no horizontal overflow at 320, 390, 640, 1001, 1100, 1280 and 1600 px and at the 200 % zoom equivalent (640 CSS px at device scale 2); no external requests and no page errors in file and loopback HTTP modes.

Limits: these are Chromium fixture checks, not assistive-technology, native zoom or WCAG conformance evidence. Linux WebKit/Tauri, OS input, screen-reader behaviour, mobile soft keyboard and production controls remain untested. The productive shell is still unauthorized.

On 2026-12-17 the owner treated this prototype as complete and set the productive shell scope and budget open upward (no upper cap). No shell implementation has started: a WP01-backed shell scope and acceptance list still has to be written, and custom accent (Q205) belongs to that shell slice rather than a prototype retrofit.
