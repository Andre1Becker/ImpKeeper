import { readFileSync } from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { describe, expect, it } from 'vitest';
import {
  AA_NON_TEXT_CONTRAST,
  AA_TEXT_CONTRAST,
  DEFAULT_FAMILY,
  DEFAULT_MOTION,
  DARK_TOKENS,
  EASINGS,
  FIXED_STATUS_COLOURS,
  LIGHT_TOKENS,
  LAYOUT_PRESET_LABELS,
  LAYOUT_PRESETS,
  MOTION_DURATIONS,
  PALETTE_FAMILIES,
  RADII,
  TYPOGRAPHY,
  CSS_VARIABLE_NAMES,
  applyCustomAccent,
  auditTokenContrast,
  contrastRatio,
  resolveColour,
  rgbToHex,
  checkCustomAccent,
  cssVariablesFor,
  resolveMotion,
  resolveTheme,
  resolveViewMorph,
  themeStyle,
  VIEW_MORPH_NO_SHARED_ELEMENT,
  VIEW_MORPH_REASONS,
  VIEW_MORPH_TRANSFORM_ORIGIN,
  viewMorphKeyframes,
  type Appearance,
  type PaletteFamily,
  type SemanticTokens,
} from '../src/index';

const here = path.dirname(fileURLToPath(import.meta.url));
const tokensCss = readFileSync(path.resolve(here, '../src/styles/tokens.css'), 'utf8');

