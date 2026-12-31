/**
 * Shell layout state: presets, panel bounds, restored persistence and
 * permission-neutral layout operations. Layout state is kept strictly
 * separate from fixture scenario state and authority.
 */

import {
  APPEARANCES,
  DEFAULT_FAMILY,
  PALETTE_FAMILIES,
  MOTION_CATALOGUES,
  type Appearance,
  type MotionCatalogue,
  type PaletteFamily,
} from './tokens';
import {
  DEFAULT_SHORTCUTS,
  SHORTCUT_ACTIONS,
  validateShortcutMap,
  type ShortcutMap,
} from './shortcuts';

export const LAYOUT_PRESETS = ['workbench', 'focus', 'control-center'] as const;
export type LayoutPreset = (typeof LAYOUT_PRESETS)[number];
export const DEFAULT_LAYOUT: LayoutPreset = 'workbench';

export const LAYOUT_PRESET_LABELS: Record<LayoutPreset, string> = {
  workbench: 'Workbench',
  focus: 'Focus',
  'control-center': 'Control Center',
};

/** Round 34 Q359: Signature is the settled default layout template. */
export const LAYOUT_TEMPLATES = ['signature'] as const;
export type LayoutTemplate = (typeof LAYOUT_TEMPLATES)[number];
export const DEFAULT_TEMPLATE: LayoutTemplate = 'signature';

export const LAYOUT_TEMPLATE_LABELS: Record<LayoutTemplate, string> = {
  signature: 'Signature',
};

/** Round 34 Q356: users choose visible elements under Settings -> Layout. */
export const LAYOUT_VISIBLE_ELEMENTS = ['projectList', 'inspector', 'activity'] as const;
export type LayoutVisibleElement = (typeof LAYOUT_VISIBLE_ELEMENTS)[number];
export type LayoutVisibleElements = Record<LayoutVisibleElement, boolean>;

export const LAYOUT_VISIBLE_ELEMENT_LABELS: Record<LayoutVisibleElement, string> = {
  projectList: 'Project list',
  inspector: 'Inspector',
  activity: 'Activity',
};

export type PanelSide = 'left' | 'right';

export const PANEL_BOUNDS: Record<PanelSide, { min: number; max: number; default: number }> = {
  left: { min: 200, max: 420, default: 264 },
  right: { min: 300, max: 560, default: 388 },
};

export const PANEL_KEYBOARD_STEP = 16;

export interface PanelState {
  leftWidth: number;
  rightWidth: number;
  leftCollapsed: boolean;
  rightCollapsed: boolean;
}

export type AppearanceSetting = Appearance | 'system';

export interface ShellLayoutState {
  version: 1;
  template: LayoutTemplate;
  preset: LayoutPreset;
  panels: PanelState;
  visible: LayoutVisibleElements;
  family: PaletteFamily;
  appearance: AppearanceSetting;
  motion: MotionCatalogue;
  simulateReducedMotion: boolean;
  customAccent: string | null;
  shortcuts: ShortcutMap;
}

export const LAYOUT_STORAGE_KEY = 'impkeeper.shell.layout.v1';
export const LAYOUT_STATE_INVALID = 'interface_layout_state';

export function defaultLayoutState(): ShellLayoutState {
  return {
    version: 1,
    template: DEFAULT_TEMPLATE,
    preset: DEFAULT_LAYOUT,
    panels: {
      leftWidth: PANEL_BOUNDS.left.default,
      rightWidth: PANEL_BOUNDS.right.default,
      leftCollapsed: false,
      rightCollapsed: false,
    },
    visible: {
      projectList: true,
      inspector: true,
      activity: true,
    },
    family: DEFAULT_FAMILY,
    appearance: 'dark',
    motion: 'expressive',
    simulateReducedMotion: false,
    customAccent: null,
    shortcuts: { ...DEFAULT_SHORTCUTS },
  };
}

export function clampPanelWidth(side: PanelSide, width: number): number {
  const bounds = PANEL_BOUNDS[side];
  if (!Number.isFinite(width)) {
    return bounds.default;
  }
  return Math.min(bounds.max, Math.max(bounds.min, Math.round(width)));
}

