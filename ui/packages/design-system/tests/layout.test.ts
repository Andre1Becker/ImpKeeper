import { describe, expect, it } from 'vitest';
import {
  DEFAULT_SHORTCUTS,
  LAYOUT_STATE_INVALID,
  LAYOUT_STORAGE_KEY,
  PANEL_BOUNDS,
  PANEL_KEYBOARD_STEP,
  SHORTCUT_CONFLICT,
  SHORTCUT_INVALID,
  clampPanelWidth,
  defaultLayoutState,
  matchShortcut,
  normalizeShortcut,
  parseLayoutState,
  resizePanel,
  resizePanelByKey,
  serializeLayoutState,
  setLayoutPreset,
  shortcutFromEvent,
  togglePanel,
  validateShortcutMap,
} from '../src/index';

describe('layout state', () => {
  it('starts on Workbench with Relay dark and documented panel bounds', () => {
    const state = defaultLayoutState();
    expect(state.version).toBe(1);
    expect(state.preset).toBe('workbench');
    expect(state.family).toBe('relay');
    expect(state.appearance).toBe('dark');
    expect(state.motion).toBe('expressive');
    expect(state.customAccent).toBeNull();
    expect(state.panels).toEqual({
      leftWidth: PANEL_BOUNDS.left.default,
      rightWidth: PANEL_BOUNDS.right.default,
      leftCollapsed: false,
      rightCollapsed: false,
    });
    expect(LAYOUT_STORAGE_KEY).toBe('synapbench.shell.layout.v1');
  });

  it('clamps panel widths and applies keyboard resize steps within bounds', () => {
    expect(clampPanelWidth('left', 10)).toBe(200);
    expect(clampPanelWidth('left', 9999)).toBe(420);
    expect(clampPanelWidth('right', Number.NaN)).toBe(PANEL_BOUNDS.right.default);
    let state = resizePanel(defaultLayoutState(), 'left', 300);
    expect(state.panels.leftWidth).toBe(300);
    state = resizePanelByKey(state, 'left', 'ArrowRight');
    expect(state.panels.leftWidth).toBe(300 + PANEL_KEYBOARD_STEP);
    state = resizePanelByKey(state, 'left', 'ArrowLeft');
    expect(state.panels.leftWidth).toBe(300);
    expect(resizePanelByKey(state, 'left', 'Home').panels.leftWidth).toBe(PANEL_BOUNDS.left.min);
    expect(resizePanelByKey(state, 'left', 'End').panels.leftWidth).toBe(PANEL_BOUNDS.left.max);
    expect(resizePanelByKey(state, 'left', 'a')).toBe(state);
    expect(resizePanelByKey(state, 'right', 'ArrowRight').panels.rightWidth).toBe(
      PANEL_BOUNDS.right.default + PANEL_KEYBOARD_STEP,
    );
    const toggled = togglePanel(togglePanel(state, 'left'), 'left');
    expect(toggled.panels.leftCollapsed).toBe(false);
    expect(togglePanel(state, 'right').panels.rightCollapsed).toBe(true);
  });

  it('switches layout presets as a permission-neutral layout-only operation', () => {
    const state = resizePanel(togglePanel(defaultLayoutState(), 'right'), 'left', 333);
    const focus = setLayoutPreset(state, 'focus');
    expect(focus.preset).toBe('focus');
    expect(focus.panels).toEqual(state.panels);
    expect(focus.family).toBe(state.family);
    expect(focus.appearance).toBe(state.appearance);
    expect(focus.motion).toBe(state.motion);
    expect(focus.shortcuts).toEqual(state.shortcuts);
    expect(state.preset).toBe('workbench');
    const control = setLayoutPreset(focus, 'control-center');
    expect(control.panels).toEqual(state.panels);
  });

  it('serializes and restores layout state deterministically', () => {
    const state = { ...defaultLayoutState(), preset: 'focus' as const, customAccent: '#a7c7ff' };
    expect(state.customAccent).toBe('#a7c7ff');
    const serialized = serializeLayoutState({
      ...state,
      customAccent: '#A7C7FF',
    });
    const parsed = parseLayoutState(serialized);
    expect(parsed.error).toBeNull();
    expect(parsed.state.preset).toBe('focus');
    expect(parsed.state.customAccent).toBe('#A7C7FF');
    expect(serializeLayoutState(parsed.state)).toBe(
      serializeLayoutState({ ...state, customAccent: '#A7C7FF' }),
    );
    expect(parseLayoutState(null).state).toEqual(defaultLayoutState());
  });

  it('fails closed with interface_layout_state on malformed stored state', () => {
    const valid = defaultLayoutState();
    const cases: string[] = [
      '',
      'not-json',
      JSON.stringify({ ...valid, shortcuts: null }),
      JSON.stringify({ ...valid, shortcuts: [] }),
      JSON.stringify({ ...valid, shortcuts: 'Ctrl+K' }),
      JSON.stringify({ ...valid, shortcuts: { ...valid.shortcuts, palette: 123 } }),
      JSON.stringify({ ...valid, shortcuts: { palette: valid.shortcuts.palette } }),
      JSON.stringify({ ...valid, version: 2 }),
      JSON.stringify({ ...valid, preset: 'grid' }),
      JSON.stringify({ ...valid, family: 'ember' }),
      JSON.stringify({ ...valid, appearance: 'sepia' }),
      JSON.stringify({ ...valid, motion: 'hyper' }),
      JSON.stringify({ ...valid, panels: { ...valid.panels, leftWidth: 'wide' } }),
      JSON.stringify({ ...valid, customAccent: 'blue' }),
      JSON.stringify({ ...valid, shortcuts: { ...valid.shortcuts, palette: 'K' } }),
      JSON.stringify({ ...valid, shortcuts: { ...valid.shortcuts, search: 'Ctrl+B' } }),
    ];
    for (const raw of cases) {
      const parsed = parseLayoutState(raw);
      expect(parsed.error, raw).toBe(LAYOUT_STATE_INVALID);
      expect(parsed.state).toEqual(defaultLayoutState());
    }
    const clamped = parseLayoutState(
      JSON.stringify({ ...valid, panels: { ...valid.panels, leftWidth: 9999 } }),
    );
    expect(clamped.error).toBeNull();
    expect(clamped.state.panels.leftWidth).toBe(PANEL_BOUNDS.left.max);
  });
});

