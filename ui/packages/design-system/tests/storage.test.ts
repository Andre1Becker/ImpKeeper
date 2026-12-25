import { describe, expect, it } from 'vitest';
import {
  LAYOUT_STATE_INVALID,
  LAYOUT_STORAGE_KEY,
  LIVE_CURSOR_STORE_INVALID,
  LIVE_DRAFT_INVALID,
  LIVE_GOAL_DRAFT_INVALID,
  clearLiveCursor,
  defaultLayoutState,
  legacyStorageKey,
  parseLayoutState,
  readLiveCursor,
  readLiveDraft,
  readLiveGoalDraft,
  readWithLegacyTakeover,
  serializeLayoutState,
  writeLiveDraft,
  writeLiveGoalDraft,
  type KeyValueStorage,
} from '../src/index';

function makeStorage(options?: { failWrite?: boolean; omitRemove?: boolean }) {
  const map = new Map<string, string>();
  const removed: string[] = [];
  const storage: KeyValueStorage & { map: Map<string, string>; removed: string[] } = {
    map,
    removed,
    getItem: (key) => map.get(key) ?? null,
    setItem: (key, value) => {
      if (options?.failWrite) {
        throw new Error('quota exceeded');
      }
      map.set(key, value);
    },
    ...(options?.omitRemove
      ? {}
      : {
          removeItem: (key: string) => {
            removed.push(key);
            map.delete(key);
          },
        }),
  };
  return storage;
}

