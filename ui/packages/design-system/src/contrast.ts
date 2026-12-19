/**
 * WCAG 2.2 contrast helpers used for token audit tests and the Q205 custom
 * interactive accent check.
 */

import type { SemanticTokens } from './tokens';

export const AA_TEXT_CONTRAST = 4.5;
export const AA_NON_TEXT_CONTRAST = 3;

export type Rgb = readonly [number, number, number];

export function hexToRgb(hex: string): Rgb | null {
  const match = /^#([0-9a-fA-F]{6})$/.exec(hex.trim());
  if (!match) {
    return null;
  }
  const value = match[1] ?? '';
  return [
    Number.parseInt(value.slice(0, 2), 16),
    Number.parseInt(value.slice(2, 4), 16),
    Number.parseInt(value.slice(4, 6), 16),
  ];
}

export function rgbToHex(rgb: Rgb): string {
  const channel = (value: number) =>
    Math.max(0, Math.min(255, Math.round(value)))
      .toString(16)
      .padStart(2, '0');
  return `#${channel(rgb[0])}${channel(rgb[1])}${channel(rgb[2])}`.toUpperCase();
}

function linear(channel: number): number {
  const c = channel / 255;
  return c <= 0.03928 ? c / 12.92 : Math.pow((c + 0.055) / 1.055, 2.4);
}

export function relativeLuminance(rgb: Rgb): number {
  return 0.2126 * linear(rgb[0]) + 0.7152 * linear(rgb[1]) + 0.0722 * linear(rgb[2]);
}

interface ParsedColour {
  rgb: Rgb;
  alpha: number;
}

function parseColour(value: string): ParsedColour | null {
  const hex = hexToRgb(value);
  if (hex) {
    return { rgb: hex, alpha: 1 };
  }
  const match = /^rgba?\(\s*(\d+)\s*,\s*(\d+)\s*,\s*(\d+)(?:\s*,\s*([0-9.]+))?\s*\)$/.exec(
    value.trim(),
  );
  if (!match) {
    return null;
  }
  const red = Number(match[1]);
  const green = Number(match[2]);
  const blue = Number(match[3]);
  const alpha = match[4] === undefined ? 1 : Number(match[4]);
  if (red > 255 || green > 255 || blue > 255 || Number.isNaN(alpha) || alpha < 0 || alpha > 1) {
    return null;
  }
  return { rgb: [red, green, blue], alpha };
}

function composite(colour: ParsedColour, backdrop: Rgb): Rgb {
  const blend = (channel: number, base: number) =>
    channel * colour.alpha + base * (1 - colour.alpha);
  return [
    blend(colour.rgb[0], backdrop[0]),
    blend(colour.rgb[1], backdrop[1]),
    blend(colour.rgb[2], backdrop[2]),
  ];
}

/**
 * Resolves a hex or rgba token colour to an opaque RGB value, compositing
 * translucent surfaces over the given backdrop.
 */
export function resolveColour(value: string, backdrop: Rgb): Rgb | null {
  const parsed = parseColour(value);
  if (!parsed) {
    return null;
  }
  return parsed.alpha >= 1 ? parsed.rgb : composite(parsed, backdrop);
}

export function contrastRatio(first: string, second: string): number | null {
  const a = hexToRgb(first);
  const b = hexToRgb(second);
  if (!a || !b) {
    return null;
  }
  const la = relativeLuminance(a);
  const lb = relativeLuminance(b);
  const lighter = Math.max(la, lb);
  const darker = Math.min(la, lb);
  return (lighter + 0.05) / (darker + 0.05);
}

export interface ContrastRequirement {
  foreground: keyof SemanticTokens;
  background: keyof SemanticTokens;
  minimum: number;
}

/** Semantic role pairs every palette must satisfy in both appearances. */
export const REQUIRED_CONTRAST_PAIRS: readonly ContrastRequirement[] = [
  { foreground: 'text', background: 'bg', minimum: AA_TEXT_CONTRAST },
  { foreground: 'text', background: 'panel', minimum: AA_TEXT_CONTRAST },
  { foreground: 'text', background: 'panel2', minimum: AA_TEXT_CONTRAST },
  { foreground: 'text', background: 'raised', minimum: AA_TEXT_CONTRAST },
  { foreground: 'muted', background: 'bg', minimum: AA_TEXT_CONTRAST },
  { foreground: 'muted', background: 'panel', minimum: AA_TEXT_CONTRAST },
  { foreground: 'muted', background: 'panel2', minimum: AA_TEXT_CONTRAST },
  { foreground: 'muted', background: 'raised', minimum: AA_TEXT_CONTRAST },
  { foreground: 'accent', background: 'bg', minimum: AA_TEXT_CONTRAST },
  { foreground: 'accent', background: 'panel', minimum: AA_TEXT_CONTRAST },
  { foreground: 'accent', background: 'panel2', minimum: AA_TEXT_CONTRAST },
  { foreground: 'accent', background: 'raised', minimum: AA_TEXT_CONTRAST },
  { foreground: 'onAccent', background: 'accent', minimum: AA_TEXT_CONTRAST },
  { foreground: 'accent2', background: 'bg', minimum: AA_TEXT_CONTRAST },
  { foreground: 'accent2', background: 'panel', minimum: AA_TEXT_CONTRAST },
  { foreground: 'accent2', background: 'panel2', minimum: AA_TEXT_CONTRAST },
  { foreground: 'accent2', background: 'raised', minimum: AA_TEXT_CONTRAST },
  { foreground: 'live', background: 'bg', minimum: AA_TEXT_CONTRAST },
  { foreground: 'live', background: 'panel', minimum: AA_TEXT_CONTRAST },
  { foreground: 'live', background: 'panel2', minimum: AA_TEXT_CONTRAST },
  { foreground: 'live', background: 'raised', minimum: AA_TEXT_CONTRAST },
  { foreground: 'danger', background: 'bg', minimum: AA_TEXT_CONTRAST },
  { foreground: 'danger', background: 'panel', minimum: AA_TEXT_CONTRAST },
  { foreground: 'danger', background: 'panel2', minimum: AA_TEXT_CONTRAST },
  { foreground: 'danger', background: 'raised', minimum: AA_TEXT_CONTRAST },
  { foreground: 'warning', background: 'bg', minimum: AA_TEXT_CONTRAST },
  { foreground: 'warning', background: 'panel', minimum: AA_TEXT_CONTRAST },
  { foreground: 'warning', background: 'panel2', minimum: AA_TEXT_CONTRAST },
  { foreground: 'warning', background: 'raised', minimum: AA_TEXT_CONTRAST },
  { foreground: 'success', background: 'bg', minimum: AA_TEXT_CONTRAST },
  { foreground: 'success', background: 'panel', minimum: AA_TEXT_CONTRAST },
  { foreground: 'success', background: 'panel2', minimum: AA_TEXT_CONTRAST },
  { foreground: 'success', background: 'raised', minimum: AA_TEXT_CONTRAST },
  { foreground: 'diffDelFg', background: 'diffDelBg', minimum: AA_TEXT_CONTRAST },
  { foreground: 'diffAddFg', background: 'diffAddBg', minimum: AA_TEXT_CONTRAST },
  { foreground: 'control', background: 'bg', minimum: AA_NON_TEXT_CONTRAST },
  { foreground: 'control', background: 'panel', minimum: AA_NON_TEXT_CONTRAST },
  { foreground: 'control', background: 'panel2', minimum: AA_NON_TEXT_CONTRAST },
];