function parseCssVariables(css: string): Map<string, Map<string, string>> {
  const withoutComments = css.replace(/\/\*[\s\S]*?\*\//g, '');
  const beforeMedia = withoutComments.split('@media')[0] ?? '';
  const blocks = new Map<string, Map<string, string>>();
  const rule = /([^{}]+)\{([^{}]*)\}/g;
  let match: RegExpExecArray | null;
  while ((match = rule.exec(beforeMedia))) {
    const selector = (match[1] ?? '').trim().replace(/\s+/g, ' ').replace(/'/g, '"');
    const declarations = match[2] ?? '';
    const variables = blocks.get(selector) ?? new Map<string, string>();
    for (const declaration of declarations.split(';')) {
      const index = declaration.indexOf(':');
      if (index === -1) {
        continue;
      }
      const name = declaration.slice(0, index).trim();
      const value = declaration.slice(index + 1).trim();
      if (name.startsWith('--')) {
        variables.set(name, value);
      }
    }
    blocks.set(selector, variables);
  }
  return blocks;
}

const cssBlocks = parseCssVariables(tokensCss);

function normalizeCssValue(value: string | undefined): string {
  return (value ?? '')
    .trim()
    .replace(/\s+/g, ' ')
    .toLowerCase()
    .replace(/\(\s+/g, '(')
    .replace(/\s+\)/g, ')')
    .replace(/\d*\.?\d+/g, (number) => String(Number(number)));
}

function effectiveCssTokens(family: PaletteFamily, appearance: Appearance): Map<string, string> {
  const baseSelector = appearance === 'dark' ? ':root' : ':root[data-resolved="light"]';
  const merged = new Map<string, string>(cssBlocks.get(baseSelector) ?? []);
  const familySelector = `:root[data-family="${family}"][data-resolved="${appearance}"]`;
  for (const [name, value] of cssBlocks.get(familySelector) ?? []) {
    merged.set(name, value);
  }
  return merged;
}

describe('design tokens', () => {
  it('defines the four palette families with Relay as default', () => {
    expect(PALETTE_FAMILIES).toEqual(['relay', 'ion', 'pulsar', 'phosphor']);
    expect(DEFAULT_FAMILY).toBe('relay');
    expect(DEFAULT_MOTION).toBe('expressive');
    expect(LAYOUT_PRESETS).toEqual(['workbench', 'focus', 'control-center']);
    expect(LAYOUT_PRESET_LABELS.workbench).toBe('Workbench');
  });

  it('matches tokens.css to the TypeScript tables for all eight themes', () => {
    for (const family of PALETTE_FAMILIES) {
      for (const appearance of ['dark', 'light'] as const) {
        const tokens = appearance === 'dark' ? DARK_TOKENS[family] : LIGHT_TOKENS[family];
        const css = effectiveCssTokens(family, appearance);
        for (const [role, variable] of Object.entries(CSS_VARIABLE_NAMES)) {
          expect(normalizeCssValue(css.get(variable)), `${family}/${appearance} ${variable}`).toBe(
            normalizeCssValue(tokens[role as keyof SemanticTokens]),
          );
        }
      }
    }
  });

  it('matches non-colour CSS tokens (typography, radii, motion) to the TypeScript tables', () => {
    const root = cssBlocks.get(':root') ?? new Map<string, string>();
    expect(normalizeCssValue(root.get('--font-ui'))).toBe(normalizeCssValue(TYPOGRAPHY.ui));
    expect(normalizeCssValue(root.get('--font-mono'))).toBe(normalizeCssValue(TYPOGRAPHY.mono));
    expect(root.get('--r-panel-min')).toBe(`${RADII.panelMin}px`);
    expect(root.get('--r-panel')).toBe(`${RADII.panel}px`);
    expect(root.get('--r-panel-max')).toBe(`${RADII.panelMax}px`);
    expect(root.get('--r-ctl')).toBe(`${RADII.control}px`);
    expect(root.get('--dur-fast')).toBe(`${MOTION_DURATIONS.feedback}ms`);
    expect(root.get('--dur-panel')).toBe(`${MOTION_DURATIONS.panel}ms`);
    expect(root.get('--dur-slow')).toBe(`${MOTION_DURATIONS.slow}ms`);
    expect(root.get('--dur-spring')).toBe(`${MOTION_DURATIONS.spring}ms`);
    expect(normalizeCssValue(root.get('--ease-out'))).toBe(normalizeCssValue(EASINGS.out));
    expect(normalizeCssValue(root.get('--ease-spring'))).toBe(normalizeCssValue(EASINGS.spring));
    expect(normalizeCssValue(root.get('--ease-spring'))).toContain('linear(');
  });

  it('passes WCAG AA contrast for every required semantic pair in every theme', () => {
    for (const family of PALETTE_FAMILIES) {
      for (const appearance of ['dark', 'light'] as const) {
        const tokens = appearance === 'dark' ? DARK_TOKENS[family] : LIGHT_TOKENS[family];
        expect(auditTokenContrast(tokens), `${family}/${appearance}`).toEqual([]);
        for (const [foreground, background] of [
          ['text', 'bg'],
          ['muted', 'panel'],
          ['accent', 'panel'],
          ['danger', 'panel'],
        ] as const) {
          const first = tokens[foreground as keyof SemanticTokens];
          const second = tokens[background as keyof SemanticTokens];
          expect(first.startsWith('#')).toBe(true);
          expect(second.startsWith('#')).toBe(true);
        }
      }
    }
    expect(AA_TEXT_CONTRAST).toBe(4.5);
    expect(AA_NON_TEXT_CONTRAST).toBe(3);
  });

  it('keeps control-boundary contrast at 3:1 against every adjacent surface in every theme', () => {
    const surfaces = ['bg', 'panel', 'panel2', 'raised'] as const;
    for (const family of PALETTE_FAMILIES) {
      for (const appearance of ['dark', 'light'] as const) {
        const tokens = appearance === 'dark' ? DARK_TOKENS[family] : LIGHT_TOKENS[family];
        const base = tokens.bg;
        for (const own of surfaces) {
          const ownColour = resolveColour(tokens[own], [0, 0, 0]);
          const adjacent = resolveColour(tokens[own], [0, 0, 0]);
          const painted = resolveColour(tokens.control, adjacent ?? [0, 0, 0]);
          expect(ownColour, own).not.toBeNull();
          expect(painted, `${family}/${appearance} ${own}`).not.toBeNull();
          for (const other of surfaces) {
            const otherColour = resolveColour(tokens[other], [0, 0, 0]);
            if (!painted || !otherColour) {
              continue;
            }
            const ratio = contrastRatio(rgbToHex(painted), rgbToHex(otherColour));
            expect(ratio, `${family}/${appearance} control over ${own} vs ${other}`).not.toBeNull();
            expect(
              ratio ?? 0,
              `${family}/${appearance} control over ${own} vs ${other}`,
            ).toBeGreaterThanOrEqual(AA_NON_TEXT_CONTRAST);
          }
        }
        expect(base.length).toBeGreaterThan(0);
      }
    }
  });

  it('keeps fixed status colours identical across families in each appearance', () => {
    for (const appearance of ['dark', 'light'] as const) {
      const fixed = FIXED_STATUS_COLOURS[appearance];
      for (const family of PALETTE_FAMILIES) {
        const tokens = appearance === 'dark' ? DARK_TOKENS[family] : LIGHT_TOKENS[family];
        expect(tokens.danger).toBe(fixed.danger);
        expect(tokens.warning).toBe(fixed.warning);
        expect(tokens.success).toBe(fixed.success);
      }
    }
    const darkStatus = FIXED_STATUS_COLOURS.dark;
    const lightStatus = FIXED_STATUS_COLOURS.light;
    expect(darkStatus.danger).toBe('#FF8E8E');
    expect(lightStatus.danger).toBe('#B42318');
  });

  it('keeps light appearance on one neutral base with family accents only', () => {
    const relay = LIGHT_TOKENS.relay;
    for (const family of ['ion', 'pulsar', 'phosphor'] as const) {
      const tokens = LIGHT_TOKENS[family];
      expect(tokens.bg).toBe(relay.bg);
      expect(tokens.panel).toBe(relay.panel);
      expect(tokens.text).toBe(relay.text);
      expect(tokens.muted).toBe(relay.muted);
      expect(tokens.live).not.toBe(relay.live);
    }
    expect(LIGHT_TOKENS.ion.live).toBe('#08666F');
    expect(LIGHT_TOKENS.pulsar.live).toBe('#A61867');
    expect(LIGHT_TOKENS.phosphor.live).toBe('#0A6A34');
  });

  it('keeps radii, typography and motion within the Round 11 decisions', () => {
    expect(RADII.panel).toBeGreaterThanOrEqual(8);
    expect(RADII.panel).toBeLessThanOrEqual(12);
    expect(RADII.control).toBe(6);
    expect(TYPOGRAPHY.ui).toContain('Geist');
    expect(TYPOGRAPHY.mono).toContain('Geist Mono');
    expect(TYPOGRAPHY.iconFamily).toBe('Phosphor');
    expect(MOTION_DURATIONS.feedback).toBeGreaterThanOrEqual(80);
    expect(MOTION_DURATIONS.feedback).toBeLessThanOrEqual(180);
    expect(MOTION_DURATIONS.panel).toBeGreaterThanOrEqual(180);
    expect(MOTION_DURATIONS.panel).toBeLessThanOrEqual(320);
  });

  it('resolves motion catalogue B by default, A on request and reduced motion', () => {
    const expressive = resolveMotion('expressive', false);
    expect(expressive.useSpring).toBe(true);
    expect(expressive.transitionsEnabled).toBe(true);
    const calm = resolveMotion('calm', false);
    expect(calm.useSpring).toBe(false);
    expect(calm.durationPanelMs).toBe(MOTION_DURATIONS.panelMin);
    const systemReduced = resolveMotion('expressive', true);
    expect(systemReduced.reducedMotion).toBe(true);
    expect(systemReduced.transitionsEnabled).toBe(false);
    expect(systemReduced.durationPanelMs).toBe(0);
    const simulated = resolveMotion('expressive', false, true);
    expect(simulated.reducedMotion).toBe(true);
    expect(simulated.useSpring).toBe(false);
  });

  it('resolves the shared-element view morph only for catalogue B with reduced motion off and a selection', () => {
    const expressive = resolveMotion('expressive', false);
    const morph = resolveViewMorph(expressive, 'task-1');
    expect(morph).toEqual({
      kind: 'morph',
      durationMs: MOTION_DURATIONS.spring,
      easing: EASINGS.spring,
    });
    expect(resolveViewMorph(expressive, 'task-1')).toEqual(morph);
    expect(resolveViewMorph(resolveMotion('calm', false), 'task-1')).toEqual({
      kind: 'plain',
      reason: 'calm-catalogue',
    });
    expect(resolveViewMorph(expressive, null)).toEqual({
      kind: 'plain',
      reason: 'no-selected-task',
    });
    expect(resolveViewMorph(expressive, '')).toEqual({
      kind: 'plain',
      reason: 'no-selected-task',
    });
    for (const catalogue of ['expressive', 'calm'] as const) {
      for (const reduced of [
        resolveMotion(catalogue, true),
        resolveMotion(catalogue, false, true),
      ]) {
        expect(resolveViewMorph(reduced, 'task-1')).toEqual({
          kind: 'plain',
          reason: 'reduced-motion',
        });
      }
    }
    expect(VIEW_MORPH_NO_SHARED_ELEMENT).toBe('no-shared-element');
    expect(VIEW_MORPH_REASONS).toEqual(['reduced-motion', 'calm-catalogue', 'no-selected-task']);
    expect(VIEW_MORPH_TRANSFORM_ORIGIN).toBe('left top');
  });

  it('builds deterministic inverse-transform morph keyframes and fails closed on malformed rectangles', () => {
    const from = { left: 100, top: 40, width: 200, height: 40 };
    const to = { left: 120, top: 80, width: 100, height: 20 };
    const frozenFrom = Object.freeze({ ...from });
    const frozenTo = Object.freeze({ ...to });
    const frames = viewMorphKeyframes(frozenFrom, frozenTo);
    expect(frames).toEqual([
      { transform: 'translate(-20px, -40px) scale(2, 2)', transformOrigin: 'left top' },
      { transform: 'none', transformOrigin: 'left top' },
    ]);
    expect(viewMorphKeyframes(frozenFrom, frozenTo)).toEqual(frames);
    expect(frozenFrom).toEqual(from);
    expect(frozenTo).toEqual(to);
    expect(
      viewMorphKeyframes(
        { left: -10, top: -20, width: 33.3333, height: 10 },
        { left: 5, top: 10, width: 100, height: 20 },
      ),
    ).toEqual([
      { transform: 'translate(-15px, -30px) scale(0.333, 0.5)', transformOrigin: 'left top' },
      { transform: 'none', transformOrigin: 'left top' },
    ]);
    const bad = [
      { left: 0, top: 0, width: 0, height: 10 },
      { left: 0, top: 0, width: 10, height: 0 },
      { left: 0, top: 0, width: -10, height: 10 },
      { left: 0, top: 0, width: 10, height: -10 },
      { left: Number.NaN, top: 0, width: 10, height: 10 },
      { left: 0, top: Number.POSITIVE_INFINITY, width: 10, height: 10 },
      { left: 0, top: 0, width: Number.NaN, height: 10 },
      { left: 0, top: 0, width: 10, height: Number.NEGATIVE_INFINITY },
    ];
    for (const rect of bad) {
      expect(viewMorphKeyframes(from, rect)).toBeNull();
      expect(viewMorphKeyframes(rect, to)).toBeNull();
    }
    expect(viewMorphKeyframes(null as never, to)).toBeNull();
    expect(viewMorphKeyframes(from, { left: 0, top: 0 } as never)).toBeNull();
    expect(viewMorphKeyframes(from, 'rect' as never)).toBeNull();
  });
});

describe('theme resolution and custom accent', () => {
  it('resolves every family and appearance and exposes all CSS variables', () => {
    for (const family of PALETTE_FAMILIES) {
      for (const appearance of ['dark', 'light'] as const) {
        const resolution = resolveTheme(family, appearance);
        expect(resolution.theme.family).toBe(family);
        expect(resolution.theme.appearance).toBe(appearance);
        expect(resolution.theme.customAccent).toBeNull();
        const variables = cssVariablesFor(resolution.theme.tokens);
        expect(Object.keys(variables).sort()).toEqual(Object.values(CSS_VARIABLE_NAMES).sort());
        const style = themeStyle(resolution);
        expect(style.family).toBe(family);
        expect(style.variables['--accent']).toBe(resolution.theme.tokens.accent);
      }
    }
  });

  it('accepts a passing custom accent and changes only interactive roles', () => {
    const base = DARK_TOKENS.relay;
    const check = checkCustomAccent(base, '#a7c7ff');
    expect(check.ok).toBe(true);
    expect(check.accent).toBe('#A7C7FF');
    const applied = applyCustomAccent(base, '#a7c7ff');
    expect(applied).not.toBeNull();
    const updated = applied!.tokens;
    expect(updated.accent).toBe('#A7C7FF');
    expect(updated.onAccent).toBe(applied!.check.onAccent);
    for (const role of Object.keys(base) as Array<keyof SemanticTokens>) {
      if (role !== 'accent' && role !== 'onAccent') {
        expect(updated[role], role).toBe(base[role]);
      }
    }
    expect(updated.live).toBe(base.live);
  });

  it('refuses failing contrast and invalid accent values without partial application', () => {
    const base = DARK_TOKENS.relay;
    const failing = checkCustomAccent(base, '#223355');
    expect(failing.ok).toBe(false);
    expect(failing.failures).toContain('interface_accent_contrast');
    expect(applyCustomAccent(base, '#223355')).toBeNull();
    const invalid = checkCustomAccent(base, 'not-a-colour');
    expect(invalid.ok).toBe(false);
    expect(invalid.failures).toEqual(['interface_accent_invalid']);
    const resolution = resolveTheme('relay', 'dark', '#223355');
    expect(resolution.theme.customAccent).toBeNull();
    expect(resolution.theme.tokens.accent).toBe(base.accent);
    expect(resolution.accentRefusal).toEqual(['interface_accent_contrast']);
    const passing = resolveTheme('relay', 'dark', '#A7C7FF');
    expect(passing.theme.customAccent).toBe('#A7C7FF');
    expect(passing.theme.tokens.live).toBe(base.live);
    expect(passing.accentRefusal).toBeNull();
  });
});