describe('localStorage legacy synapbench.* takeover', () => {
  it('maps impkeeper.* keys to synapbench.* and ignores other prefixes', () => {
    expect(legacyStorageKey(LAYOUT_STORAGE_KEY)).toBe('synapbench.shell.layout.v1');
    expect(legacyStorageKey('other.key')).toBeNull();
  });

  it('copies a legacy value to the new key and removes the old key', () => {
    const storage = makeStorage();
    storage.map.set('synapbench.shell.layout.v1', '{"raw":1}');
    expect(readWithLegacyTakeover(storage, LAYOUT_STORAGE_KEY)).toBe('{"raw":1}');
    expect(storage.map.get(LAYOUT_STORAGE_KEY)).toBe('{"raw":1}');
    expect(storage.map.has('synapbench.shell.layout.v1')).toBe(false);
    expect(storage.removed).toEqual(['synapbench.shell.layout.v1']);
  });

  it('prefers an existing new value over a legacy value without removing legacy', () => {
    const storage = makeStorage();
    storage.map.set(LAYOUT_STORAGE_KEY, '{"raw":"new"}');
    storage.map.set('synapbench.shell.layout.v1', '{"raw":"old"}');
    expect(readWithLegacyTakeover(storage, LAYOUT_STORAGE_KEY)).toBe('{"raw":"new"}');
    expect(storage.map.get(LAYOUT_STORAGE_KEY)).toBe('{"raw":"new"}');
    expect(storage.map.get('synapbench.shell.layout.v1')).toBe('{"raw":"old"}');
    expect(storage.removed).toEqual([]);
  });

  it('returns the legacy value and keeps the old key when writing fails', () => {
    const storage = makeStorage({ failWrite: true });
    storage.map.set('synapbench.shell.layout.v1', '{"raw":"old"}');
    expect(readWithLegacyTakeover(storage, LAYOUT_STORAGE_KEY)).toBe('{"raw":"old"}');
    expect(storage.map.has(LAYOUT_STORAGE_KEY)).toBe(false);
    expect(storage.map.get('synapbench.shell.layout.v1')).toBe('{"raw":"old"}');
    expect(storage.removed).toEqual([]);
  });

  it('takes over layout, draft, goal draft and cursor keys while keeping validation in force', () => {
    const storage = makeStorage();
    const layout = { ...defaultLayoutState(), preset: 'focus' as const };
    storage.map.set('synapbench.shell.layout.v1', serializeLayoutState(layout));
    const parsedLayout = parseLayoutState(readWithLegacyTakeover(storage, LAYOUT_STORAGE_KEY));
    expect(parsedLayout.error).toBeNull();
    expect(parsedLayout.state.preset).toBe('focus');
    expect(storage.map.has('synapbench.shell.layout.v1')).toBe(false);
    expect(storage.map.has(LAYOUT_STORAGE_KEY)).toBe(true);

    storage.map.set(
      'synapbench.live.draft.v1.project-a.task-1',
      JSON.stringify({ version: 1, text: 'legacy draft' }),
    );
    expect(readLiveDraft(storage, 'project-a', 'task-1')).toEqual({
      ok: true,
      value: 'legacy draft',
    });
    expect(storage.map.has('synapbench.live.draft.v1.project-a.task-1')).toBe(false);
    expect(storage.map.get('impkeeper.live.draft.v1.project-a.task-1')).toBe(
      JSON.stringify({ version: 1, text: 'legacy draft' }),
    );

    storage.map.set(
      'synapbench.live.goal.v1.project-a',
      JSON.stringify({ version: 1, goal: 'legacy goal' }),
    );
    expect(readLiveGoalDraft(storage, 'project-a')).toEqual({
      ok: true,
      value: 'legacy goal',
    });
    expect(storage.map.has('synapbench.live.goal.v1.project-a')).toBe(false);
    expect(storage.map.get('impkeeper.live.goal.v1.project-a')).toBe(
      JSON.stringify({ version: 1, goal: 'legacy goal' }),
    );

    storage.map.set(
      'synapbench.live.cursor.v1.project-a.task-1',
      JSON.stringify({ version: 1, cursor: 'v1.legacy-cursor' }),
    );
    expect(readLiveCursor(storage, 'project-a', 'task-1')).toEqual({
      ok: true,
      value: 'v1.legacy-cursor',
    });
    expect(storage.map.has('synapbench.live.cursor.v1.project-a.task-1')).toBe(false);
    expect(storage.map.get('impkeeper.live.cursor.v1.project-a.task-1')).toBe(
      JSON.stringify({ version: 1, cursor: 'v1.legacy-cursor' }),
    );
  });

  it('prefers existing new live keys and handles write failure during live takeover', () => {
    const both = makeStorage();
    both.map.set(
      'impkeeper.live.draft.v1.project-a.task-1',
      JSON.stringify({ version: 1, text: 'new draft' }),
    );
    both.map.set(
      'synapbench.live.draft.v1.project-a.task-1',
      JSON.stringify({ version: 1, text: 'old draft' }),
    );
    expect(readLiveDraft(both, 'project-a', 'task-1')).toEqual({ ok: true, value: 'new draft' });

    both.map.set(
      'impkeeper.live.goal.v1.project-a',
      JSON.stringify({ version: 1, goal: 'new goal' }),
    );
    both.map.set(
      'synapbench.live.goal.v1.project-a',
      JSON.stringify({ version: 1, goal: 'old goal' }),
    );
    expect(readLiveGoalDraft(both, 'project-a')).toEqual({ ok: true, value: 'new goal' });

    both.map.set(
      'impkeeper.live.cursor.v1.project-a.task-1',
      JSON.stringify({ version: 1, cursor: 'v1.new-cursor' }),
    );
    both.map.set(
      'synapbench.live.cursor.v1.project-a.task-1',
      JSON.stringify({ version: 1, cursor: 'v1.old-cursor' }),
    );
    expect(readLiveCursor(both, 'project-a', 'task-1')).toEqual({
      ok: true,
      value: 'v1.new-cursor',
    });

    const failing = makeStorage({ failWrite: true });
    failing.map.set(
      'synapbench.live.draft.v1.project-a.task-1',
      JSON.stringify({ version: 1, text: 'kept draft' }),
    );
    failing.map.set(
      'synapbench.live.goal.v1.project-a',
      JSON.stringify({ version: 1, goal: 'kept goal' }),
    );
    failing.map.set(
      'synapbench.live.cursor.v1.project-a.task-1',
      JSON.stringify({ version: 1, cursor: 'v1.kept-cursor' }),
    );
    expect(readLiveDraft(failing, 'project-a', 'task-1')).toEqual({
      ok: true,
      value: 'kept draft',
    });
    expect(readLiveGoalDraft(failing, 'project-a')).toEqual({ ok: true, value: 'kept goal' });
    expect(readLiveCursor(failing, 'project-a', 'task-1')).toEqual({
      ok: true,
      value: 'v1.kept-cursor',
    });
    expect(failing.map.has('synapbench.live.draft.v1.project-a.task-1')).toBe(true);
    expect(failing.map.has('synapbench.live.goal.v1.project-a')).toBe(true);
    expect(failing.map.has('synapbench.live.cursor.v1.project-a.task-1')).toBe(true);
    expect(failing.removed).toEqual([]);
  });

  it('rejects corrupt legacy values fail-closed for layout, drafts and cursor', () => {
    const storage = makeStorage();
    storage.map.set('synapbench.shell.layout.v1', '{broken');
    const layoutResult = parseLayoutState(readWithLegacyTakeover(storage, LAYOUT_STORAGE_KEY));
    expect(layoutResult.error).toBe(LAYOUT_STATE_INVALID);

    storage.map.set('synapbench.live.draft.v1.project-a.task-1', '{broken');
    expect(readLiveDraft(storage, 'project-a', 'task-1')).toEqual({
      ok: false,
      label: LIVE_DRAFT_INVALID,
    });

    storage.map.set('synapbench.live.goal.v1.project-a', '{"version":1,"goal":"line\\nbreak"}');
    expect(readLiveGoalDraft(storage, 'project-a')).toEqual({
      ok: false,
      label: LIVE_GOAL_DRAFT_INVALID,
    });

    storage.map.set(
      'synapbench.live.cursor.v1.project-a.task-1',
      '{"version":1,"cursor":"bad id"}',
    );
    expect(readLiveCursor(storage, 'project-a', 'task-1')).toEqual({
      ok: false,
      label: LIVE_CURSOR_STORE_INVALID,
    });
  });

  it('does not resurrect a legacy draft, goal draft or cursor after clearing', () => {
    for (const omitRemove of [false, true]) {
      const storage = makeStorage({ omitRemove });
      storage.map.set(
        'synapbench.live.draft.v1.project-a.task-1',
        JSON.stringify({ version: 1, text: 'stale draft' }),
      );
      expect(writeLiveDraft(storage, 'project-a', 'task-1', '')).toEqual({ ok: true, value: '' });
      expect(readLiveDraft(storage, 'project-a', 'task-1')).toEqual({ ok: true, value: '' });

      storage.map.set(
        'synapbench.live.goal.v1.project-a',
        JSON.stringify({ version: 1, goal: 'stale goal' }),
      );
      expect(writeLiveGoalDraft(storage, 'project-a', '')).toEqual({ ok: true, value: '' });
      expect(readLiveGoalDraft(storage, 'project-a')).toEqual({ ok: true, value: '' });
    }

    const cursorStorage = makeStorage();
    cursorStorage.map.set(
      'synapbench.live.cursor.v1.project-a.task-1',
      JSON.stringify({ version: 1, cursor: 'v1.stale-cursor' }),
    );
    expect(clearLiveCursor(cursorStorage, 'project-a', 'task-1')).toEqual({
      ok: true,
      value: true,
    });
    expect(readLiveCursor(cursorStorage, 'project-a', 'task-1')).toEqual({
      ok: true,
      value: null,
    });
    expect(cursorStorage.map.has('synapbench.live.cursor.v1.project-a.task-1')).toBe(false);
  });
});
