import { useEffect, useRef, useState, type KeyboardEvent as ReactKeyboardEvent } from 'react';
import { checkCustomAccent } from '../contrast';
import {
  LAYOUT_TEMPLATE_LABELS,
  LAYOUT_VISIBLE_ELEMENTS,
  LAYOUT_VISIBLE_ELEMENT_LABELS,
  PANEL_BOUNDS,
  setElementVisible,
  type AppearanceSetting,
  type ShellLayoutState,
} from '../layout';
import type { MotionResolution } from '../motion';
import {
  DEFAULT_SHORTCUTS,
  SHORTCUT_ACTION_LABELS,
  SHORTCUT_ACTIONS,
  validateShortcutMap,
  type ShortcutAction,
  type ShortcutMap,
} from '../shortcuts';
import {
  APPEARANCES,
  MOTION_CATALOGUES,
  PALETTE_FAMILIES,
  type Appearance,
  type PaletteFamily,
} from '../tokens';
import { trapTabKey } from './dialogFocus';

export const FAMILY_LABELS: Record<PaletteFamily, string> = {
  relay: 'Relay',
  ion: 'Ion',
  pulsar: 'Pulsar',
  phosphor: 'Phosphor',
};

export const APPEARANCE_LABELS: Record<Appearance | 'system', string> = {
  dark: 'Dark',
  light: 'Light',
  system: 'System',
};

const SETTINGS_SECTIONS = [
  { id: 'appearance', label: 'Appearance', icon: 'ph-palette' },
  { id: 'motion', label: 'Motion', icon: 'ph-wind' },
  { id: 'layout', label: 'Layout', icon: 'ph-layout' },
  { id: 'shortcuts', label: 'Shortcuts', icon: 'ph-keyboard' },
] as const;
type SettingsSectionId = (typeof SETTINGS_SECTIONS)[number]['id'];

export interface SettingsDialogProps {
  layout: ShellLayoutState;
  motion: MotionResolution;
  /** Theme tokens without the custom accent; the accent check runs against them. */
  baseTokens: Parameters<typeof checkCustomAccent>[0];
  onChange: (next: ShellLayoutState) => void;
  onResetLayout: () => void;
  onClose: () => void;
}