describe('shortcuts', () => {
  it('provides the Q160 defaults and normalizes specs', () => {
    expect(DEFAULT_SHORTCUTS).toEqual({
      palette: 'Ctrl+K',
      toggleSidebar: 'Ctrl+B',
      toggleInspector: 'Ctrl+I',
      search: 'Ctrl+Shift+F',
      resetLayout: 'Ctrl+Shift+L',
    });
    expect(normalizeShortcut('ctrl+shift+f')).toBe('Ctrl+Shift+F');
    expect(normalizeShortcut('Cmd+k')).toBe('Meta+K');
    expect(normalizeShortcut('shift+ctrl+k')).toBe('Ctrl+Shift+K');
    expect(normalizeShortcut('K')).toBeNull();
    expect(normalizeShortcut('Ctrl+')).toBeNull();
    expect(normalizeShortcut('Ctrl+F1')).toBeNull();
    expect(normalizeShortcut('Ctrl+Shift')).toBeNull();
    expect(normalizeShortcut('Ctrl+Ctrl+K')).toBeNull();
    expect(normalizeShortcut('Ctrl++K')).toBeNull();
    expect(normalizeShortcut('Ctrl+Shift+Shift+F')).toBeNull();
  });

  it('rejects invalid and conflicting shortcut maps with fixed labels', () => {
    expect(validateShortcutMap({}).ok).toBe(true);
    expect(validateShortcutMap({ palette: 'K' }).errors).toContain(SHORTCUT_INVALID);
    expect(validateShortcutMap({ palette: 123 as unknown as string }).errors).toContain(
      SHORTCUT_INVALID,
    );
    expect(validateShortcutMap({ palette: null as unknown as string }).errors).toContain(
      SHORTCUT_INVALID,
    );
    expect(validateShortcutMap({ toggleInspector: 'Ctrl+B' }).errors).toContain(SHORTCUT_CONFLICT);
    expect(
      validateShortcutMap({ palette: 'ctrl+p', toggleSidebar: 'Ctrl+B' }).shortcuts.palette,
    ).toBe('Ctrl+P');
  });

  it('matches events, supports remapping and keeps Esc as dismiss only', () => {
    const shortcuts = DEFAULT_SHORTCUTS;
    expect(
      matchShortcut(
        { key: 'k', ctrlKey: true, metaKey: false, shiftKey: false, altKey: false },
        shortcuts,
      ),
    ).toBe('palette');
    expect(
      matchShortcut(
        { key: 'b', ctrlKey: true, metaKey: false, shiftKey: false, altKey: false },
        shortcuts,
      ),
    ).toBe('toggleSidebar');
    expect(
      matchShortcut(
        { key: 'f', ctrlKey: true, metaKey: false, shiftKey: true, altKey: false },
        shortcuts,
      ),
    ).toBe('search');
    expect(
      matchShortcut(
        { key: 'Escape', ctrlKey: false, metaKey: false, shiftKey: false, altKey: false },
        shortcuts,
      ),
    ).toBe('dismiss');
    const remapped = validateShortcutMap({ palette: 'Ctrl+P' }).shortcuts;
    expect(
      matchShortcut(
        { key: 'k', ctrlKey: true, metaKey: false, shiftKey: false, altKey: false },
        remapped,
      ),
    ).toBeNull();
    expect(
      matchShortcut(
        { key: 'p', ctrlKey: true, metaKey: false, shiftKey: false, altKey: false },
        remapped,
      ),
    ).toBe('palette');
    expect(
      shortcutFromEvent({
        key: 'x',
        ctrlKey: false,
        metaKey: false,
        shiftKey: false,
        altKey: false,
      }),
    ).toBeNull();
    expect(
      shortcutFromEvent({
        key: 'k',
        ctrlKey: false,
        metaKey: true,
        shiftKey: false,
        altKey: false,
      }),
    ).toBe('Meta+K');
    expect(
      matchShortcut(
        { key: 'k', ctrlKey: false, metaKey: true, shiftKey: false, altKey: false },
        shortcuts,
      ),
    ).toBeNull();
    const metaMap = validateShortcutMap({ palette: 'Meta+K' }).shortcuts;
    expect(
      matchShortcut(
        { key: 'k', ctrlKey: false, metaKey: true, shiftKey: false, altKey: false },
        metaMap,
      ),
    ).toBe('palette');
    expect(
      matchShortcut(
        { key: 'k', ctrlKey: true, metaKey: false, shiftKey: false, altKey: false },
        metaMap,
      ),
    ).toBeNull();
  });
});
