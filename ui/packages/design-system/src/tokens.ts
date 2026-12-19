/**
 * SynapBench shared design system tokens.
 *
 * Single source of truth for semantic colour roles, typography, radii and
 * motion. The committed CSS in `styles/tokens.css` must match these tables;
 * `tests/tokens.test.ts` parses the CSS and fails on drift.
 */

export const PALETTE_FAMILIES = ['relay', 'ion', 'pulsar', 'phosphor'] as const;
export type PaletteFamily = (typeof PALETTE_FAMILIES)[number];
export const DEFAULT_FAMILY: PaletteFamily = 'relay';

export const APPEARANCES = ['dark', 'light'] as const;
export type Appearance = (typeof APPEARANCES)[number];

export const MOTION_CATALOGUES = ['expressive', 'calm'] as const;
export type MotionCatalogue = (typeof MOTION_CATALOGUES)[number];
export const DEFAULT_MOTION: MotionCatalogue = 'expressive';

export interface SemanticTokens {
  bg: string;
  panel: string;
  panel2: string;
  raised: string;
  line: string;
  lineStrong: string;
  control: string;
  text: string;
  muted: string;
  accent: string;
  accent2: string;
  live: string;
  onAccent: string;
  accentSoft: string;
  accent2Soft: string;
  liveSoft: string;
  glow: string;
  shadow: string;
  inset: string;
  codeBg: string;
  diffDelBg: string;
  diffAddBg: string;
  diffDelFg: string;
  diffAddFg: string;
  danger: string;
  warning: string;
  success: string;
  dangerSoft: string;
  warningSoft: string;
  successSoft: string;
}

const DARK_STATUS = {
  danger: '#FF8E8E',
  warning: '#FFD166',
  success: '#7BE495',
  dangerSoft: 'rgba(255, 142, 142, .12)',
  warningSoft: 'rgba(255, 209, 102, .12)',
  successSoft: 'rgba(123, 228, 149, .12)',
} as const;

const LIGHT_STATUS = {
  danger: '#B42318',
  warning: '#7A3F00',
  success: '#05603A',
  dangerSoft: 'rgba(180, 35, 24, .10)',
  warningSoft: 'rgba(122, 63, 0, .10)',
  successSoft: 'rgba(5, 96, 58, .10)',
} as const;

const DARK_RELAY: SemanticTokens = {
  bg: '#080E1D',
  panel: '#111528',
  panel2: '#171C33',
  raised: '#1D2340',
  line: 'rgba(255, 255, 255, .10)',
  lineStrong: 'rgba(255, 255, 255, .20)',
  control: 'rgba(255, 255, 255, .42)',
  text: '#EDF1FB',
  muted: '#A9B4CF',
  accent: '#78B5FF',
  accent2: '#C6A1FF',
  live: '#43FF78',
  onAccent: '#08101F',
  accentSoft: 'color-mix(in srgb, var(--accent) 12%, transparent)',
  accent2Soft: 'color-mix(in srgb, var(--accent-2) 12%, transparent)',
  liveSoft: 'color-mix(in srgb, var(--live) 12%, transparent)',
  glow: 'color-mix(in srgb, var(--live) 42%, transparent)',
  shadow: '0 18px 44px rgba(0, 0, 0, .45), 0 2px 8px rgba(0, 0, 0, .30)',
  inset: 'inset 0 1px 0 rgba(255, 255, 255, .09)',
  codeBg: '#0A1020',
  diffDelBg: 'rgba(255, 120, 120, .12)',
  diffAddBg: 'rgba(67, 255, 120, .10)',
  diffDelFg: '#FFA0A0',
  diffAddFg: '#7BFFA5',
  ...DARK_STATUS,
};

const DARK_OVERRIDES: Record<Exclude<PaletteFamily, 'relay'>, Partial<SemanticTokens>> = {
  ion: {
    bg: '#070F1D',
    panel: '#0E1B2E',
    panel2: '#13243C',
    raised: '#182B47',
    line: 'rgba(160, 200, 255, .13)',
    lineStrong: 'rgba(160, 200, 255, .26)',
    control: 'rgba(160, 200, 255, .58)',
    text: '#EAF2FF',
    muted: '#A6B6D2',
    accent: '#78B5FF',
    accent2: '#46F5EB',
    live: '#46F5EB',
    onAccent: '#05121F',
    codeBg: '#081222',
  },
  pulsar: {
    bg: '#100D1C',
    panel: '#19152C',
    panel2: '#221C3C',
    raised: '#2A2248',
    line: 'rgba(216, 190, 255, .14)',
    lineStrong: 'rgba(216, 190, 255, .28)',
    control: 'rgba(216, 190, 255, .56)',
    text: '#F0EBFF',
    muted: '#B3A8D2',
    accent: '#C6A1FF',
    accent2: '#FF76BE',
    live: '#FF76BE',
    onAccent: '#160C24',
    codeBg: '#120E20',
  },
  phosphor: {
    bg: '#030C07',
    panel: '#08190F',
    panel2: '#0D2417',
    raised: '#123020',
    line: 'rgba(160, 255, 200, .13)',
    lineStrong: 'rgba(160, 255, 200, .26)',
    control: 'rgba(160, 255, 200, .50)',
    text: '#E4FFEC',
    muted: '#A3CDB0',
    accent: '#85FBA1',
    accent2: '#43FF78',
    live: '#43FF78',
    onAccent: '#04150A',
    codeBg: '#06130B',
  },
};