/** Modal settings window with all shell preferences grouped by topic. */
export function SettingsDialog({
  layout,
  motion,
  baseTokens,
  onChange,
  onResetLayout,
  onClose,
}: SettingsDialogProps) {
  const [section, setSection] = useState<SettingsSectionId>('appearance');
  const [accentInput, setAccentInput] = useState<string>(() => layout.customAccent ?? '#78B5FF');
  const [shortcutDrafts, setShortcutDrafts] = useState<ShortcutMap>(() => layout.shortcuts);
  const [shortcutMessage, setShortcutMessage] = useState<string | null>(null);
  const dialogRef = useRef<HTMLDivElement | null>(null);

  useEffect(() => {
    dialogRef.current?.focus();
  }, []);

  useEffect(() => {
    setShortcutDrafts(layout.shortcuts);
  }, [layout.shortcuts]);

  const accentCheck = checkCustomAccent(baseTokens, accentInput);
  const minimumSurfaceRatio = accentCheck.ok
    ? Math.min(
        accentCheck.ratios.accent_on_bg ?? 0,
        accentCheck.ratios.accent_on_panel ?? 0,
        accentCheck.ratios.accent_on_panel2 ?? 0,
        accentCheck.ratios.accent_on_raised ?? 0,
      )
    : null;

  const commitShortcut = (action: ShortcutAction) => {
    const candidate: ShortcutMap = { ...layout.shortcuts, [action]: shortcutDrafts[action] };
    const validation = validateShortcutMap(candidate);
    if (!validation.ok) {
      setShortcutMessage(validation.errors[0] ?? 'interface_shortcut_invalid');
      setShortcutDrafts(layout.shortcuts);
      return;
    }
    setShortcutMessage(null);
    onChange({ ...layout, shortcuts: validation.shortcuts });
  };

  return (
    <div className="sb-palette-backdrop" onMouseDown={onClose}>
      <div
        className="sb-review-dialog sb-settings"
        role="dialog"
        aria-modal="true"
        aria-labelledby="settings-title"
        data-testid="settings-dialog"
        ref={dialogRef}
        tabIndex={-1}
        onMouseDown={(event) => event.stopPropagation()}
        onKeyDown={(event) => {
          if (event.key === 'Escape') {
            event.preventDefault();
            event.stopPropagation();
            onClose();
            return;
          }
          trapTabKey(event, dialogRef.current);
        }}
      >
        <div className="sb-settings-head">
          <h2 id="settings-title">Settings</h2>
          <button
            type="button"
            className="sb-icon-btn"
            data-testid="settings-close"
            aria-label="Close settings"
            title="Close settings (Esc)"
            onClick={onClose}
          >
            <span className="ph ph-x" aria-hidden="true" />
          </button>
        </div>
        <div className="sb-settings-body">
          <nav className="sb-settings-nav" aria-label="Settings topics">
            {SETTINGS_SECTIONS.map((entry) => (
              <button
                key={entry.id}
                type="button"
                data-testid={`settings-tab-${entry.id}`}
                aria-current={section === entry.id ? 'page' : undefined}
                onClick={() => setSection(entry.id)}
              >
                <span className={`ph ${entry.icon}`} aria-hidden="true" />
                {entry.label}
              </button>
            ))}
          </nav>

          {/* Keyed so a topic switch starts at the top of the scroll area. */}
          <div key={section} className="sb-settings-pane">
            {section === 'appearance' ? (
              <>
                <section aria-label="Palette and appearance">
                  <h3>Theme</h3>
                  <span className="sb-field-label">Palette family</span>
                  <div className="sb-palette-switch" role="group" aria-label="Palette">
                    {PALETTE_FAMILIES.map((family) => (
                      <button
                        key={family}
                        type="button"
                        className="sb-pal-btn"
                        data-testid={`family-${family}`}
                        aria-pressed={layout.family === family}
                        aria-label={`Use ${FAMILY_LABELS[family]} palette`}
                        onClick={() => onChange({ ...layout, family })}
                      >
                        <span className={`sb-swatch sb-swatch-${family}`} aria-hidden="true" />
                        <span>{FAMILY_LABELS[family]}</span>
                      </button>
                    ))}
                  </div>
                  <span className="sb-field-label">Mode</span>
                  <div className="sb-seg" role="group" aria-label="Appearance">
                    {([...APPEARANCES, 'system'] as const).map((appearance) => (
                      <button
                        key={appearance}
                        type="button"
                        data-testid={`appearance-${appearance}`}
                        aria-pressed={layout.appearance === appearance}
                        onClick={() =>
                          onChange({ ...layout, appearance: appearance as AppearanceSetting })
                        }
                      >
                        {APPEARANCE_LABELS[appearance]}
                      </button>
                    ))}
                  </div>
                </section>
                <section aria-label="Custom interactive accent">
                  <h3>Custom interactive accent</h3>
                  <label className="sb-field-label" htmlFor="custom-accent">
                    Hex colour
                  </label>
                  <div className="sb-accent-row">
                    <input
                      id="custom-accent"
                      className="sb-input"
                      data-testid="accent-input"
                      type="text"
                      value={accentInput}
                      placeholder="#78B5FF"
                      maxLength={7}
                      onChange={(event) => setAccentInput(event.target.value)}
                    />
                    <span
                      className="sb-accent-preview"
                      data-testid="accent-preview"
                      aria-hidden="true"
                      style={{
                        backgroundColor: accentCheck.ok
                          ? (accentCheck.accent ?? undefined)
                          : 'transparent',
                      }}
                    />
                  </div>
                  <p className="sb-muted-note" data-testid="accent-message">
                    {accentCheck.ok
                      ? `AA check passed · min surface contrast ${minimumSurfaceRatio?.toFixed(2)}:1`
                      : `Refused: ${accentCheck.failures.join(', ')}`}
                  </p>
                  <div className="sb-button-row">
                    <button
                      type="button"
                      className="sb-primary-btn"
                      data-testid="accent-apply"
                      disabled={!accentCheck.ok}
                      onClick={() =>
                        onChange({ ...layout, customAccent: accentCheck.accent ?? null })
                      }
                    >
                      Apply accent
                    </button>
                    <button
                      type="button"
                      className="sb-ghost-btn"
                      data-testid="accent-clear"
                      onClick={() => {
                        setAccentInput(baseTokens.accent);
                        onChange({ ...layout, customAccent: null });
                      }}
                    >
                      Clear
                    </button>
                  </div>
                  <p className="sb-muted-note">
                    Only the interactive colour changes; live colours stay unchanged.
                  </p>
                </section>
              </>
            ) : null}

            {section === 'motion' ? (
              <section aria-label="Motion">
                <h3>Motion</h3>
                <span className="sb-field-label">Catalogue</span>
                <div className="sb-seg" role="group" aria-label="Motion catalogue">
                  {MOTION_CATALOGUES.map((catalogue) => (
                    <button
                      key={catalogue}
                      type="button"
                      data-testid={`motion-${catalogue}`}
                      aria-pressed={layout.motion === catalogue}
                      onClick={() => onChange({ ...layout, motion: catalogue })}
                    >
                      {catalogue === 'expressive' ? 'Expressive (B)' : 'Calm (A)'}
                    </button>
                  ))}
                </div>
                <label className="sb-check">
                  <input
                    type="checkbox"
                    data-testid="reduce-motion-sim"
                    checked={layout.simulateReducedMotion}
                    onChange={(event) =>
                      onChange({ ...layout, simulateReducedMotion: event.target.checked })
                    }
                  />
                  Simulate reduced motion
                </label>
                <p className="sb-muted-note" data-testid="motion-state">
                  {motion.reducedMotion
                    ? 'Reduced motion active: non-essential motion disabled.'
                    : motion.catalogue === 'expressive'
                      ? 'Catalogue B: spring transitions.'
                      : 'Catalogue A: calm timing, no springs.'}
                </p>
              </section>
            ) : null}

            {section === 'layout' ? (
              <>
                <section aria-label="Layout template and visible elements">
                  <h3>Layout</h3>
                  <p className="sb-muted-note" data-testid="layout-template">
                    Template: {LAYOUT_TEMPLATE_LABELS[layout.template]} · saved on this device
                    (profile-local)
                  </p>
                  <span className="sb-field-label">Visible elements</span>
                  <div className="sb-visible-elements" role="group" aria-label="Visible elements">
                    {LAYOUT_VISIBLE_ELEMENTS.map((element) => (
                      <label key={element} className="sb-check">
                        <input
                          type="checkbox"
                          data-testid={`layout-visible-${element}`}
                          checked={layout.visible[element]}
                          onChange={(event) =>
                            onChange(setElementVisible(layout, element, event.target.checked))
                          }
                        />
                        {LAYOUT_VISIBLE_ELEMENT_LABELS[element]}
                      </label>
                    ))}
                  </div>
                  <p className="sb-muted-note" data-testid="layout-safety-note">
                    Project identity, run state, pending approvals and emergency stop stay available
                    regardless of visible elements.
                  </p>
                </section>
                <section aria-label="Panel sizes">
                  <h3>Panel sizes</h3>
                  <p className="sb-muted-note" data-testid="panel-sizes">
                    Projects {layout.panels.leftWidth}px ({PANEL_BOUNDS.left.min}–
                    {PANEL_BOUNDS.left.max}){' · '}Inspector {layout.panels.rightWidth}px (
                    {PANEL_BOUNDS.right.min}–{PANEL_BOUNDS.right.max})
                  </p>
                  <p className="sb-muted-note">
                    Drag the panel edges to resize. Restore layout defaults restores the Signature
                    default layout state, including appearance, motion and shortcuts.
                  </p>
                  <div className="sb-button-row">
                    <button
                      type="button"
                      className="sb-ghost-btn"
                      data-testid="settings-reset-layout"
                      onClick={onResetLayout}
                    >
                      Restore layout defaults
                    </button>
                  </div>
                </section>
              </>
            ) : null}

            {section === 'shortcuts' ? (
              <section aria-label="Shortcuts">
                <h3>Shortcuts</h3>
                {SHORTCUT_ACTIONS.map((action) => (
                  <label key={action} className="sb-shortcut-row">
                    <span className="sb-field-label">{SHORTCUT_ACTION_LABELS[action]}</span>
                    <input
                      className="sb-input"
                      data-testid={`shortcut-input-${action}`}
                      type="text"
                      value={shortcutDrafts[action]}
                      onChange={(event) =>
                        setShortcutDrafts({ ...shortcutDrafts, [action]: event.target.value })
                      }
                      onBlur={() => commitShortcut(action)}
                      onKeyDown={(event: ReactKeyboardEvent<HTMLInputElement>) => {
                        if (event.key === 'Enter') {
                          event.preventDefault();
                          commitShortcut(action);
                          event.currentTarget.blur();
                        }
                      }}
                    />
                  </label>
                ))}
                {shortcutMessage ? (
                  <p className="sb-error-note" role="alert" data-testid="shortcut-message">
                    Shortcut refused: {shortcutMessage}
                  </p>
                ) : null}
                <div className="sb-button-row">
                  <button
                    type="button"
                    className="sb-ghost-btn"
                    onClick={() => {
                      setShortcutMessage(null);
                      onChange({ ...layout, shortcuts: { ...DEFAULT_SHORTCUTS } });
                    }}
                  >
                    Restore default shortcuts
                  </button>
                </div>
                <p className="sb-muted-note">
                  Esc always dismisses transient UI; it never cancels a task.
                </p>
              </section>
            ) : null}
          </div>
        </div>
      </div>
    </div>
  );
}
