import { useEffect, useRef, type KeyboardEvent, type PointerEvent, type RefObject } from 'react';
import { PANEL_BOUNDS, PANEL_KEYBOARD_STEP, type PanelSide } from '../layout';

export type ResizerEdge = 'left' | 'right';

export interface ResizerProps {
  side: PanelSide;
  edge: ResizerEdge;
  width: number;
  /** Widest the layout can currently render this panel, when it can be less than the bounds. */
  availableWidth?: number | undefined;
  label: string;
  containerRef: RefObject<HTMLElement | null>;
  onResize: (width: number) => void;
}

/**
 * Pointer-drag and keyboard panel resizer. `edge` names the panel edge the
 * separator sits on so drag direction works for every layout preset.
 * Keyboard: ArrowLeft/ArrowRight step by 16 px, Home/End jump to bounds.
 */
export function Resizer({
  side,
  edge,
  width,
  availableWidth,
  label,
  containerRef,
  onResize,
}: ResizerProps) {
  const bounds = PANEL_BOUNDS[side];
  // Report and step from the rendered width, not a wider stored preference.
  const max = Math.min(bounds.max, availableWidth ?? bounds.max);
  const now = Math.min(width, max);
  const cleanupRef = useRef<(() => void) | null>(null);

  useEffect(() => {
    return () => {
      cleanupRef.current?.();
      cleanupRef.current = null;
    };
  }, []);

  const handlePointerDown = (event: PointerEvent<HTMLDivElement>) => {
    if (event.button !== 0) {
      return;
    }
    cleanupRef.current?.();
    const target = event.currentTarget;
    try {
      target.setPointerCapture?.(event.pointerId);
    } catch {
      // Pointer capture is optional; window listeners still receive moves.
    }

    const handleMove = (moveEvent: globalThis.PointerEvent) => {
      if (!containerRef.current) {
        return;
      }
      const rect = containerRef.current.getBoundingClientRect();
      const next =
        edge === 'right' ? moveEvent.clientX - rect.left : rect.right - moveEvent.clientX;
      onResize(next);
    };
    const stop = () => {
      window.removeEventListener('pointermove', handleMove);
      window.removeEventListener('pointerup', stop);
      window.removeEventListener('pointercancel', stop);
      cleanupRef.current = null;
    };
    cleanupRef.current = stop;
    window.addEventListener('pointermove', handleMove);
    window.addEventListener('pointerup', stop);
    window.addEventListener('pointercancel', stop);
  };

  const handleKeyDown = (event: KeyboardEvent<HTMLDivElement>) => {
    if (!['ArrowLeft', 'ArrowRight', 'Home', 'End'].includes(event.key)) {
      return;
    }
    event.preventDefault();
    if (event.key === 'ArrowLeft') {
      onResize(now - PANEL_KEYBOARD_STEP);
    } else if (event.key === 'ArrowRight') {
      onResize(now + PANEL_KEYBOARD_STEP);
    } else if (event.key === 'Home') {
      onResize(bounds.min);
    } else {
      onResize(bounds.max);
    }
  };

  return (
    <div
      className={`sb-resizer sb-resizer--${edge}-edge`}
      role="separator"
      aria-orientation="vertical"
      aria-label={label}
      aria-valuemin={Math.min(bounds.min, now)}
      aria-valuemax={max}
      aria-valuenow={now}
      tabIndex={0}
      onPointerDown={handlePointerDown}
      onKeyDown={handleKeyDown}
    />
  );
}