const LIGHT_RELAY: SemanticTokens = {
  bg: '#F5F7FB',
  panel: '#EBEFF7',
  panel2: '#FFFFFF',
  raised: '#FFFFFF',
  line: 'rgba(15, 23, 42, .12)',
  lineStrong: 'rgba(15, 23, 42, .24)',
  control: 'rgba(15, 23, 42, .54)',
  text: '#0E1526',
  muted: '#445068',
  accent: '#1B54BA',
  accent2: '#6D3FD4',
  live: '#0B6E41',
  onAccent: '#FFFFFF',
  accentSoft: 'color-mix(in srgb, var(--accent) 10%, transparent)',
  accent2Soft: 'color-mix(in srgb, var(--accent-2) 10%, transparent)',
  liveSoft: 'color-mix(in srgb, var(--live) 10%, transparent)',
  glow: 'color-mix(in srgb, var(--live) 42%, transparent)',
  shadow: '0 14px 34px rgba(30, 41, 59, .12), 0 1px 3px rgba(30, 41, 59, .08)',
  inset: 'inset 0 1px 0 rgba(255, 255, 255, .75)',
  codeBg: '#EEF2F8',
  diffDelBg: 'rgba(180, 35, 24, .09)',
  diffAddBg: 'rgba(6, 118, 71, .09)',
  diffDelFg: '#A2120A',
  diffAddFg: '#045F32',
  ...LIGHT_STATUS,
};

const LIGHT_ACCENT_OVERRIDES: Record<
  Exclude<PaletteFamily, 'relay'>,
  Pick<SemanticTokens, 'accent' | 'accent2' | 'live'>
> = {
  ion: { accent: '#1A47C4', accent2: '#08666F', live: '#08666F' },
  pulsar: { accent: '#6622C9', accent2: '#A61867', live: '#A61867' },
  phosphor: { accent: '#11603B', accent2: '#0A6A34', live: '#0A6A34' },
};

function buildDark(family: PaletteFamily): SemanticTokens {
  if (family === 'relay') {
    return DARK_RELAY;
  }
  return { ...DARK_RELAY, ...DARK_OVERRIDES[family] };
}

function buildLight(family: PaletteFamily): SemanticTokens {
  if (family === 'relay') {
    return LIGHT_RELAY;
  }
  return { ...LIGHT_RELAY, ...LIGHT_ACCENT_OVERRIDES[family] };
}

export const DARK_TOKENS: Record<PaletteFamily, SemanticTokens> = {
  relay: buildDark('relay'),
  ion: buildDark('ion'),
  pulsar: buildDark('pulsar'),
  phosphor: buildDark('phosphor'),
};

export const LIGHT_TOKENS: Record<PaletteFamily, SemanticTokens> = {
  relay: buildLight('relay'),
  ion: buildLight('ion'),
  pulsar: buildLight('pulsar'),
  phosphor: buildLight('phosphor'),
};

export interface StatusColours {
  danger: string;
  warning: string;
  success: string;
  dangerSoft: string;
  warningSoft: string;
  successSoft: string;
}

/** Fixed error/warning/success colours, identical across palette families. */
export const FIXED_STATUS_COLOURS: Record<Appearance, StatusColours> = {
  dark: DARK_STATUS,
  light: LIGHT_STATUS,
};

export const RADII = {
  panelMin: 8,
  panel: 10,
  panelMax: 12,
  control: 6,
} as const;

export const TYPOGRAPHY = {
  ui: "'Geist Variable', 'Geist', system-ui, sans-serif",
  mono: "'Geist Mono Variable', 'Geist Mono', ui-monospace, monospace",
  iconFamily: 'Phosphor',
} as const;

export const MOTION_DURATIONS = {
  feedbackMin: 80,
  feedback: 140,
  feedbackMax: 180,
  panelMin: 180,
  panel: 220,
  panelMax: 320,
  slow: 320,
  spring: 420,
} as const;

export const EASINGS = {
  out: 'cubic-bezier(.2, .8, .2, 1)',
  spring:
    'linear(0, .006, .025 2.8%, .101 6.1%, .539 18.9%, .721 25.3%, .849 31.5%, .937 38.1%, .968 41.8%, .991 45.7%, 1.006 50.1%, 1.015 55%, 1.017 63.9%, 1.001 85.9%, 1)',
} as const;

export const CSS_VARIABLE_NAMES: Record<keyof SemanticTokens, string> = {
  bg: '--bg',
  panel: '--panel',
  panel2: '--panel-2',
  raised: '--raised',
  line: '--line',
  lineStrong: '--line-strong',
  control: '--control',
  text: '--text',
  muted: '--muted',
  accent: '--accent',
  accent2: '--accent-2',
  live: '--live',
  onAccent: '--on-accent',
  accentSoft: '--accent-soft',
  accent2Soft: '--accent-2-soft',
  liveSoft: '--live-soft',
  glow: '--glow',
  shadow: '--shadow',
  inset: '--inset',
  codeBg: '--code-bg',
  diffDelBg: '--diff-del-bg',
  diffAddBg: '--diff-add-bg',
  diffDelFg: '--diff-del-fg',
  diffAddFg: '--diff-add-fg',
  danger: '--danger',
  warning: '--warning',
  success: '--success',
  dangerSoft: '--danger-soft',
  warningSoft: '--warning-soft',
  successSoft: '--success-soft',
};
