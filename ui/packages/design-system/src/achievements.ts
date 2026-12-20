/**
 * WP17 app-wide achievements read model and shell owner-interaction builders.
 *
 * Mirrors the accepted activity-achievements contract v1 profile read model
 * (`AchievementPage`, 17-goal catalogue, hidden masking, bounded visible
 * progress) and the contract-v1 owner-interaction payloads recordable from
 * shell surfaces. Pure functions only: no clock, random source, network call,
 * payload free text or hidden reasoning, and no task authority. A malformed
 * payload fails closed with the fixed `interface_achievements_payload` label.
 */

import type { ParseResult } from './events';

export const ACHIEVEMENTS_CONTRACT_VERSION = 1;
export const ACHIEVEMENTS_PAYLOAD_INVALID = 'interface_achievements_payload';
export const ACHIEVEMENT_GOAL_COUNT = 17;
export const ACHIEVEMENT_VISIBLE_COUNT = 11;
export const ACHIEVEMENT_HIDDEN_COUNT = 6;
export const ACHIEVEMENT_HIDDEN_NAME = '???';
export const ACHIEVEMENT_MAX_TOKEN_LENGTH = 64;
/** Highest UTC timestamp that still formats as a four-digit year (9999-12-31T23:59:59Z). */
export const ACHIEVEMENT_MAX_UNLOCKED_AT = 253_402_300_799;
const ACHIEVEMENT_TOKEN = /^[A-Za-z0-9_.:-]{1,64}$/;

export type AchievementKind = 'visible' | 'hidden';

export interface AchievementGoalDefinition {
  readonly id: string;
  readonly name: string;
  readonly kind: AchievementKind;
  readonly slot: string;
  readonly progressTarget: number | null;
}

/** Fixed Q233 catalogue (11 visible then 6 hidden) in contract order. */
export const ACHIEVEMENT_GOALS: readonly AchievementGoalDefinition[] = [
  {
    id: 'first-light',
    name: 'First Light',
    kind: 'visible',
    slot: 'first-light',
    progressTarget: null,
  },
  {
    id: 'steady-hands',
    name: 'Steady Hands',
    kind: 'visible',
    slot: 'steady-hands',
    progressTarget: 10,
  },
  { id: 'four-desks', name: 'Four Desks', kind: 'visible', slot: 'four-desks', progressTarget: 4 },
  { id: 'team-lead', name: 'Team Lead', kind: 'visible', slot: 'team-lead', progressTarget: null },
  { id: 'long-haul', name: 'Long Haul', kind: 'visible', slot: 'long-haul', progressTarget: null },
  {
    id: 'pass-the-baton',
    name: 'Pass the Baton',
    kind: 'visible',
    slot: 'pass-the-baton',
    progressTarget: null,
  },
  {
    id: 'look-before-leaping',
    name: 'Look Before Leaping',
    kind: 'visible',
    slot: 'look-before-leaping',
    progressTarget: null,
  },
  {
    id: 'within-budget',
    name: 'Within Budget',
    kind: 'visible',
    slot: 'within-budget',
    progressTarget: null,
  },
  {
    id: 'another-road',
    name: 'Another Road',
    kind: 'visible',
    slot: 'another-road',
    progressTarget: null,
  },
  {
    id: 'steering-wheel',
    name: 'Steering Wheel',
    kind: 'visible',
    slot: 'steering-wheel',
    progressTarget: null,
  },
  {
    id: 'receipt-reader',
    name: 'Receipt Reader',
    kind: 'visible',
    slot: 'receipt-reader',
    progressTarget: null,
  },
  {
    id: 'night-shift',
    name: 'Night Shift',
    kind: 'hidden',
    slot: 'hidden_1',
    progressTarget: null,
  },
  {
    id: 'curious-colleague',
    name: 'Curious Colleague',
    kind: 'hidden',
    slot: 'hidden_2',
    progressTarget: null,
  },
  { id: 'fine-print', name: 'Fine Print', kind: 'hidden', slot: 'hidden_3', progressTarget: null },
  { id: 'red-button', name: 'Red Button', kind: 'hidden', slot: 'hidden_4', progressTarget: null },
  {
    id: 'clean-recovery',
    name: 'Clean Recovery',
    kind: 'hidden',
    slot: 'hidden_5',
    progressTarget: null,
  },
  {
    id: 'time-traveller',
    name: 'Time Traveller',
    kind: 'hidden',
    slot: 'hidden_6',
    progressTarget: null,
  },
];

export interface AchievementProgress {
  current: number;
  target: number;
}

