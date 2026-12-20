import { readFileSync } from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { describe, expect, it } from 'vitest';
import {
  ACHIEVEMENTS_PAYLOAD_INVALID,
  ACHIEVEMENT_GOALS,
  ACHIEVEMENT_MAX_UNLOCKED_AT,
  ACHIEVEMENT_GOAL_COUNT,
  ACHIEVEMENT_HIDDEN_COUNT,
  ACHIEVEMENT_HIDDEN_NAME,
  ACHIEVEMENT_STATE_ICONS,
  ACHIEVEMENT_STATE_LABELS,
  ACHIEVEMENT_VISIBLE_COUNT,
  OWNER_INTERACTION_KINDS,
  appendOwnerInteraction,
  achievementSummaryText,
  achievementUnseenGoals,
  formatAchievementUnlockedAt,
  inspectItem,
  openApprovalDetails,
  openFinishedTaskDetails,
  ownerInteractionDetail,
  parseAchievementPage,
  parseOwnerInteractionPayload,
  replayActivityStream,
  type AchievementGoalView,
  type AchievementPage,
  type OwnerInteractionRecord,
} from '../src/achievements';

const here = path.dirname(fileURLToPath(import.meta.url));
const repoRoot = path.resolve(here, '../../../..');
const rustSource = readFileSync(
  path.join(repoRoot, 'crates/synapbench-core/src/activity_achievements.rs'),
  'utf8',
);
const achievementsSource = readFileSync(path.join(here, '../src/achievements.ts'), 'utf8');
const golden = JSON.parse(
  readFileSync(path.join(here, 'fixtures/achievements-rust-golden.json'), 'utf8'),
) as {
  schema: string;
  contract_version: number;
  profile_id: string;
  pages: { name: string; page: AchievementPage }[];
};

function validPage(): AchievementPage {
  const goals: AchievementGoalView[] = ACHIEVEMENT_GOALS.map((definition) => {
    if (definition.id === 'first-light') {
      return {
        slot: definition.slot,
        id: definition.id,
        name: definition.name,
        kind: definition.kind,
        unlocked: true,
        unlocked_at: 1_768_003_600,
        progress: null,
        notice_seq: 1,
      };
    }
    if (definition.id === 'time-traveller') {
      return {
        slot: definition.slot,
        id: definition.id,
        name: definition.name,
        kind: definition.kind,
        unlocked: true,
        unlocked_at: 1_768_009_000,
        progress: null,
        notice_seq: 4,
      };
    }
    if (definition.kind === 'hidden') {
      return {
        slot: definition.slot,
        id: null,
        name: ACHIEVEMENT_HIDDEN_NAME,
        kind: definition.kind,
        unlocked: false,
        unlocked_at: null,
        progress: null,
        notice_seq: null,
      };
    }
    return {
      slot: definition.slot,
      id: definition.id,
      name: definition.name,
      kind: definition.kind,
      unlocked: false,
      unlocked_at: null,
      progress:
        definition.progressTarget === 10
          ? { current: 3, target: 10 }
          : definition.progressTarget === 4
            ? { current: 2, target: 4 }
            : null,
      notice_seq: null,
    };
  });
  return {
    profile_id: 'owner-profile',
    total_count: ACHIEVEMENT_GOAL_COUNT,
    unlocked_count: 2,
    unseen_count: 1,
    goals,
  };
}

function rejects(mutate: (page: Record<string, unknown>) => void): void {
  const page = structuredClone(validPage()) as unknown as Record<string, unknown>;
  mutate(page);
  expect(parseAchievementPage(page)).toEqual({
    ok: false,
    label: ACHIEVEMENTS_PAYLOAD_INVALID,
  });
}

