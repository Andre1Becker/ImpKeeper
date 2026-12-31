/**
 * Configurable keyboard shortcut scheme (Round 9 Q160).
 *
 * Defaults: Ctrl+K command palette, Ctrl+B side panel, Ctrl+I inspector,
 * Ctrl+Shift+F search, Ctrl+Shift+L reset layout. Esc is fixed to transient
 * dismissal and is never remappable or bound to a task action.
 */

export const SHORTCUT_ACTIONS = [
  'palette',
  'toggleSidebar',
  'toggleInspector',
  'search',
  'resetLayout',
] as const;
export type ShortcutAction = (typeof SHORTCUT_ACTIONS)[number];

export type ShortcutMap = Record<ShortcutAction, string>;

export const DEFAULT_SHORTCUTS: ShortcutMap = {
  palette: 'Ctrl+K',
  toggleSidebar: 'Ctrl+B',
  toggleInspector: 'Ctrl+I',
  search: 'Ctrl+Shift+F',
  resetLayout: 'Ctrl+Shift+L',
};

export const SHORTCUT_ACTION_LABELS: Record<ShortcutAction, string> = {
  palette: 'Open command palette',
  toggleSidebar: 'Collapse or expand projects panel',
  toggleInspector: 'Collapse or expand inspector panel',
  search: 'Focus project search',
  resetLayout: 'Restore layout defaults',
};

export const SHORTCUT_INVALID = 'interface_shortcut_invalid';
export const SHORTCUT_CONFLICT = 'interface_shortcut_conflict';

/** Canonicalises "ctrl+shift+f" to "Ctrl+Shift+F"; returns null if invalid. */
export function normalizeShortcut(spec: string): string | null {
  if (typeof spec !== 'string') {
    return null;
  }
  const rawParts = spec.split('+');
  if (rawParts.some((part) => part.trim().length === 0)) {
    return null;
  }
  const parts = rawParts.map((part) => part.trim());
  if (parts.length < 2) {
    return null;
  }
  const key = parts[parts.length - 1];
  if (!key || !/^[A-Za-z0-9]$/.test(key)) {
    return null;
  }
  const modifiers = new Set<string>();
  for (const raw of parts.slice(0, -1)) {
    const modifier = raw.toLowerCase();
    let canonical: string;
    if (modifier === 'ctrl' || modifier === 'control') {
      canonical = 'Ctrl';
    } else if (modifier === 'shift') {
      canonical = 'Shift';
    } else if (modifier === 'alt' || modifier === 'option') {
      canonical = 'Alt';
    } else if (modifier === 'meta' || modifier === 'cmd' || modifier === 'command') {
      canonical = 'Meta';
    } else {
      return null;
    }
    if (modifiers.has(canonical)) {
      return null;
    }
    modifiers.add(canonical);
  }
  if (modifiers.size === 0) {
    return null;
  }
  const ordered = ['Ctrl', 'Alt', 'Shift', 'Meta'].filter((modifier) => modifiers.has(modifier));
  return `${ordered.join('+')}+${key.toUpperCase()}`;
}

export interface ShortcutValidation {
  ok: boolean;
  shortcuts: ShortcutMap;
  errors: string[];
}

export function validateShortcutMap(
  candidate: Partial<Record<ShortcutAction, string>>,
): ShortcutValidation {
  const shortcuts: ShortcutMap = { ...DEFAULT_SHORTCUTS };
  const errors: string[] = [];
  const seen = new Map<string, ShortcutAction>();
  for (const action of SHORTCUT_ACTIONS) {
    const provided = Object.prototype.hasOwnProperty.call(candidate, action)
      ? candidate[action]
      : undefined;
    const raw = provided === undefined ? DEFAULT_SHORTCUTS[action] : provided;
    const normalized = typeof raw === 'string' ? normalizeShortcut(raw) : null;
    if (!normalized) {
      errors.push(SHORTCUT_INVALID);
      continue;
    }
    const existing = seen.get(normalized);
    if (existing) {
      errors.push(SHORTCUT_CONFLICT);
      continue;
    }
    seen.set(normalized, action);
    shortcuts[action] = normalized;
  }
  return { ok: errors.length === 0, shortcuts, errors };
}

export interface KeyboardLike {
  key: string;
  ctrlKey: boolean;
  metaKey: boolean;
  shiftKey: boolean;
  altKey: boolean;
}

export function shortcutFromEvent(event: KeyboardLike): string | null {
  if (event.key.length === 1 && /^[A-Za-z0-9]$/.test(event.key)) {
    const ordered: string[] = [];
    if (event.ctrlKey) {
      ordered.push('Ctrl');
    }
    if (event.altKey) {
      ordered.push('Alt');
    }
    if (event.shiftKey) {
      ordered.push('Shift');
    }
    if (event.metaKey) {
      ordered.push('Meta');
    }
    if (ordered.length === 0) {
      return null;
    }
    return `${ordered.join('+')}+${event.key.toUpperCase()}`;
  }
  return null;
}

/**
 * Returns the matched action, `dismiss` for the fixed Esc binding, or null.
 * Esc never maps to a task control.
 */
export function matchShortcut(
  event: KeyboardLike,
  shortcuts: ShortcutMap,
): ShortcutAction | 'dismiss' | null {
  if (event.key === 'Escape' && !event.ctrlKey && !event.metaKey && !event.altKey) {
    return 'dismiss';
  }
  const pressed = shortcutFromEvent(event);
  if (!pressed) {
    return null;
  }
  for (const action of SHORTCUT_ACTIONS) {
    if (normalizeShortcut(shortcuts[action]) === pressed) {
      return action;
    }
  }
  return null;
}