export interface AchievementGoalView {
  slot: string;
  id: string | null;
  name: string;
  kind: AchievementKind;
  unlocked: boolean;
  unlocked_at: number | null;
  progress: AchievementProgress | null;
  notice_seq: number | null;
}

export interface AchievementPage {
  profile_id: string;
  total_count: number;
  unlocked_count: number;
  unseen_count: number;
  goals: AchievementGoalView[];
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null && !Array.isArray(value);
}

function hasExactKeys(value: Record<string, unknown>, keys: readonly string[]): boolean {
  if (Object.keys(value).length !== keys.length) {
    return false;
  }
  return keys.every((key) => Object.prototype.hasOwnProperty.call(value, key));
}

export function isAchievementToken(value: unknown): value is string {
  return typeof value === 'string' && ACHIEVEMENT_TOKEN.test(value);
}

function isSafeNonNegativeInteger(value: unknown): value is number {
  return typeof value === 'number' && Number.isSafeInteger(value) && value >= 0;
}

const PAGE_KEYS = ['profile_id', 'total_count', 'unlocked_count', 'unseen_count', 'goals'] as const;
const GOAL_KEYS = [
  'slot',
  'id',
  'name',
  'kind',
  'unlocked',
  'unlocked_at',
  'progress',
  'notice_seq',
] as const;
const PROGRESS_KEYS = ['current', 'target'] as const;

/**
 * Validates and normalises a profile `AchievementPage`. Enforces the fixed
 * catalogue order, exact key sets, hidden masking, bounded visible progress,
 * unlock timestamp/notice-sequence invariants and count consistency.
 */
export function parseAchievementPage(input: unknown): ParseResult<AchievementPage> {
  const fail: ParseResult<AchievementPage> = { ok: false, label: ACHIEVEMENTS_PAYLOAD_INVALID };
  if (!isRecord(input) || !hasExactKeys(input, PAGE_KEYS)) {
    return fail;
  }
  if (!isAchievementToken(input.profile_id)) {
    return fail;
  }
  if (
    input.total_count !== ACHIEVEMENT_GOAL_COUNT ||
    !isSafeNonNegativeInteger(input.unlocked_count) ||
    input.unlocked_count > ACHIEVEMENT_GOAL_COUNT ||
    !isSafeNonNegativeInteger(input.unseen_count) ||
    input.unseen_count > input.unlocked_count ||
    !Array.isArray(input.goals) ||
    input.goals.length !== ACHIEVEMENT_GOAL_COUNT
  ) {
    return fail;
  }
  const goals: AchievementGoalView[] = [];
  const noticeSeqs = new Set<number>();
  let unlockedCount = 0;
  for (let index = 0; index < ACHIEVEMENT_GOAL_COUNT; index += 1) {
    const definition = ACHIEVEMENT_GOALS[index]!;
    const raw = input.goals[index];
    if (!isRecord(raw) || !hasExactKeys(raw, GOAL_KEYS)) {
      return fail;
    }
    if (
      raw.slot !== definition.slot ||
      raw.kind !== definition.kind ||
      typeof raw.unlocked !== 'boolean'
    ) {
      return fail;
    }
    if (definition.kind === 'visible') {
      if (raw.id !== definition.id || raw.name !== definition.name) {
        return fail;
      }
    } else if (raw.unlocked) {
      if (raw.id !== definition.id || raw.name !== definition.name) {
        return fail;
      }
    } else if (raw.id !== null || raw.name !== ACHIEVEMENT_HIDDEN_NAME) {
      return fail;
    }
    let unlockedAt: number | null = null;
    let noticeSeq: number | null = null;
    if (raw.unlocked) {
      if (
        !isSafeNonNegativeInteger(raw.unlocked_at) ||
        raw.unlocked_at > ACHIEVEMENT_MAX_UNLOCKED_AT ||
        typeof raw.notice_seq !== 'number' ||
        !Number.isSafeInteger(raw.notice_seq) ||
        raw.notice_seq < 1 ||
        noticeSeqs.has(raw.notice_seq)
      ) {
        return fail;
      }
      unlockedAt = raw.unlocked_at;
      noticeSeq = raw.notice_seq;
      noticeSeqs.add(noticeSeq);
      unlockedCount += 1;
    } else if (raw.unlocked_at !== null || raw.notice_seq !== null) {
      return fail;
    }
    let progress: AchievementProgress | null = null;
    if (definition.progressTarget !== null) {
      if (!isRecord(raw.progress) || !hasExactKeys(raw.progress, PROGRESS_KEYS)) {
        return fail;
      }
      const { current, target } = raw.progress;
      if (
        !isSafeNonNegativeInteger(current) ||
        target !== definition.progressTarget ||
        current > definition.progressTarget
      ) {
        return fail;
      }
      if (raw.unlocked !== (current === definition.progressTarget)) {
        return fail;
      }
      progress = { current, target: definition.progressTarget };
    } else if (raw.progress !== null) {
      return fail;
    }
    if (definition.kind === 'hidden' && !raw.unlocked && raw.progress !== null) {
      return fail;
    }
    goals.push({
      slot: definition.slot,
      id: definition.kind === 'hidden' && !raw.unlocked ? null : (raw.id as string),
      name:
        definition.kind === 'hidden' && !raw.unlocked
          ? ACHIEVEMENT_HIDDEN_NAME
          : (raw.name as string),
      kind: definition.kind,
      unlocked: raw.unlocked,
      unlocked_at: unlockedAt,
      progress,
      notice_seq: noticeSeq,
    });
  }
  if (unlockedCount !== input.unlocked_count) {
    return fail;
  }
  return {
    ok: true,
    value: {
      profile_id: input.profile_id,
      total_count: ACHIEVEMENT_GOAL_COUNT,
      unlocked_count: unlockedCount,
      unseen_count: input.unseen_count,
      goals,
    },
  };
}