export function resizePanel(
  state: ShellLayoutState,
  side: PanelSide,
  width: number,
): ShellLayoutState {
  const clamped = clampPanelWidth(side, width);
  const panels: PanelState =
    side === 'left'
      ? { ...state.panels, leftWidth: clamped }
      : { ...state.panels, rightWidth: clamped };
  return { ...state, panels };
}

export function resizePanelByKey(
  state: ShellLayoutState,
  side: PanelSide,
  key: string,
): ShellLayoutState {
  const keyMap: Record<PanelSide, keyof PanelState> = {
    left: 'leftWidth',
    right: 'rightWidth',
  };
  const current = state.panels[keyMap[side]] as number;
  const bounds = PANEL_BOUNDS[side];
  if (key === 'ArrowRight') {
    return resizePanel(state, side, current + PANEL_KEYBOARD_STEP);
  }
  if (key === 'ArrowLeft') {
    return resizePanel(state, side, current - PANEL_KEYBOARD_STEP);
  }
  if (key === 'Home') {
    return resizePanel(state, side, bounds.min);
  }
  if (key === 'End') {
    return resizePanel(state, side, bounds.max);
  }
  return state;
}

export function setPanelCollapsed(
  state: ShellLayoutState,
  side: PanelSide,
  collapsed: boolean,
): ShellLayoutState {
  const panels =
    side === 'left'
      ? { ...state.panels, leftCollapsed: collapsed }
      : { ...state.panels, rightCollapsed: collapsed };
  return { ...state, panels };
}

export function togglePanel(state: ShellLayoutState, side: PanelSide): ShellLayoutState {
  return side === 'left'
    ? setPanelCollapsed(state, 'left', !state.panels.leftCollapsed)
    : setPanelCollapsed(state, 'right', !state.panels.rightCollapsed);
}

/**
 * Switching layout presets changes layout state only. Panels, palette,
 * appearance, motion and shortcuts are preserved, and no scenario or
 * authority input is part of this type or operation.
 */
export function setLayoutPreset(state: ShellLayoutState, preset: LayoutPreset): ShellLayoutState {
  return { ...state, preset };
}

/**
 * Toggling an optional visible element changes presentation only. The stored
 * panel width and collapse flag are preserved and no scenario, approval or
 * authority field is part of this operation.
 */
export function setElementVisible(
  state: ShellLayoutState,
  element: LayoutVisibleElement,
  visible: boolean,
): ShellLayoutState {
  return { ...state, visible: { ...state.visible, [element]: visible } };
}

export function serializeLayoutState(state: ShellLayoutState): string {
  return JSON.stringify(state);
}

export interface LayoutParseResult {
  state: ShellLayoutState;
  error: string | null;
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null && !Array.isArray(value);
}

/**
 * Restores persisted layout state fail-closed. Malformed JSON, an unknown
 * template, an invalid or unknown visible element or any invalid field falls
 * back to the Signature defaults and reports `interface_layout_state`; the
 * caller never receives a partially valid authoritative state. An entry
 * written before `template`/`visible` existed defaults those absent fields to
 * the Signature defaults without an error; explicit invalid values still fail
 * closed.
 */
