import { describe, expect, it } from 'vitest';
import {
  EMPTY_SURFACING_MEMORY,
  SURFACING_HYSTERESIS_MS,
  backedSurfacingItems,
  surfacingAnnouncement,
  updateSurfacingMemory,
} from '../src/index';

describe('contextual surfacing', () => {
  it('surfaces changed files only while backed and the inspector is not visible', () => {
    expect(backedSurfacingItems({ inspectorVisible: true, changedFileCount: 2 })).toEqual([]);
    expect(backedSurfacingItems({ inspectorVisible: false, changedFileCount: 0 })).toEqual([]);
    expect(backedSurfacingItems({ inspectorVisible: false, changedFileCount: 2 })).toEqual([
      { id: 'changedFiles', label: 'Changed files', detail: '2 changed' },
    ]);
  });

  it('holds a surfaced item for the hysteresis delay after its state ends', () => {
    const backed = backedSurfacingItems({ inspectorVisible: false, changedFileCount: 2 });
    const appeared = updateSurfacingMemory(EMPTY_SURFACING_MEMORY, backed, 1000);
    expect(appeared.visible).toEqual(backed);
    expect(appeared.nextExpiryMs).toBeNull();

    const held = updateSurfacingMemory(appeared.memory, [], 2000);
    expect(held.visible).toEqual(backed);
    expect(held.nextExpiryMs).toBe(2000 + SURFACING_HYSTERESIS_MS);

    const stillHeld = updateSurfacingMemory(held.memory, [], 2000 + SURFACING_HYSTERESIS_MS - 1);
    expect(stillHeld.visible).toEqual(backed);
    expect(stillHeld.nextExpiryMs).toBe(2000 + SURFACING_HYSTERESIS_MS);

    const ended = updateSurfacingMemory(stillHeld.memory, [], 2000 + SURFACING_HYSTERESIS_MS);
    expect(ended.visible).toEqual([]);
    expect(ended.nextExpiryMs).toBeNull();
  });

  it('cancels an expiry when the backing state returns and clears at once when the inspector is visible', () => {
    const backed = backedSurfacingItems({ inspectorVisible: false, changedFileCount: 2 });
    const appeared = updateSurfacingMemory(EMPTY_SURFACING_MEMORY, backed, 0);
    const held = updateSurfacingMemory(appeared.memory, [], 100);
    expect(held.nextExpiryMs).toBe(100 + SURFACING_HYSTERESIS_MS);
    const rebacked = updateSurfacingMemory(held.memory, backed, 200);
    expect(rebacked.visible).toEqual(backed);
    expect(rebacked.nextExpiryMs).toBeNull();
    expect(rebacked.memory.holds[0]!.expiresAtMs).toBeNull();

    // The inspector becoming visible yields no backed item and drops the
    // held chip at once instead of keeping a duplicate for the hysteresis
    // delay.
    const inspectorBacked = backedSurfacingItems({ inspectorVisible: true, changedFileCount: 2 });
    expect(inspectorBacked).toEqual([]);
    const inspected = updateSurfacingMemory(held.memory, inspectorBacked, 50, undefined, {
      homeVisible: true,
    });
    expect(inspected.visible).toEqual([]);
    expect(inspected.nextExpiryMs).toBeNull();
    expect(inspected.memory.holds).toEqual([]);
    const stillClear = updateSurfacingMemory(inspected.memory, [], 60);
    expect(stillClear.visible).toEqual([]);
    expect(stillClear.nextExpiryMs).toBeNull();

    // With the inspector hidden again the backed item reappears immediately.
    const reappeared = updateSurfacingMemory(inspected.memory, backed, 70);
    expect(reappeared.visible).toEqual(backed);
    expect(reappeared.nextExpiryMs).toBeNull();
  });

  it('groups the surfaced elements into one polite announcement', () => {
    expect(surfacingAnnouncement([])).toBe('');
    expect(
      surfacingAnnouncement(backedSurfacingItems({ inspectorVisible: false, changedFileCount: 2 })),
    ).toBe('Surfaced: Changed files: 2 changed');
  });
});