/**
 * Deterministic unseen unlock goals: unlock events form a suffix by notice
 * sequence, so the newest `unseen_count` unlocked goals in notice order are
 * the ones the profile has not seen yet.
 */
export function achievementUnseenGoals(page: AchievementPage): AchievementGoalView[] {
  const unlocked = page.goals
    .filter((goal) => goal.unlocked && goal.notice_seq !== null)
    .sort((left, right) => (left.notice_seq ?? 0) - (right.notice_seq ?? 0));
  const unseen = Math.min(page.unseen_count, unlocked.length);
  if (unseen <= 0) {
    return [];
  }
  return unlocked.slice(unlocked.length - unseen);
}

export function achievementSummaryText(page: AchievementPage): string {
  return `${page.unlocked_count} of ${page.total_count} unlocked`;
}

/** Environment-neutral UTC timestamp text for a recorded unlock timestamp. */
export function formatAchievementUnlockedAt(unlockedAt: number): string {
  if (
    !Number.isSafeInteger(unlockedAt) ||
    unlockedAt < 0 ||
    unlockedAt > ACHIEVEMENT_MAX_UNLOCKED_AT
  ) {
    return 'Unknown time';
  }
  const iso = new Date(unlockedAt * 1000).toISOString();
  return `${iso.slice(0, 10)} ${iso.slice(11, 16)} UTC`;
}

export const ACHIEVEMENT_STATE_LABELS = {
  unlocked: 'Unlocked',
  locked: 'Locked',
} as const;

export const ACHIEVEMENT_STATE_ICONS = {
  unlocked: 'ph-trophy',
  locked: 'ph-lock-simple',
} as const;

// ---------------------------------------------------------------------------
// Owner interactions recordable from shell surfaces
// ---------------------------------------------------------------------------

export const INSPECT_TARGET_KINDS = ['task', 'message', 'agent'] as const;
export type InspectTargetKind = (typeof INSPECT_TARGET_KINDS)[number];

export type OwnerInteractionPayload =
  | { kind: 'open_finished_task_details'; task_id: string }
  | { kind: 'inspect_item'; target_kind: InspectTargetKind; target_id: string }
  | { kind: 'open_approval_details'; approval_id: string }
  | { kind: 'replay_activity_stream'; from_seq: number; latest_seq: number };

export const OWNER_INTERACTION_KINDS = [
  'open_finished_task_details',
  'inspect_item',
  'open_approval_details',
  'replay_activity_stream',
] as const;
export type ShellOwnerInteractionKind = (typeof OWNER_INTERACTION_KINDS)[number];

export const OWNER_INTERACTION_LABELS: Record<ShellOwnerInteractionKind, string> = {
  open_finished_task_details: 'Open finished task details',
  inspect_item: 'Inspect item',
  open_approval_details: 'Open approval details',
  replay_activity_stream: 'Replay activity stream',
};

export const INSPECT_TARGET_LABELS: Record<InspectTargetKind, string> = {
  task: 'Task',
  message: 'Message',
  agent: 'Agent',
};

export interface OwnerInteractionRecord {
  seq: number;
  type: 'owner_interaction_recorded';
  payload: OwnerInteractionPayload;
}

