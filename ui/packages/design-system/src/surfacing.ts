/**
 * Bounded contextual surfacing (Round 28 Q324-Q325, revised by Round 34
 * Q356/Q359). Pure, presentation-only helpers: an element appears only while
 * its backing read-model state exists and its home (inspector) is not
 * visible; it never reflows the reading area, never takes focus and never
 * opens the inspector. While the home inspector is visible nothing is shown
 * and any held item is dropped at once (no duplicate view). When the backing
 * state ends while the inspector stays hidden, items stay for a short
 * hysteresis delay.
 */

/** Short delay after a backing state ends before the surfaced element leaves. */
export const SURFACING_HYSTERESIS_MS = 4000;

export const SURFACING_IDS = ['changedFiles'] as const;
export type SurfacingId = (typeof SURFACING_IDS)[number];

export const SURFACING_LABELS: Record<SurfacingId, string> = {
  changedFiles: 'Changed files',
};

export interface SurfacingBackingState {
  /** Whether the inspector panel is currently visible (not hidden/collapsed). */
  inspectorVisible: boolean;
  changedFileCount: number;
}

export interface SurfacedItem {
  id: SurfacingId;
  label: string;
  detail: string;
}

/**
 * Returns the surfaced items whose backing read-model state exists. When the
 * home inspector is visible nothing is surfaced, so no view is duplicated.
 */
export function backedSurfacingItems(state: SurfacingBackingState): SurfacedItem[] {
  if (state.inspectorVisible) {
    return [];
  }
  if (state.changedFileCount > 0) {
    return [
      {
        id: 'changedFiles',
        label: SURFACING_LABELS.changedFiles,
        detail: `${state.changedFileCount} changed`,
      },
    ];
  }
  return [];
}

export interface SurfacingHold extends SurfacedItem {
  /** Absolute expiry in ms for items whose backing state has ended; null while backed. */
  expiresAtMs: number | null;
}

export interface SurfacingMemory {
  holds: SurfacingHold[];
}

export interface SurfacingUpdate {
  memory: SurfacingMemory;
  visible: SurfacedItem[];
  /** Earliest expiry instant for a held item, or null when nothing is pending. */
  nextExpiryMs: number | null;
}

export const EMPTY_SURFACING_MEMORY: SurfacingMemory = { holds: [] };

export interface SurfacingUpdateOptions {
  /**
   * Whether the home surface (inspector) is currently visible. When it is,
   * every previous hold is dropped at once so no duplicate of the visible
   * inspector lingers for the hysteresis delay.
   */
  homeVisible?: boolean;
}

/**
 * Advances the hysteresis memory for a new backed set at `nowMs`. Backed items
 * appear immediately; items that lost their backing state stay until their
 * expiry (now + hysteresis) and then leave. Re-backed items cancel the expiry.
 * When `options.homeVisible` is true the memory is cleared at once and
 * nothing is shown.
 */
export function updateSurfacingMemory(
  previous: SurfacingMemory,
  backed: readonly SurfacedItem[],
  nowMs: number,
  hysteresisMs: number = SURFACING_HYSTERESIS_MS,
  options: SurfacingUpdateOptions = {},
): SurfacingUpdate {
  if (options.homeVisible) {
    return { memory: { holds: [] }, visible: [], nextExpiryMs: null };
  }
  const backedIds = new Set(backed.map((item) => item.id));
  const holds: SurfacingHold[] = backed.map((item) => ({ ...item, expiresAtMs: null }));
  for (const hold of previous.holds) {
    if (backedIds.has(hold.id)) {
      continue;
    }
    const expiresAtMs = hold.expiresAtMs ?? nowMs + hysteresisMs;
    if (nowMs >= expiresAtMs) {
      continue;
    }
    holds.push({ ...hold, expiresAtMs });
  }
  let nextExpiryMs: number | null = null;
  for (const hold of holds) {
    if (hold.expiresAtMs === null) {
      continue;
    }
    if (nextExpiryMs === null || hold.expiresAtMs < nextExpiryMs) {
      nextExpiryMs = hold.expiresAtMs;
    }
  }
  return {
    memory: { holds },
    visible: holds.map((hold) => ({ id: hold.id, label: hold.label, detail: hold.detail })),
    nextExpiryMs,
  };
}

/** One grouped polite announcement for the currently surfaced elements. */
export function surfacingAnnouncement(items: readonly SurfacedItem[]): string {
  if (items.length === 0) {
    return '';
  }
  return `Surfaced: ${items.map((item) => `${item.label}: ${item.detail}`).join('; ')}`;
}
