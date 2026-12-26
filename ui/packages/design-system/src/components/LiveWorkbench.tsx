/**
 * Workbench shell layout of the live view: top bar, connection/task pane,
 * task workspace and inspector. Layout state only: collapsed panes stay
 * mounted, so no form, confirmation or stream state depends on it.
 */

import { useEffect, useRef, useState, type CSSProperties, type ReactNode } from 'react';
import {
  defaultLayoutState,
  LAYOUT_STATE_INVALID,
  LAYOUT_STORAGE_KEY,
  parseLayoutState,
  resizePanel,
  serializeLayoutState,
  togglePanel,
  setPanelCollapsed,
  type LayoutParseResult,
  type PanelSide,
  type ShellLayoutState,
} from '../layout';
import type { LiveDraftStorage } from '../live';
import { readWithLegacyTakeover } from '../storage';
import { Resizer } from './Resizer';

export const LIVE_APPROVAL_HEADING_ID = 'live-approval-heading';
export const LIVE_EMERGENCY_HEADING_ID = 'live-emergency-heading';

const PANES: Record<PanelSide, { id: string; name: string; label: string; icon: string }> = {
  left: {
    id: 'live-left-pane',
    name: 'tasks',
    label: 'Connection and tasks',
    icon: 'ph-sidebar-simple',
  },
  right: { id: 'live-right-pane', name: 'inspector', label: 'Inspector', icon: 'ph-sliders' },
};

function readLayout(storage: LiveDraftStorage | null): LayoutParseResult {
  if (storage === null) {
    return parseLayoutState(null);
  }
  try {
    return parseLayoutState(readWithLegacyTakeover(storage, LAYOUT_STORAGE_KEY));
  } catch {
    return { state: defaultLayoutState(), error: LAYOUT_STATE_INVALID };
  }
}

export interface LiveWorkbenchProps {
  storage: LiveDraftStorage | null;
  title: ReactNode;
  /** Status texts of already loaded data; the layout requests nothing. */
  approvalStatus: string;
  approvalsPending: boolean;
  emergencyStatus: string;
  emergencyActive: boolean;
  banner: ReactNode;
  left: ReactNode;
  centre: ReactNode;
  right: ReactNode;
}

export function LiveWorkbench({
  storage,
  title,
  approvalStatus,
  approvalsPending,
  emergencyStatus,
  emergencyActive,
  banner,
  left,
  centre,
  right,
}: LiveWorkbenchProps) {
  const [result, setResult] = useState(() => readLayout(storage));
  const layout = result.state;
  const gridRef = useRef<HTMLDivElement | null>(null);
  const [jump, setJump] = useState<{ headingId: string } | null>(null);

  // Persist on an explicit layout change only: mounting never rewrites the
  // stored value shared with the fixture shell.
  const update = (next: ShellLayoutState) => {
    setResult({ state: next, error: null });
    try {
      storage?.setItem(LAYOUT_STORAGE_KEY, serializeLayoutState(next));
    } catch {
      // Layout stays in memory when device storage refuses the write.
    }
  };

  useEffect(() => {
    if (jump === null) {
      return;
    }
    const heading = document.getElementById(jump.headingId);
    heading?.scrollIntoView?.({ block: 'start' });
    heading?.focus({ preventScroll: true });
  }, [jump]);

  const reveal = (headingId: string) => {
    if (layout.panels.rightCollapsed) {
      update(setPanelCollapsed(layout, 'right', false));
    }
    setJump({ headingId });
  };

  const collapsed = { left: layout.panels.leftCollapsed, right: layout.panels.rightCollapsed };
  const widths = { left: layout.panels.leftWidth, right: layout.panels.rightWidth };

  const toggle = (side: PanelSide) => (
    <button
      type="button"
      className="sb-live-button"
      aria-controls={PANES[side].id}
      aria-expanded={!collapsed[side]}
      aria-label={`Toggle ${PANES[side].name} panel`}
      title={`Toggle ${PANES[side].name} panel`}
      onClick={() => update(togglePanel(layout, side))}
    >
      <span className={`ph ${PANES[side].icon}`} aria-hidden="true" />
    </button>
  );

  const pane = (side: PanelSide, children: ReactNode) => (
    <div
      id={PANES[side].id}
      className={`sb-live-pane sb-live-pane--${side}`}
      role="group"
      aria-label={PANES[side].label}
      hidden={collapsed[side]}
    >
      <div className="sb-live-pane-scroll">{children}</div>
      <Resizer
        side={side}
        edge={side === 'left' ? 'right' : 'left'}
        width={widths[side]}
        label={`Resize ${PANES[side].name} panel`}
        containerRef={gridRef}
        onResize={(width) => update(resizePanel(layout, side, width))}
      />
    </div>
  );

  return (
    <>
      <header className="sb-live-topbar">
        {toggle('left')}
        {title}
        <div className="sb-live-topbar-end">
          <button
            type="button"
            className={`sb-live-button${approvalsPending ? ' sb-live-button--attention' : ''}`}
            data-testid="live-goto-approvals"
            onClick={() => reveal(LIVE_APPROVAL_HEADING_ID)}
          >
            <span className="ph ph-check-square" aria-hidden="true" />
            {approvalStatus}
          </button>
          <button
            type="button"
            className={`sb-live-button${emergencyActive ? ' sb-live-button--danger' : ''}`}
            data-testid="live-goto-emergency"
            onClick={() => reveal(LIVE_EMERGENCY_HEADING_ID)}
          >
            <span className="ph ph-warning-octagon" aria-hidden="true" />
            {emergencyStatus}
          </button>
          {toggle('right')}
        </div>
      </header>
      {result.error !== null ? (
        <div className="sb-live-banner" role="alert" data-testid="live-layout-error">
          <span className="ph ph-warning-circle" aria-hidden="true" />
          <span>Stored layout state was invalid and reset to defaults ({result.error}).</span>
        </div>
      ) : null}
      {banner}
      <div
        className="sb-live-main"
        data-testid="live-main"
        ref={gridRef}
        style={
          {
            '--live-left-track': collapsed.left ? '0px' : `${widths.left}px`,
            '--live-right-track': collapsed.right ? '0px' : `${widths.right}px`,
          } as CSSProperties
        }
      >
        {pane('left', left)}
        <div className="sb-live-centre" role="group" aria-label="Task workspace">
          {centre}
        </div>
        {pane('right', right)}
      </div>
    </>
  );
}