export type OwnerInteractionBuildResult =
  { ok: true; value: OwnerInteractionPayload } | { ok: false; label: string };

export type OwnerInteractionLogResult =
  { ok: true; value: OwnerInteractionRecord[] } | { ok: false; label: string };

function invalidInteraction(): OwnerInteractionBuildResult {
  return { ok: false, label: ACHIEVEMENTS_PAYLOAD_INVALID };
}

export function openFinishedTaskDetails(taskId: unknown): OwnerInteractionBuildResult {
  if (!isAchievementToken(taskId)) {
    return invalidInteraction();
  }
  return { ok: true, value: { kind: 'open_finished_task_details', task_id: taskId } };
}

export function inspectItem(targetKind: unknown, targetId: unknown): OwnerInteractionBuildResult {
  if (
    typeof targetKind !== 'string' ||
    !(INSPECT_TARGET_KINDS as readonly string[]).includes(targetKind) ||
    !isAchievementToken(targetId)
  ) {
    return invalidInteraction();
  }
  return {
    ok: true,
    value: {
      kind: 'inspect_item',
      target_kind: targetKind as InspectTargetKind,
      target_id: targetId,
    },
  };
}

export function openApprovalDetails(approvalId: unknown): OwnerInteractionBuildResult {
  if (!isAchievementToken(approvalId)) {
    return invalidInteraction();
  }
  return { ok: true, value: { kind: 'open_approval_details', approval_id: approvalId } };
}

export function replayActivityStream(
  fromSeq: unknown,
  latestSeq: unknown,
): OwnerInteractionBuildResult {
  if (
    !isSafeNonNegativeInteger(fromSeq) ||
    !isSafeNonNegativeInteger(latestSeq) ||
    fromSeq >= latestSeq
  ) {
    return invalidInteraction();
  }
  return {
    ok: true,
    value: { kind: 'replay_activity_stream', from_seq: fromSeq, latest_seq: latestSeq },
  };
}

/** Validates one contract-v1 owner-interaction payload with exact keys. */
export function parseOwnerInteractionPayload(payload: unknown): OwnerInteractionBuildResult {
  if (!isRecord(payload) || typeof payload.kind !== 'string') {
    return invalidInteraction();
  }
  switch (payload.kind) {
    case 'open_finished_task_details':
      if (!hasExactKeys(payload, ['kind', 'task_id'])) {
        return invalidInteraction();
      }
      return openFinishedTaskDetails(payload.task_id);
    case 'inspect_item':
      if (!hasExactKeys(payload, ['kind', 'target_kind', 'target_id'])) {
        return invalidInteraction();
      }
      return inspectItem(payload.target_kind, payload.target_id);
    case 'open_approval_details':
      if (!hasExactKeys(payload, ['kind', 'approval_id'])) {
        return invalidInteraction();
      }
      return openApprovalDetails(payload.approval_id);
    case 'replay_activity_stream':
      if (!hasExactKeys(payload, ['kind', 'from_seq', 'latest_seq'])) {
        return invalidInteraction();
      }
      return replayActivityStream(payload.from_seq, payload.latest_seq);
    default:
      return invalidInteraction();
  }
}

/** Appends one validated owner interaction to a deterministic session log. */
export function appendOwnerInteraction(
  records: readonly OwnerInteractionRecord[],
  payload: unknown,
): OwnerInteractionLogResult {
  const parsed = parseOwnerInteractionPayload(payload);
  if (!parsed.ok) {
    return { ok: false, label: parsed.label };
  }
  const previous = records.at(-1);
  if (previous !== undefined && (!isSafeNonNegativeInteger(previous.seq) || previous.seq < 1)) {
    return { ok: false, label: ACHIEVEMENTS_PAYLOAD_INVALID };
  }
  const seq = previous === undefined ? 1 : previous.seq + 1;
  return {
    ok: true,
    value: [...records, { seq, type: 'owner_interaction_recorded', payload: parsed.value }],
  };
}

/** Deterministic bounded-text detail for one interaction log row. */
export function ownerInteractionDetail(payload: OwnerInteractionPayload): string {
  switch (payload.kind) {
    case 'open_finished_task_details':
      return `Task ${payload.task_id}`;
    case 'inspect_item':
      return `${INSPECT_TARGET_LABELS[payload.target_kind]} ${payload.target_id}`;
    case 'open_approval_details':
      return `Approval ${payload.approval_id}`;
    case 'replay_activity_stream':
      return `From seq ${payload.from_seq} to seq ${payload.latest_seq}`;
  }
}
