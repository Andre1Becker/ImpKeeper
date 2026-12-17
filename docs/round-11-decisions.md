# Round 11 — WP12 visual direction and palette families

The owner answered the WP12 design interview on 2026-12-17: Q191–Q193 are decided. The interview continues; everything not listed here stays open. This round amends the visual aesthetic of [Round 9](round-9-decisions.md). No shell implementation, budget or other work is authorized.

| Question | Source | Decision |
|---|---|---|
| Q191 | Accepted recommendation (interview Q1, owner answered "B, D") | Use the combination Modern Premium × Futuristic Command Center as the visual direction: polished, calm surfaces at rest, spatial depth, selective light/glow accents and animated activity when agents work. Avoid a cluttered gaming dashboard. |
| Q192 | Accepted with owner amendment (interview Q2, owner answered "C, d, e") | Use adaptive futuristic intensity across the selected levels: from the balanced C look (about 50 % Premium / 50 % Futuristic) at rest toward the strongest D look (about 30 % Premium / 70 % Futuristic) during intensive multi-agent activity. Effects show real state changes only; no artificial delays, fake progress or decorative loops. |
| Q193 | Accepted with owner selection (interview Q3, owner answered "A, B, E, F") | Retain four palette families: **Ion** (A), **Pulsar** (B), **Phosphor** (E, CRT green) and **Relay** (F, combination of Ion, Pulsar and CRT green). Do not use Ember (C). |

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

- **Q157** — The neutral graphite/charcoal palette, restrained teal accent, minimal-effect direction and "minimal shadow" are superseded by Q191–Q193. Typography (Inter and JetBrains Mono), radii, separators, icon set and shadow depth are not yet re-decided. The ban on hover-only critical information and on robot avatars stays.
- **Q158** — Semantic-token themes, custom accent, density, text and code size, content width, panel visibility, reduced motion and later importable theme packages remain. Light, high-contrast and custom-accent variants of the four selected families are still open.
- **Q159** — Motion timing and reduced-motion rules remain until the motion round; any change is recorded in this round.
- **Q162** — WCAG 2.2 AA stays required for every palette; contrast audits are still pending.

## Open items (next frontier)

- default palette and the role of each family (especially CRT green)
- light and high-contrast variants
- semantic colour roles
- motion catalogue and timing
- typography, icons, radii and shadow depth
- scope and budget of the high-fidelity prototype before shell approval