export interface ContrastFailure {
  foreground: keyof SemanticTokens;
  background: keyof SemanticTokens;
  ratio: number;
  minimum: number;
}

export function auditTokenContrast(
  tokens: SemanticTokens,
  pairs: readonly ContrastRequirement[] = REQUIRED_CONTRAST_PAIRS,
): ContrastFailure[] {
  const failures: ContrastFailure[] = [];
  const panel = hexToRgb(tokens.panel) ?? [0, 0, 0];
  for (const pair of pairs) {
    const background = resolveColour(tokens[pair.background], panel);
    const foreground = background ? resolveColour(tokens[pair.foreground], background) : null;
    const ratio =
      background && foreground ? contrastRatio(rgbToHex(foreground), rgbToHex(background)) : null;
    if (ratio === null || ratio < pair.minimum) {
      failures.push({
        foreground: pair.foreground,
        background: pair.background,
        ratio: ratio ?? 0,
        minimum: pair.minimum,
      });
    }
  }
  return failures;
}

export interface CustomAccentCheck {
  ok: boolean;
  accent: string | null;
  onAccent: string | null;
  ratios: Record<string, number>;
  failures: string[];
}

const CUSTOM_ACCENT_INVALID = 'interface_accent_invalid';
const CUSTOM_ACCENT_CONTRAST = 'interface_accent_contrast';

/**
 * Q205: a custom accent replaces only the interactive colour. It must reach
 * 4.5:1 against the surfaces it is used on and pair with a readable
 * on-accent foreground; otherwise it is refused and never applied.
 */
export function checkCustomAccent(tokens: SemanticTokens, candidate: string): CustomAccentCheck {
  const normalized = candidate.trim().toUpperCase();
  if (!hexToRgb(normalized)) {
    return {
      ok: false,
      accent: null,
      onAccent: null,
      ratios: {},
      failures: [CUSTOM_ACCENT_INVALID],
    };
  }
  const surfaces: Array<keyof SemanticTokens> = ['bg', 'panel', 'panel2', 'raised'];
  const ratios: Record<string, number> = {};
  const failures: string[] = [];
  let surfaceOk = true;
  for (const surface of surfaces) {
    const ratio = contrastRatio(normalized, tokens[surface]);
    ratios[`accent_on_${surface}`] = ratio === null ? 0 : Number(ratio.toFixed(2));
    if (ratio === null || ratio < AA_TEXT_CONTRAST) {
      surfaceOk = false;
    }
  }
  const darkOnAccent = '#08101F';
  const lightOnAccent = '#FFFFFF';
  const darkRatio = contrastRatio(darkOnAccent, normalized) ?? 0;
  const lightRatio = contrastRatio(lightOnAccent, normalized) ?? 0;
  const onAccent = darkRatio >= lightRatio ? darkOnAccent : lightOnAccent;
  const onAccentRatio = Math.max(darkRatio, lightRatio);
  ratios.on_accent = Number(onAccentRatio.toFixed(2));
  const pairedOk = onAccentRatio >= AA_TEXT_CONTRAST;
  if (!surfaceOk || !pairedOk) {
    failures.push(CUSTOM_ACCENT_CONTRAST);
  }
  return {
    ok: failures.length === 0,
    accent: failures.length === 0 ? normalized : null,
    onAccent: failures.length === 0 ? onAccent : null,
    ratios,
    failures,
  };
}

/**
 * Applies a checked custom accent. Live colours and every non-interactive
 * role stay unchanged. Returns null when the candidate is refused.
 */
export function applyCustomAccent(
  tokens: SemanticTokens,
  candidate: string,
): { tokens: SemanticTokens; check: CustomAccentCheck } | null {
  const check = checkCustomAccent(tokens, candidate);
  if (!check.ok || !check.accent || !check.onAccent) {
    return null;
  }
  return {
    check,
    tokens: { ...tokens, accent: check.accent, onAccent: check.onAccent },
  };
}