describe('achievement catalogue and contract binding', () => {
  it('keeps the fixed 17-goal Q233 catalogue in contract order with stable slots', () => {
    expect(ACHIEVEMENT_GOAL_COUNT).toBe(17);
    expect(ACHIEVEMENT_GOALS).toHaveLength(17);
    expect(ACHIEVEMENT_VISIBLE_COUNT).toBe(11);
    expect(ACHIEVEMENT_HIDDEN_COUNT).toBe(6);
    expect(ACHIEVEMENT_GOALS.slice(0, 11).every((goal) => goal.kind === 'visible')).toBe(true);
    expect(ACHIEVEMENT_GOALS.slice(11).every((goal) => goal.kind === 'hidden')).toBe(true);
    expect(new Set(ACHIEVEMENT_GOALS.map((goal) => goal.id)).size).toBe(17);
    expect(new Set(ACHIEVEMENT_GOALS.map((goal) => goal.slot)).size).toBe(17);
    expect(ACHIEVEMENT_GOALS[11]!.slot).toBe('hidden_1');
    expect(ACHIEVEMENT_GOALS[16]!.slot).toBe('hidden_6');
    expect(ACHIEVEMENT_GOALS[0]!.id).toBe('first-light');
    expect(ACHIEVEMENT_GOALS[16]!.id).toBe('time-traveller');
    expect(ACHIEVEMENT_STATE_ICONS).toEqual({ unlocked: 'ph-trophy', locked: 'ph-lock-simple' });
    expect(ACHIEVEMENT_STATE_LABELS).toEqual({ unlocked: 'Unlocked', locked: 'Locked' });
  });

  it('matches the Rust ACHIEVEMENT_GOALS catalogue and bounded progress targets', () => {
    const matches = Array.from(
      rustSource.matchAll(
        /AchievementGoal\s*\{\s*id:\s*"([^"]+)",\s*name:\s*"([^"]+)",\s*kind:\s*AchievementKind::(Visible|Hidden),?\s*\}/g,
      ),
    ).map((match) => ({
      id: match[1],
      name: match[2],
      kind: match[3]!.toLowerCase() as 'visible' | 'hidden',
    }));
    // The Rust file also contains the single-goal helper struct/pattern beyond
    // the catalogue array; compare the catalogue-order prefix of 17 entries.
    expect(matches.length).toBeGreaterThanOrEqual(17);
    const catalogue = matches.slice(0, 17);
    expect(catalogue).toEqual(
      ACHIEVEMENT_GOALS.map((goal) => ({ id: goal.id, name: goal.name, kind: goal.kind })),
    );
    expect(rustSource).toMatch(/current:\s*completed_count\.min\(10\),\s*target:\s*10,/);
    expect(rustSource).toMatch(/current:\s*max_concurrent\.min\(4\),\s*target:\s*4,/);
    expect(
      ACHIEVEMENT_GOALS.filter((goal) => goal.progressTarget !== null).map((goal) => [
        goal.id,
        goal.progressTarget,
      ]),
    ).toEqual([
      ['steady-hands', 10],
      ['four-desks', 4],
    ]);
  });

  it('keeps the read model free of office dependency, clocks, randomness and network', () => {
    expect(achievementsSource).not.toMatch(/from\s+['"]\.\/office['"]/);
    expect(achievementsSource).not.toMatch(/projectOffice|project_office/);
    expect(achievementsSource).not.toMatch(
      /Date\.now|Math\.random|fetch\(|XMLHttpRequest|setTimeout/,
    );
    expect(
      ACHIEVEMENT_GOALS.every(
        (goal) => !/office|desk/i.test(goal.name) || goal.id === 'four-desks',
      ),
    ).toBe(true);
  });
});

describe('achievement page parser', () => {
  it('parses every Rust-generated golden page and preserves masking, progress and timestamps', () => {
    expect(golden.schema).toBe('synapbench.achievements-ui-golden.v1');
    expect(golden.contract_version).toBe(1);
    expect(golden.pages.map((entry) => entry.name)).toEqual([
      'empty-masked',
      'progress',
      'hidden-unlocked',
      'hidden-seen',
      'fully-unlocked',
    ]);
    for (const entry of golden.pages) {
      const parsed = parseAchievementPage(entry.page);
      expect(parsed.ok, entry.name).toBe(true);
      if (!parsed.ok) {
        continue;
      }
      expect(parsed.value.profile_id).toBe(golden.profile_id);
      expect(parsed.value.goals).toHaveLength(17);
      expect(parsed.value.total_count).toBe(17);
      expect(parsed.value.unlocked_count).toBe(
        parsed.value.goals.filter((goal) => goal.unlocked).length,
      );
      for (let index = 0; index < parsed.value.goals.length; index += 1) {
        const goal = parsed.value.goals[index]!;
        const rawGoal = entry.page.goals[index]!;
        expect(goal.unlocked_at, `${entry.name} ${goal.slot} unlocked_at`).toBe(
          rawGoal.unlocked_at,
        );
        if (!goal.unlocked) {
          expect(goal.unlocked_at, `${entry.name} ${goal.slot} locked timestamp`).toBeNull();
          expect(goal.notice_seq, `${entry.name} ${goal.slot} locked notice`).toBeNull();
        }
      }
    }
    const empty = parseAchievementPage(golden.pages[0]!.page);
    expect(empty.ok && empty.value.goals.slice(11).every((goal) => goal.name === '???')).toBe(true);
    expect(empty.ok && empty.value.goals[11]!.id).toBeNull();
    expect(empty.ok && empty.value.goals[1]!.progress).toEqual({ current: 0, target: 10 });
    expect(empty.ok && empty.value.goals[2]!.progress).toEqual({ current: 0, target: 4 });
    const progress = parseAchievementPage(golden.pages[1]!.page);
    expect(progress.ok && progress.value.goals[0]!.unlocked).toBe(true);
    expect(progress.ok && progress.value.goals[1]!.progress).toEqual({ current: 2, target: 10 });
    expect(progress.ok && progress.value.goals[2]!.progress).toEqual({ current: 1, target: 4 });
    const hidden = parseAchievementPage(golden.pages[2]!.page);
    expect(hidden.ok && hidden.value.goals[16]).toMatchObject({
      slot: 'hidden_6',
      id: 'time-traveller',
      name: 'Time Traveller',
      unlocked: true,
      notice_seq: 3,
    });
    expect(hidden.ok && hidden.value.goals[11]!.id).toBeNull();
    expect(hidden.ok && hidden.value.goals[11]!.name).toBe('???');
    const seen = parseAchievementPage(golden.pages[3]!.page);
    expect(seen.ok && seen.value.unseen_count).toBe(0);
    expect(seen.ok && seen.value.unlocked_count).toBe(1);
    const fully = parseAchievementPage(golden.pages[4]!.page);
    expect(fully.ok && fully.value.unlocked_count).toBe(17);
    expect(fully.ok && fully.value.unseen_count).toBe(17);
    expect(fully.ok && fully.value.goals.every((goal) => goal.unlocked)).toBe(true);
    expect(fully.ok && fully.value.goals[1]!.progress).toEqual({ current: 10, target: 10 });
    expect(fully.ok && fully.value.goals[2]!.progress).toEqual({ current: 4, target: 4 });
    expect(fully.ok && fully.value.goals[11]).toMatchObject({
      slot: 'hidden_1',
      id: 'night-shift',
      name: 'Night Shift',
      unlocked: true,
    });
    expect(fully.ok && fully.value.goals[16]).toMatchObject({
      slot: 'hidden_6',
      id: 'time-traveller',
      name: 'Time Traveller',
      unlocked: true,
    });
  });

  it('accepts a valid page deterministically without mutating the input', () => {
    const page = validPage();
    const before = JSON.stringify(page);
    const first = parseAchievementPage(page);
    const second = parseAchievementPage(page);
    expect(first.ok).toBe(true);
    expect(first).toEqual(second);
    expect(JSON.stringify(page)).toBe(before);
    if (first.ok) {
      first.value.goals[0]!.name = 'Changed';
      expect((page.goals[0] as AchievementGoalView).name).toBe('First Light');
    }
    expect(achievementSummaryText(validPage())).toBe('2 of 17 unlocked');
  });

  it('fails closed on malformed pages, masks, progress and counts', () => {
    expect(parseAchievementPage(null)).toEqual({ ok: false, label: ACHIEVEMENTS_PAYLOAD_INVALID });
    expect(parseAchievementPage([])).toEqual({ ok: false, label: ACHIEVEMENTS_PAYLOAD_INVALID });
    rejects((page) => {
      delete page.profile_id;
    });
    rejects((page) => {
      page.extra = true;
    });
    rejects((page) => {
      page.profile_id = 'owner profile';
    });
    rejects((page) => {
      page.profile_id = 'a'.repeat(65);
    });
    rejects((page) => {
      page.total_count = 16;
    });
    rejects((page) => {
      page.unlocked_count = 1;
    });
    rejects((page) => {
      page.unseen_count = 3;
    });
    rejects((page) => {
      page.goals = (page.goals as unknown[]).slice(0, 16);
    });
    rejects((page) => {
      const goals = page.goals as Record<string, unknown>[];
      const [a, b] = [goals[0]!, goals[1]!];
      goals[0] = b;
      goals[1] = a;
    });
    rejects((page) => {
      (page.goals as Record<string, unknown>[])[0]!.slot = 'wrong';
    });
    rejects((page) => {
      (page.goals as Record<string, unknown>[])[0]!.kind = 'hidden';
    });
    rejects((page) => {
      (page.goals as Record<string, unknown>[])[0]!.name = 'First';
    });
    rejects((page) => {
      (page.goals as Record<string, unknown>[])[11]!.id = 'night-shift';
    });
    rejects((page) => {
      (page.goals as Record<string, unknown>[])[11]!.name = 'Night Shift';
    });
    rejects((page) => {
      (page.goals as Record<string, unknown>[])[11]!.unlocked = true;
    });
    rejects((page) => {
      (page.goals as Record<string, unknown>[])[0]!.unlocked_at = null;
    });
    rejects((page) => {
      (page.goals as Record<string, unknown>[])[0]!.notice_seq = null;
    });
    rejects((page) => {
      (page.goals as Record<string, unknown>[])[0]!.notice_seq = 4;
    });
    rejects((page) => {
      (page.goals as Record<string, unknown>[])[0]!.notice_seq = 0;
    });
    rejects((page) => {
      (page.goals as Record<string, unknown>[])[0]!.unlocked_at = -1;
    });
    rejects((page) => {
      (page.goals as Record<string, unknown>[])[4]!.unlocked_at = 1_768_003_600;
    });
    rejects((page) => {
      (page.goals as Record<string, unknown>[])[0]!.extra = 'x';
    });
    rejects((page) => {
      (page.goals as Record<string, unknown>[])[0]!.progress = { current: 1, target: 1 };
    });
    rejects((page) => {
      (page.goals as Record<string, unknown>[])[1]!.progress = null;
    });
    rejects((page) => {
      (page.goals as Record<string, unknown>[])[1]!.progress = { current: 3, target: 9 };
    });
    rejects((page) => {
      (page.goals as Record<string, unknown>[])[1]!.progress = { current: 11, target: 10 };
    });
    rejects((page) => {
      (page.goals as Record<string, unknown>[])[1]!.progress = { current: 2.5, target: 10 };
    });
    rejects((page) => {
      (page.goals as Record<string, unknown>[])[1]!.progress = { current: 10, target: 10 };
    });
    rejects((page) => {
      (page.goals as Record<string, unknown>[])[2]!.progress = { current: 5, target: 4 };
    });
    rejects((page) => {
      const goal = (page.goals as Record<string, unknown>[])[1]!;
      goal.unlocked = true;
      goal.unlocked_at = 1;
      goal.notice_seq = 7;
      page.unlocked_count = 3;
    });
  });
});

describe('unseen goals and presentation helpers', () => {
  it('derives unseen goals as the newest unlock suffix in notice order', () => {
    const page = validPage();
    page.unseen_count = 2;
    // validPage unlocks first-light (seq 1) and time-traveller (seq 4).
    expect(achievementUnseenGoals(page).map((goal) => goal.id)).toEqual([
      'first-light',
      'time-traveller',
    ]);
    page.goals[3] = {
      ...page.goals[3]!,
      unlocked: true,
      unlocked_at: 1_768_007_200,
      notice_seq: 3,
    };
    page.goals[16] = { ...page.goals[16]!, notice_seq: 5 };
    page.unlocked_count = 3;
    page.unseen_count = 2;
    expect(achievementUnseenGoals(page).map((goal) => goal.id)).toEqual([
      'team-lead',
      'time-traveller',
    ]);
    page.unseen_count = 0;
    expect(achievementUnseenGoals(page)).toEqual([]);
    page.unseen_count = 3;
    expect(achievementUnseenGoals(page).map((goal) => goal.id)).toEqual([
      'first-light',
      'team-lead',
      'time-traveller',
    ]);
    expect(formatAchievementUnlockedAt(1_768_003_600)).toBe('2026-01-10 00:06 UTC');
  });
});

describe('shell owner-interaction builders and session log', () => {
  it('builds every shell-observable interaction with exact contract-v1 keys', () => {
    expect(OWNER_INTERACTION_KINDS).toEqual([
      'open_finished_task_details',
      'inspect_item',
      'open_approval_details',
      'replay_activity_stream',
    ]);
    expect(openFinishedTaskDetails('task-a')).toEqual({
      ok: true,
      value: { kind: 'open_finished_task_details', task_id: 'task-a' },
    });
    expect(inspectItem('task', 'task-a')).toEqual({
      ok: true,
      value: { kind: 'inspect_item', target_kind: 'task', target_id: 'task-a' },
    });
    expect(inspectItem('message', 'msg-1')).toEqual({
      ok: true,
      value: { kind: 'inspect_item', target_kind: 'message', target_id: 'msg-1' },
    });
    expect(inspectItem('agent', 'agent-1')).toEqual({
      ok: true,
      value: { kind: 'inspect_item', target_kind: 'agent', target_id: 'agent-1' },
    });
    expect(openApprovalDetails('approval-1')).toEqual({
      ok: true,
      value: { kind: 'open_approval_details', approval_id: 'approval-1' },
    });
    expect(replayActivityStream(0, 1)).toEqual({
      ok: true,
      value: { kind: 'replay_activity_stream', from_seq: 0, latest_seq: 1 },
    });
    const invalid = { ok: false, label: ACHIEVEMENTS_PAYLOAD_INVALID };
    expect(openFinishedTaskDetails('')).toEqual(invalid);
    expect(openFinishedTaskDetails('task a')).toEqual(invalid);
    expect(openFinishedTaskDetails('a'.repeat(65))).toEqual(invalid);
    expect(openFinishedTaskDetails(1)).toEqual(invalid);
    expect(inspectItem('run', 'x')).toEqual(invalid);
    expect(inspectItem('task', 'bad id')).toEqual(invalid);
    expect(openApprovalDetails('')).toEqual(invalid);
    expect(replayActivityStream(4, 4)).toEqual(invalid);
    expect(replayActivityStream(5, 4)).toEqual(invalid);
    expect(replayActivityStream(-1, 2)).toEqual(invalid);
    expect(replayActivityStream(0.5, 2)).toEqual(invalid);
    expect(replayActivityStream(0, 2.5)).toEqual(invalid);
  });

  it('validates stored payload shapes fail-closed with exact keys', () => {
    const invalid = { ok: false, label: ACHIEVEMENTS_PAYLOAD_INVALID };
    expect(parseOwnerInteractionPayload({ kind: 'workspace_opened' })).toEqual(invalid);
    expect(parseOwnerInteractionPayload({ kind: 'inspect_item', target_kind: 'task' })).toEqual(
      invalid,
    );
    expect(
      parseOwnerInteractionPayload({
        kind: 'inspect_item',
        target_kind: 'task',
        target_id: 'x',
        extra: 1,
      }),
    ).toEqual(invalid);
    expect(parseOwnerInteractionPayload({ kind: 'replay_activity_stream', from_seq: 0 })).toEqual(
      invalid,
    );
    expect(parseOwnerInteractionPayload([])).toEqual(invalid);
    expect(
      parseOwnerInteractionPayload({ kind: 'open_finished_task_details', task_id: 'task-a' }),
    ).toEqual({ ok: true, value: { kind: 'open_finished_task_details', task_id: 'task-a' } });
  });

  it('appends deterministic sequence numbers without mutating the log', () => {
    const start: OwnerInteractionRecord[] = [];
    const first = appendOwnerInteraction(start, {
      kind: 'inspect_item',
      target_kind: 'task',
      target_id: 'task-a',
    });
    expect(start).toEqual([]);
    expect(first.ok).toBe(true);
    if (!first.ok) {
      return;
    }
    expect(first.value[0]).toEqual({
      seq: 1,
      type: 'owner_interaction_recorded',
      payload: { kind: 'inspect_item', target_kind: 'task', target_id: 'task-a' },
    });
    const second = appendOwnerInteraction(first.value, {
      kind: 'open_approval_details',
      approval_id: 'approval-1',
    });
    expect(second.ok && second.value.map((entry) => entry.seq)).toEqual([1, 2]);
    if (second.ok) {
      expect(second.value[0]).toBe(first.value[0]);
    }
    expect(appendOwnerInteraction(first.value, { kind: 'workspace_opened' })).toEqual({
      ok: false,
      label: ACHIEVEMENTS_PAYLOAD_INVALID,
    });
    expect(
      ownerInteractionDetail({
        kind: 'open_finished_task_details',
        task_id: 'task-cache-question',
      }),
    ).toBe('Task task-cache-question');
    expect(
      ownerInteractionDetail({
        kind: 'inspect_item',
        target_kind: 'agent',
        target_id: 'agent-builder',
      }),
    ).toBe('Agent agent-builder');
    expect(
      ownerInteractionDetail({ kind: 'open_approval_details', approval_id: 'approval-fixture-1' }),
    ).toBe('Approval approval-fixture-1');
    expect(
      ownerInteractionDetail({ kind: 'replay_activity_stream', from_seq: 3, latest_seq: 4 }),
    ).toBe('From seq 3 to seq 4');
  });
});

describe('review regression coverage', () => {
  it('rejects hidden-lock leaks, missing keys and out-of-range unlock timestamps', () => {
    const hiddenIndex = 11;
    const withMutation = (mutate: (page: Record<string, unknown>) => void) => {
      const page = structuredClone(validPage()) as unknown as Record<string, unknown>;
      mutate(page);
      expect(parseAchievementPage(page)).toEqual({
        ok: false,
        label: ACHIEVEMENTS_PAYLOAD_INVALID,
      });
    };
    withMutation((page) => {
      (page.goals as Record<string, unknown>[])[hiddenIndex]!.unlocked_at = 1;
    });
    withMutation((page) => {
      (page.goals as Record<string, unknown>[])[hiddenIndex]!.progress = { current: 1, target: 1 };
    });
    withMutation((page) => {
      (page.goals as Record<string, unknown>[])[hiddenIndex]!.notice_seq = 1;
    });
    withMutation((page) => {
      delete (page.goals as Record<string, unknown>[])[3]!.slot;
    });
    withMutation((page) => {
      (page.goals as Record<string, unknown>[])[0]!.unlocked_at = ACHIEVEMENT_MAX_UNLOCKED_AT + 1;
    });
    const maxPage = structuredClone(validPage());
    maxPage.goals[0]!.unlocked_at = ACHIEVEMENT_MAX_UNLOCKED_AT;
    const parsedMax = parseAchievementPage(maxPage);
    expect(parsedMax.ok && parsedMax.value.goals[0]!.unlocked_at).toBe(ACHIEVEMENT_MAX_UNLOCKED_AT);
    expect(formatAchievementUnlockedAt(0)).toBe('1970-01-01 00:00 UTC');
    expect(formatAchievementUnlockedAt(ACHIEVEMENT_MAX_UNLOCKED_AT)).toBe('9999-12-31 23:59 UTC');
    expect(formatAchievementUnlockedAt(ACHIEVEMENT_MAX_UNLOCKED_AT + 1)).toBe('Unknown time');
    expect(formatAchievementUnlockedAt(-1)).toBe('Unknown time');
  });

  it('derives the unseen suffix by notice order rather than catalogue order', () => {
    const page = validPage();
    page.goals[3] = {
      ...page.goals[3]!,
      unlocked: true,
      unlocked_at: 1_768_007_200,
      notice_seq: 5,
    };
    page.goals[16] = { ...page.goals[16]!, notice_seq: 2 };
    page.unlocked_count = 3;
    page.unseen_count = 1;
    expect(achievementUnseenGoals(page).map((goal) => goal.id)).toEqual(['team-lead']);
    page.unseen_count = 2;
    expect(achievementUnseenGoals(page).map((goal) => goal.id)).toEqual([
      'time-traveller',
      'team-lead',
    ]);
  });

  it('carries no tool-call, token-spend, streak or retry-volume input', () => {
    for (const goal of ACHIEVEMENT_GOALS) {
      expect(Object.keys(goal)).toEqual(['id', 'name', 'kind', 'slot', 'progressTarget']);
    }
    expect(achievementsSource).not.toMatch(
      /tool_calls|token_spend|streak_count|retry_count|retry_volume/,
    );
    expect(achievementsSource).not.toMatch(/toolCall|tokenSpend|streak|retryVolume/i);
  });
});