export function parseLayoutState(raw: string | null): LayoutParseResult {
  const fallback = defaultLayoutState();
  if (raw === null) {
    return { state: fallback, error: null };
  }
  if (typeof raw !== 'string' || raw.length === 0) {
    return { state: fallback, error: LAYOUT_STATE_INVALID };
  }
  let parsed: unknown;
  try {
    parsed = JSON.parse(raw);
  } catch {
    return { state: fallback, error: LAYOUT_STATE_INVALID };
  }
  if (!isRecord(parsed) || parsed.version !== 1) {
    return { state: fallback, error: LAYOUT_STATE_INVALID };
  }
  if (
    parsed.template !== undefined &&
    !LAYOUT_TEMPLATES.includes(parsed.template as LayoutTemplate)
  ) {
    return { state: fallback, error: LAYOUT_STATE_INVALID };
  }
  if (!LAYOUT_PRESETS.includes(parsed.preset as LayoutPreset)) {
    return { state: fallback, error: LAYOUT_STATE_INVALID };
  }
  if (!PALETTE_FAMILIES.includes(parsed.family as PaletteFamily)) {
    return { state: fallback, error: LAYOUT_STATE_INVALID };
  }
  if (![...APPEARANCES, 'system'].includes(parsed.appearance as AppearanceSetting)) {
    return { state: fallback, error: LAYOUT_STATE_INVALID };
  }
  if (!MOTION_CATALOGUES.includes(parsed.motion as MotionCatalogue)) {
    return { state: fallback, error: LAYOUT_STATE_INVALID };
  }
  const panels = parsed.panels;
  if (
    !isRecord(panels) ||
    typeof panels.leftWidth !== 'number' ||
    typeof panels.rightWidth !== 'number' ||
    typeof panels.leftCollapsed !== 'boolean' ||
    typeof panels.rightCollapsed !== 'boolean'
  ) {
    return { state: fallback, error: LAYOUT_STATE_INVALID };
  }
  if (typeof parsed.simulateReducedMotion !== 'boolean') {
    return { state: fallback, error: LAYOUT_STATE_INVALID };
  }
  const visibleRaw = parsed.visible;
  let visible: LayoutVisibleElements;
  if (visibleRaw === undefined) {
    visible = defaultLayoutState().visible;
  } else {
    if (!isRecord(visibleRaw)) {
      return { state: fallback, error: LAYOUT_STATE_INVALID };
    }
    for (const key of Object.keys(visibleRaw)) {
      if (!LAYOUT_VISIBLE_ELEMENTS.includes(key as LayoutVisibleElement)) {
        return { state: fallback, error: LAYOUT_STATE_INVALID };
      }
    }
    for (const element of LAYOUT_VISIBLE_ELEMENTS) {
      if (typeof visibleRaw[element] !== 'boolean') {
        return { state: fallback, error: LAYOUT_STATE_INVALID };
      }
    }
    visible = {
      projectList: visibleRaw.projectList as boolean,
      inspector: visibleRaw.inspector as boolean,
      activity: visibleRaw.activity as boolean,
    };
  }
  let customAccent: string | null = null;
  if (parsed.customAccent !== null) {
    if (typeof parsed.customAccent !== 'string' || !/^#[0-9A-Fa-f]{6}$/.test(parsed.customAccent)) {
      return { state: fallback, error: LAYOUT_STATE_INVALID };
    }
    customAccent = parsed.customAccent.toUpperCase();
  }
  if (!isRecord(parsed.shortcuts)) {
    return { state: fallback, error: LAYOUT_STATE_INVALID };
  }
  for (const action of SHORTCUT_ACTIONS) {
    if (typeof parsed.shortcuts[action] !== 'string') {
      return { state: fallback, error: LAYOUT_STATE_INVALID };
    }
  }
  const shortcuts = validateShortcutMap(
    parsed.shortcuts as Partial<Record<keyof ShortcutMap, string>>,
  );
  if (!shortcuts.ok) {
    return { state: fallback, error: LAYOUT_STATE_INVALID };
  }
  return {
    error: null,
    state: {
      version: 1,
      template:
        parsed.template === undefined ? DEFAULT_TEMPLATE : (parsed.template as LayoutTemplate),
      preset: parsed.preset as LayoutPreset,
      panels: {
        leftWidth: clampPanelWidth('left', panels.leftWidth),
        rightWidth: clampPanelWidth('right', panels.rightWidth),
        leftCollapsed: panels.leftCollapsed,
        rightCollapsed: panels.rightCollapsed,
      },
      visible,
      family: parsed.family as PaletteFamily,
      appearance: parsed.appearance as AppearanceSetting,
      motion: parsed.motion as MotionCatalogue,
      simulateReducedMotion: parsed.simulateReducedMotion,
      customAccent,
      shortcuts: shortcuts.shortcuts,
    },
  };
}
