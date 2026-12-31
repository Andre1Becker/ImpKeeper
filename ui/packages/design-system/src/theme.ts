import { applyCustomAccent, checkCustomAccent, type CustomAccentCheck } from './contrast';
import {
  CSS_VARIABLE_NAMES,
  DARK_TOKENS,
  LIGHT_TOKENS,
  type Appearance,
  type PaletteFamily,
  type SemanticTokens,
} from './tokens';

export interface ResolvedTheme {
  family: PaletteFamily;
  appearance: Appearance;
  tokens: SemanticTokens;
  customAccent: string | null;
}

export interface ThemeResolution {
  theme: ResolvedTheme;
  accentCheck: CustomAccentCheck | null;
  accentRefusal: string[] | null;
}

export const THEME_ATTRIBUTES = {
  family: 'data-family',
  appearance: 'data-resolved',
  motion: 'data-motion',
  layout: 'data-layout',
  template: 'data-template',
  reduceMotion: 'data-reduce-motion',
} as const;

export function resolveAppearance(
  setting: Appearance | 'system',
  prefersDark: boolean,
): Appearance {
  if (setting === 'system') {
    return prefersDark ? 'dark' : 'light';
  }
  return setting;
}

/**
 * Resolves a palette family/appearance pair and optionally applies a Q205
 * custom interactive accent. A refused accent keeps the base interactive
 * colour and reports its fixed failure labels; it never partially applies.
 */
export function resolveTheme(
  family: PaletteFamily,
  appearance: Appearance,
  customAccent: string | null = null,
): ThemeResolution {
  const base: SemanticTokens = appearance === 'dark' ? DARK_TOKENS[family] : LIGHT_TOKENS[family];
  if (!customAccent) {
    return {
      theme: { family, appearance, tokens: base, customAccent: null },
      accentCheck: null,
      accentRefusal: null,
    };
  }
  const check = checkCustomAccent(base, customAccent);
  const applied = applyCustomAccent(base, customAccent);
  if (!applied) {
    return {
      theme: { family, appearance, tokens: base, customAccent: null },
      accentCheck: check,
      accentRefusal: check.failures,
    };
  }
  return {
    theme: { family, appearance, tokens: applied.tokens, customAccent: applied.check.accent },
    accentCheck: check,
    accentRefusal: null,
  };
}

export function cssVariablesFor(tokens: SemanticTokens): Record<string, string> {
  const variables: Record<string, string> = {};
  for (const [role, variable] of Object.entries(CSS_VARIABLE_NAMES)) {
    variables[variable] = tokens[role as keyof SemanticTokens];
  }
  return variables;
}

export interface ThemeStyle {
  family: PaletteFamily;
  appearance: Appearance;
  variables: Record<string, string>;
}

export function themeStyle(resolution: ThemeResolution): ThemeStyle {
  const { theme } = resolution;
  const variables = cssVariablesFor(theme.tokens);
  if (theme.customAccent) {
    variables['--accent'] = theme.tokens.accent;
    variables['--on-accent'] = theme.tokens.onAccent;
  }
  return { family: theme.family, appearance: theme.appearance, variables };
}
