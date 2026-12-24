/**
 * WP05/WP12 scheduler/trigger management read-only view model.
 *
 * The model reads only the strict, fail-closed read-model payload defined by
 * `docs/contracts/scheduler-view-contracts.md` (contract 1, ADR 0148) and the
 * WP05 explicit trigger vocabulary in `crates/synapbench-storage/src/triggers.rs`.
 * It never creates, updates, activates, pauses, cancels, ticks, dry-runs,
 * deletes or edits anything and never calls a scheduler, model or network API,
 * never carries a trigger template, prompt, goal, instruction or message and
 * never reads hidden reasoning. A malformed read model fails closed with a
 * fixed reason label before anything renders.
 */

import type { ParseResult } from './events';
import { formatRecordedUtcDateTime } from './views';

export const SCHEDULER_VIEW_CONTRACT_VERSION = 1;
export const SCHEDULER_PAYLOAD_INVALID = 'interface_scheduler_payload';

/** Fixed WP05 `TriggerKind` order (`crates/synapbench-storage/src/triggers.rs`). */
export const SCHEDULER_KIND_ORDER = ['one_time', 'interval', 'recurring'] as const;
export type SchedulerTriggerKind = (typeof SCHEDULER_KIND_ORDER)[number];
export const SCHEDULER_KIND_LABELS: Record<SchedulerTriggerKind, string> = {
  one_time: 'One-time',
  interval: 'Interval',
  recurring: 'Recurring',
};
export const SCHEDULER_KIND_ICONS: Record<SchedulerTriggerKind, string> = {
  one_time: 'ph-calendar-blank',
  interval: 'ph-timer',
  recurring: 'ph-arrows-clockwise',
};

/** Fixed WP05 `TriggerState` order (`crates/synapbench-storage/src/triggers.rs`). */
export const SCHEDULER_STATE_ORDER = ['disabled', 'enabled', 'cancelled'] as const;
export type SchedulerTriggerState = (typeof SCHEDULER_STATE_ORDER)[number];
export const SCHEDULER_STATE_LABELS: Record<SchedulerTriggerState, string> = {
  disabled: 'Disabled',
  enabled: 'Enabled',
  cancelled: 'Cancelled',
};
export const SCHEDULER_STATE_ICONS: Record<SchedulerTriggerState, string> = {
  disabled: 'ph-pause',
  enabled: 'ph-play',
  cancelled: 'ph-prohibit',
};

/** Fixed WP05 `MissedPolicy` order (`crates/synapbench-storage/src/triggers.rs`). */
export const SCHEDULER_MISSED_POLICY_ORDER = ['skip', 'coalesce_one'] as const;
export type SchedulerMissedPolicy = (typeof SCHEDULER_MISSED_POLICY_ORDER)[number];
export const SCHEDULER_MISSED_POLICY_LABELS: Record<SchedulerMissedPolicy, string> = {
  skip: 'Skip',
  coalesce_one: 'Coalesce into one',
};

/** Fixed WP05 `TriggerOutcome` order (`crates/synapbench-storage/src/triggers.rs`). */
export const SCHEDULER_OUTCOME_ORDER = [
  'fired',
  'fired_coalesced',
  'skipped_missed',
  'skipped_outside_window',
  'skipped_deadline_passed',
  'skipped_nonexistent_time',
  'refused_budget',
] as const;
export type SchedulerOutcome = (typeof SCHEDULER_OUTCOME_ORDER)[number];
export const SCHEDULER_OUTCOME_LABELS: Record<SchedulerOutcome, string> = {
  fired: 'Fired',
  fired_coalesced: 'Fired (coalesced)',
  skipped_missed: 'Skipped (missed)',
  skipped_outside_window: 'Skipped (outside window)',
  skipped_deadline_passed: 'Skipped (deadline passed)',
  skipped_nonexistent_time: 'Skipped (nonexistent local time)',
  refused_budget: 'Refused (budget)',
};
export const SCHEDULER_OUTCOME_ICONS: Record<SchedulerOutcome, string> = {
  fired: 'ph-play',
  fired_coalesced: 'ph-arrows-clockwise',
  skipped_missed: 'ph-skip-forward',
  skipped_outside_window: 'ph-clock',
  skipped_deadline_passed: 'ph-hourglass',
  skipped_nonexistent_time: 'ph-question',
  refused_budget: 'ph-warning-circle',
};

/** Fixed WP05 `TriggerPlanOutcome` order (`crates/synapbench-storage/src/triggers.rs`). */
export const SCHEDULER_PLAN_OUTCOME_ORDER = [
  'disabled',
  'cancelled',
  'no_due',
  'would_fire',
  'would_fire_coalesced',
  'would_skip_missed',
  'would_skip_outside_window',
  'would_skip_deadline_passed',
  'would_skip_nonexistent_time',
  'would_refuse_budget',
] as const;
export type SchedulerPlanOutcome = (typeof SCHEDULER_PLAN_OUTCOME_ORDER)[number];
export const SCHEDULER_PLAN_OUTCOME_LABELS: Record<SchedulerPlanOutcome, string> = {
  disabled: 'Disabled',
  cancelled: 'Cancelled',
  no_due: 'No due slot',
  would_fire: 'Would fire',
  would_fire_coalesced: 'Would fire (coalesced)',
  would_skip_missed: 'Would skip (missed)',
  would_skip_outside_window: 'Would skip (outside window)',
  would_skip_deadline_passed: 'Would skip (deadline passed)',
  would_skip_nonexistent_time: 'Would skip (nonexistent local time)',
  would_refuse_budget: 'Would refuse (budget)',
};
export const SCHEDULER_PLAN_OUTCOME_ICONS: Record<SchedulerPlanOutcome, string> = {
  disabled: 'ph-pause',
  cancelled: 'ph-prohibit',
  no_due: 'ph-minus',
  would_fire: 'ph-play',
  would_fire_coalesced: 'ph-arrows-clockwise',
  would_skip_missed: 'ph-skip-forward',
  would_skip_outside_window: 'ph-clock',
  would_skip_deadline_passed: 'ph-hourglass',
  would_skip_nonexistent_time: 'ph-question',
  would_refuse_budget: 'ph-warning-circle',
};

export const SCHEDULER_MAX_TRIGGERS = 16;
export const SCHEDULER_MAX_FIRINGS = 64;
export const SCHEDULER_TRIGGER_ID_MAX_CHARS = 64;
export const SCHEDULER_TIMEZONE_MAX_CHARS = 64;
export const SCHEDULER_ACTOR_MAX_CHARS = 128;
export const SCHEDULER_TASK_ID_MAX_CHARS = 256;
export const SCHEDULER_PROJECT_TOKEN_MAX_CHARS = 128;
export const SCHEDULER_MIN_INTERVAL_SECONDS = 60;
export const SCHEDULER_MAX_INTERVAL_SECONDS = 31_622_400;
export const SCHEDULER_MAX_DEADLINE_SECONDS = 31_622_400;
export const SCHEDULER_MAX_BUDGET_TOKENS = 1_000_000_000_000;
export const SCHEDULER_VERSION_MAX = 4_294_967_295;
export const SCHEDULER_WINDOW_MAX_MINUTES = 1440;
/** JavaScript Date displayable range in unix seconds (captured_at and slots). */
export const SCHEDULER_UNIX_SECONDS_MAX = 8_640_000_000_000;

export interface SchedulerWindow {
  start_minute: number;
  end_minute: number;
}

export interface SchedulerBudget {
  tokens_spent: number;
  total_tokens: number;
  tokens_per_firing: number;
}

export interface SchedulerPlan {
  state: SchedulerTriggerState;
  outcome: SchedulerPlanOutcome;
  scheduled_slot: number | null;
  due_slots: number;
}

export interface SchedulerFiring {
  scheduled_slot: number;
  outcome: SchedulerOutcome;
  task_id: string | null;
  debit_tokens: number;
  recorded_at: number;
}

export interface SchedulerTrigger {
  trigger_id: string;
  kind: SchedulerTriggerKind;
  state: SchedulerTriggerState;
  missed_policy: SchedulerMissedPolicy;
  timezone: string;
  local_date: string | null;
  local_time: string | null;
  interval_seconds: number | null;
  window: SchedulerWindow | null;
  budget: SchedulerBudget | null;
  deadline_seconds: number | null;
  last_slot: number | null;
  version: number;
  actor: string | null;
  created_at: number;
  updated_at: number;
  plan: SchedulerPlan;
  firings: SchedulerFiring[];
  firings_truncated: boolean;
}

export interface SchedulerReadModel {
  schema_version: 1;
  project_id: string;
  captured_at: number;
  triggers: SchedulerTrigger[];
  triggers_truncated: boolean;
}

const HOST_TOKEN_PATTERN = /^[A-Za-z0-9_.:-]+$/;
const TIMEZONE_PATTERN = /^[A-Za-z0-9_+./-]+$/;
const TASK_TOKEN_PATTERN = /^[A-Za-z0-9_.:{}-]+$/;
const LOCAL_DATE_PATTERN = /^(\d{4})-(\d{2})-(\d{2})$/;
const LOCAL_TIME_PATTERN = /^(\d{2}):(\d{2})$/;

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null && !Array.isArray(value);
}

function exactKeys(value: Record<string, unknown>, keys: readonly string[]): boolean {
  const actual = Object.keys(value);
  return actual.length === keys.length && keys.every((key) => Object.hasOwn(value, key));
}

/** Unicode code-point count, matching Rust `chars().count()`. */
function charCount(value: string): number {
  return Array.from(value).length;
}

function isNonNegativeInt(value: unknown): value is number {
  return typeof value === 'number' && Number.isSafeInteger(value) && value >= 0;
}

function isIntegerInRange(value: unknown, min: number, max: number): value is number {
  return typeof value === 'number' && Number.isSafeInteger(value) && value >= min && value <= max;
}

function isUnixSeconds(value: unknown): value is number {
  return isNonNegativeInt(value) && value <= SCHEDULER_UNIX_SECONDS_MAX;
}

function isBoundedToken(value: unknown, max: number, pattern: RegExp): value is string {
  return (
    typeof value === 'string' && value.length >= 1 && charCount(value) <= max && pattern.test(value)
  );
}

function isLabelList(value: unknown, list: readonly string[]): value is string {
  return typeof value === 'string' && list.includes(value);
}

function daysInMonth(year: number, month: number): number {
  if (month === 2) {
    const leap = (year % 4 === 0 && year % 100 !== 0) || year % 400 === 0;
    return leap ? 29 : 28;
  }
  return [31, 0, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31][month - 1] ?? 0;
}

/** Strict `YYYY-MM-DD` local date, including calendar-day validity. */
function isStrictLocalDate(value: unknown): value is string {
  if (typeof value !== 'string') {
    return false;
  }
  const match = LOCAL_DATE_PATTERN.exec(value);
  if (!match) {
    return false;
  }
  const year = Number(match[1]);
  const month = Number(match[2]);
  const day = Number(match[3]);
  if (month < 1 || month > 12 || day < 1) {
    return false;
  }
  return day <= daysInMonth(year, month);
}

/** Strict `HH:MM` local time (`00:00`–`23:59`). */
function isStrictLocalTime(value: unknown): value is string {
  if (typeof value !== 'string') {
    return false;
  }
  const match = LOCAL_TIME_PATTERN.exec(value);
  if (!match) {
    return false;
  }
  const hour = Number(match[1]);
  const minute = Number(match[2]);
  return hour <= 23 && minute <= 59;
}

const TOP_LEVEL_KEYS = [
  'schema_version',
  'project_id',
  'captured_at',
  'triggers',
  'triggers_truncated',
] as const;
const TRIGGER_KEYS = [
  'trigger_id',
  'kind',
  'state',
  'missed_policy',
  'timezone',
  'local_date',
  'local_time',
  'interval_seconds',
  'window',
  'budget',
  'deadline_seconds',
  'last_slot',
  'version',
  'actor',
  'created_at',
  'updated_at',
  'plan',
  'firings',
  'firings_truncated',
] as const;
const WINDOW_KEYS = ['start_minute', 'end_minute'] as const;
const BUDGET_KEYS = ['tokens_spent', 'total_tokens', 'tokens_per_firing'] as const;
const PLAN_KEYS = ['state', 'outcome', 'scheduled_slot', 'due_slots'] as const;
const FIRING_KEYS = [
  'scheduled_slot',
  'outcome',
  'task_id',
  'debit_tokens',
  'recorded_at',
] as const;

function parseWindowValue(raw: unknown): SchedulerWindow | null {
  if (!isRecord(raw) || !exactKeys(raw, WINDOW_KEYS)) {
    return null;
  }
  if (
    !isIntegerInRange(raw.start_minute, 0, SCHEDULER_WINDOW_MAX_MINUTES) ||
    !isIntegerInRange(raw.end_minute, 0, SCHEDULER_WINDOW_MAX_MINUTES)
  ) {
    return null;
  }
  if (!(raw.start_minute < raw.end_minute)) {
    return null;
  }
  return { start_minute: raw.start_minute, end_minute: raw.end_minute };
}

function parseBudgetValue(raw: unknown): SchedulerBudget | null {
  if (!isRecord(raw) || !exactKeys(raw, BUDGET_KEYS)) {
    return null;
  }
  if (
    !isIntegerInRange(raw.tokens_per_firing, 1, SCHEDULER_MAX_BUDGET_TOKENS) ||
    !isIntegerInRange(raw.total_tokens, 1, SCHEDULER_MAX_BUDGET_TOKENS) ||
    raw.tokens_per_firing > raw.total_tokens ||
    !isIntegerInRange(raw.tokens_spent, 0, SCHEDULER_MAX_BUDGET_TOKENS) ||
    raw.tokens_spent > raw.total_tokens
  ) {
    return null;
  }
  return {
    tokens_spent: raw.tokens_spent,
    total_tokens: raw.total_tokens,
    tokens_per_firing: raw.tokens_per_firing,
  };
}

function parsePlanValue(
  raw: unknown,
  state: SchedulerTriggerState,
  capturedAt: number,
): SchedulerPlan | null {
  if (!isRecord(raw) || !exactKeys(raw, PLAN_KEYS)) {
    return null;
  }
  if (!isLabelList(raw.state, SCHEDULER_STATE_ORDER) || raw.state !== state) {
    return null;
  }
  if (!isLabelList(raw.outcome, SCHEDULER_PLAN_OUTCOME_ORDER)) {
    return null;
  }
  const outcome = raw.outcome as SchedulerPlanOutcome;
  if (state === 'disabled' && outcome !== 'disabled') {
    return null;
  }
  if (state === 'cancelled' && outcome !== 'cancelled') {
    return null;
  }
  if (state === 'enabled' && (outcome === 'disabled' || outcome === 'cancelled')) {
    return null;
  }
  const slotless = outcome === 'disabled' || outcome === 'cancelled' || outcome === 'no_due';
  let scheduledSlot: number | null = null;
  if (slotless) {
    if (raw.scheduled_slot !== null) {
      return null;
    }
  } else {
    if (!isUnixSeconds(raw.scheduled_slot) || raw.scheduled_slot > capturedAt) {
      return null;
    }
    scheduledSlot = raw.scheduled_slot;
  }
  if (!isIntegerInRange(raw.due_slots, 0, SCHEDULER_VERSION_MAX)) {
    return null;
  }
  if (slotless) {
    if (raw.due_slots !== 0) {
      return null;
    }
  } else if (raw.due_slots < 1) {
    return null;
  }
  return {
    state,
    outcome,
    scheduled_slot: scheduledSlot,
    due_slots: raw.due_slots,
  };
}

function parseFirings(raw: unknown, capturedAt: number): SchedulerFiring[] | null {
  if (!Array.isArray(raw) || raw.length > SCHEDULER_MAX_FIRINGS) {
    return null;
  }
  const firings: SchedulerFiring[] = [];
  let previousSlot: number | null = null;
  for (const row of raw) {
    if (!isRecord(row) || !exactKeys(row, FIRING_KEYS)) {
      return null;
    }
    if (!isUnixSeconds(row.scheduled_slot) || row.scheduled_slot > capturedAt) {
      return null;
    }
    if (previousSlot !== null && !(row.scheduled_slot > previousSlot)) {
      return null;
    }
    previousSlot = row.scheduled_slot;
    if (!isLabelList(row.outcome, SCHEDULER_OUTCOME_ORDER)) {
      return null;
    }
    const outcome = row.outcome as SchedulerOutcome;
    if (outcome === 'fired' || outcome === 'fired_coalesced') {
      if (!isBoundedToken(row.task_id, SCHEDULER_TASK_ID_MAX_CHARS, TASK_TOKEN_PATTERN)) {
        return null;
      }
    } else if (row.task_id !== null) {
      return null;
    }
    if (!isNonNegativeInt(row.debit_tokens) || row.debit_tokens > SCHEDULER_MAX_BUDGET_TOKENS) {
      return null;
    }
    if (
      !isUnixSeconds(row.recorded_at) ||
      row.recorded_at > capturedAt ||
      row.recorded_at < row.scheduled_slot
    ) {
      return null;
    }
    firings.push({
      scheduled_slot: row.scheduled_slot,
      outcome,
      task_id: row.task_id as string | null,
      debit_tokens: row.debit_tokens,
      recorded_at: row.recorded_at,
    });
  }
  return firings;
}

function parseTriggerValue(raw: unknown, capturedAt: number): SchedulerTrigger | null {
  if (!isRecord(raw) || !exactKeys(raw, TRIGGER_KEYS)) {
    return null;
  }
  if (!isBoundedToken(raw.trigger_id, SCHEDULER_TRIGGER_ID_MAX_CHARS, HOST_TOKEN_PATTERN)) {
    return null;
  }
  if (!isLabelList(raw.kind, SCHEDULER_KIND_ORDER)) {
    return null;
  }
  const kind = raw.kind as SchedulerTriggerKind;
  if (!isLabelList(raw.state, SCHEDULER_STATE_ORDER)) {
    return null;
  }
  const state = raw.state as SchedulerTriggerState;
  if (!isLabelList(raw.missed_policy, SCHEDULER_MISSED_POLICY_ORDER)) {
    return null;
  }
  const missedPolicy = raw.missed_policy as SchedulerMissedPolicy;
  if (!isBoundedToken(raw.timezone, SCHEDULER_TIMEZONE_MAX_CHARS, TIMEZONE_PATTERN)) {
    return null;
  }
  if (raw.local_date !== null && !isStrictLocalDate(raw.local_date)) {
    return null;
  }
  if (raw.local_time !== null && !isStrictLocalTime(raw.local_time)) {
    return null;
  }
  if (
    raw.interval_seconds !== null &&
    !isIntegerInRange(
      raw.interval_seconds,
      SCHEDULER_MIN_INTERVAL_SECONDS,
      SCHEDULER_MAX_INTERVAL_SECONDS,
    )
  ) {
    return null;
  }
  if (kind === 'one_time') {
    if (raw.local_date === null || raw.local_time === null || raw.interval_seconds !== null) {
      return null;
    }
  } else if (kind === 'recurring') {
    if (raw.local_date !== null || raw.interval_seconds !== null || raw.local_time === null) {
      return null;
    }
  } else if (raw.local_date !== null || raw.local_time !== null || raw.interval_seconds === null) {
    return null;
  }
  let window: SchedulerWindow | null = null;
  if (raw.window !== null) {
    const parsedWindow = parseWindowValue(raw.window);
    if (parsedWindow === null) {
      return null;
    }
    window = parsedWindow;
  }
  let budget: SchedulerBudget | null = null;
  if (raw.budget !== null) {
    const parsedBudget = parseBudgetValue(raw.budget);
    if (parsedBudget === null) {
      return null;
    }
    budget = parsedBudget;
  }
  if (
    raw.deadline_seconds !== null &&
    !isIntegerInRange(raw.deadline_seconds, 0, SCHEDULER_MAX_DEADLINE_SECONDS)
  ) {
    return null;
  }
  if (raw.last_slot !== null && (!isUnixSeconds(raw.last_slot) || raw.last_slot > capturedAt)) {
    return null;
  }
  if (!isIntegerInRange(raw.version, 1, SCHEDULER_VERSION_MAX)) {
    return null;
  }
  if (
    raw.actor !== null &&
    !isBoundedToken(raw.actor, SCHEDULER_ACTOR_MAX_CHARS, HOST_TOKEN_PATTERN)
  ) {
    return null;
  }
  if (
    !isUnixSeconds(raw.created_at) ||
    !isUnixSeconds(raw.updated_at) ||
    raw.created_at > capturedAt ||
    raw.updated_at > capturedAt ||
    raw.created_at > raw.updated_at
  ) {
    return null;
  }
  const plan = parsePlanValue(raw.plan, state, capturedAt);
  if (plan === null) {
    return null;
  }
  const firings = parseFirings(raw.firings, capturedAt);
  if (firings === null) {
    return null;
  }
  if (typeof raw.firings_truncated !== 'boolean') {
    return null;
  }
  if (raw.firings_truncated !== (firings.length === SCHEDULER_MAX_FIRINGS)) {
    return null;
  }
  return {
    trigger_id: raw.trigger_id,
    kind,
    state,
    missed_policy: missedPolicy,
    timezone: raw.timezone,
    local_date: raw.local_date as string | null,
    local_time: raw.local_time as string | null,
    interval_seconds: raw.interval_seconds as number | null,
    window,
    budget,
    deadline_seconds: raw.deadline_seconds as number | null,
    last_slot: raw.last_slot as number | null,
    version: raw.version,
    actor: raw.actor as string | null,
    created_at: raw.created_at,
    updated_at: raw.updated_at,
    plan,
    firings,
    firings_truncated: raw.firings_truncated,
  };
}

/**
 * Strict fail-closed validation of the WP05/WP12 scheduler read model. Any
 * missing or extra key (including content-bearing or secret-shaped fields),
 * out-of-range or unsafe value, control character, duplicate or out-of-order
 * trigger or firing, unknown vocabulary value, violated kind-specific presence
 * rule, inconsistent plan invariant, inconsistent truncation flag, future slot
 * or timestamp or reserved `global` project id fails with
 * `interface_scheduler_payload` before render.
 */
export function parseSchedulerReadModel(input: unknown): ParseResult<SchedulerReadModel> {
  const fail = { ok: false as const, label: SCHEDULER_PAYLOAD_INVALID };
  if (!isRecord(input) || !exactKeys(input, TOP_LEVEL_KEYS)) {
    return fail;
  }
  if (input.schema_version !== SCHEDULER_VIEW_CONTRACT_VERSION) {
    return fail;
  }
  if (
    !isBoundedToken(input.project_id, SCHEDULER_PROJECT_TOKEN_MAX_CHARS, HOST_TOKEN_PATTERN) ||
    input.project_id === 'global'
  ) {
    return fail;
  }
  const capturedAt = input.captured_at;
  if (!isUnixSeconds(capturedAt)) {
    return fail;
  }
  if (!Array.isArray(input.triggers) || input.triggers.length > SCHEDULER_MAX_TRIGGERS) {
    return fail;
  }
  const triggers: SchedulerTrigger[] = [];
  let previousId: string | null = null;
  for (const rawTrigger of input.triggers) {
    const trigger = parseTriggerValue(rawTrigger, capturedAt);
    if (trigger === null) {
      return fail;
    }
    if (previousId !== null && !(trigger.trigger_id > previousId)) {
      return fail;
    }
    previousId = trigger.trigger_id;
    triggers.push(trigger);
  }
  if (typeof input.triggers_truncated !== 'boolean') {
    return fail;
  }
  if (input.triggers_truncated !== (triggers.length === SCHEDULER_MAX_TRIGGERS)) {
    return fail;
  }
  return {
    ok: true,
    value: {
      schema_version: SCHEDULER_VIEW_CONTRACT_VERSION,
      project_id: input.project_id,
      captured_at: capturedAt,
      triggers,
      triggers_truncated: input.triggers_truncated,
    },
  };
}

export interface SchedulerPlanView {
  outcome: SchedulerPlanOutcome;
  outcomeLabel: string;
  outcomeIcon: string;
  scheduledSlot: number | null;
  scheduledSlotText: string;
  dueSlots: number;
  dueSlotsText: string;
}

export interface SchedulerFiringView {
  scheduledSlot: number;
  scheduledSlotText: string;
  outcome: SchedulerOutcome;
  outcomeLabel: string;
  outcomeIcon: string;
  taskId: string | null;
  taskIdText: string;
  debitTokens: number;
  debitText: string;
  recordedAtText: string;
}

export interface SchedulerTriggerView {
  triggerId: string;
  kind: SchedulerTriggerKind;
  kindLabel: string;
  kindIcon: string;
  state: SchedulerTriggerState;
  stateLabel: string;
  stateIcon: string;
  missedPolicy: SchedulerMissedPolicy;
  missedPolicyLabel: string;
  timezone: string;
  localDateText: string;
  localTimeText: string;
  intervalText: string;
  windowText: string;
  deadlineText: string;
  budgetTotalText: string;
  budgetPerFiringText: string;
  budgetSpentText: string;
  version: number;
  actorText: string;
  createdText: string;
  updatedText: string;
  lastSlotText: string;
  plan: SchedulerPlanView;
  firings: SchedulerFiringView[];
  firingsTruncated: boolean;
}

export interface SchedulerView {
  capturedAt: number;
  triggerCount: number;
  triggerCountText: string;
  triggersTruncated: boolean;
  triggers: SchedulerTriggerView[];
}

const NOT_RECORDED = 'Not recorded.';

function secondsText(seconds: number | null): string {
  return seconds === null ? NOT_RECORDED : `${seconds} seconds`;
}

function tokensText(tokens: number | null): string {
  return tokens === null ? NOT_RECORDED : `${tokens} tokens`;
}

function utcText(unixSeconds: number): string {
  return `${formatRecordedUtcDateTime(unixSeconds)} UTC`;
}

function planViewRow(plan: SchedulerPlan): SchedulerPlanView {
  return {
    outcome: plan.outcome,
    outcomeLabel: SCHEDULER_PLAN_OUTCOME_LABELS[plan.outcome],
    outcomeIcon: SCHEDULER_PLAN_OUTCOME_ICONS[plan.outcome],
    scheduledSlot: plan.scheduled_slot,
    scheduledSlotText: plan.scheduled_slot === null ? 'None' : utcText(plan.scheduled_slot),
    dueSlots: plan.due_slots,
    dueSlotsText:
      plan.due_slots === 0
        ? 'No due slots.'
        : `${plan.due_slots} due ${plan.due_slots === 1 ? 'slot' : 'slots'}`,
  };
}

function firingViewRow(firing: SchedulerFiring): SchedulerFiringView {
  return {
    scheduledSlot: firing.scheduled_slot,
    scheduledSlotText: utcText(firing.scheduled_slot),
    outcome: firing.outcome,
    outcomeLabel: SCHEDULER_OUTCOME_LABELS[firing.outcome],
    outcomeIcon: SCHEDULER_OUTCOME_ICONS[firing.outcome],
    taskId: firing.task_id,
    taskIdText: firing.task_id ?? 'None',
    debitTokens: firing.debit_tokens,
    debitText: `${firing.debit_tokens} tokens`,
    recordedAtText: utcText(firing.recorded_at),
  };
}

function triggerViewRow(trigger: SchedulerTrigger): SchedulerTriggerView {
  return {
    triggerId: trigger.trigger_id,
    kind: trigger.kind,
    kindLabel: SCHEDULER_KIND_LABELS[trigger.kind],
    kindIcon: SCHEDULER_KIND_ICONS[trigger.kind],
    state: trigger.state,
    stateLabel: SCHEDULER_STATE_LABELS[trigger.state],
    stateIcon: SCHEDULER_STATE_ICONS[trigger.state],
    missedPolicy: trigger.missed_policy,
    missedPolicyLabel: SCHEDULER_MISSED_POLICY_LABELS[trigger.missed_policy],
    timezone: trigger.timezone,
    localDateText: trigger.local_date ?? NOT_RECORDED,
    localTimeText: trigger.local_time ?? NOT_RECORDED,
    intervalText: secondsText(trigger.interval_seconds),
    windowText:
      trigger.window === null
        ? NOT_RECORDED
        : `${trigger.window.start_minute}–${trigger.window.end_minute} minutes`,
    deadlineText: secondsText(trigger.deadline_seconds),
    budgetTotalText: tokensText(trigger.budget === null ? null : trigger.budget.total_tokens),
    budgetPerFiringText: tokensText(
      trigger.budget === null ? null : trigger.budget.tokens_per_firing,
    ),
    budgetSpentText: tokensText(trigger.budget === null ? null : trigger.budget.tokens_spent),
    version: trigger.version,
    actorText: trigger.actor ?? 'None',
    createdText: utcText(trigger.created_at),
    updatedText: utcText(trigger.updated_at),
    lastSlotText:
      trigger.last_slot === null ? 'No slot processed yet.' : utcText(trigger.last_slot),
    plan: planViewRow(trigger.plan),
    firings: trigger.firings.map(firingViewRow),
    firingsTruncated: trigger.firings_truncated,
  };
}

export function buildSchedulerView(model: SchedulerReadModel): SchedulerView {
  const triggerCount = model.triggers.length;
  return {
    capturedAt: model.captured_at,
    triggerCount,
    triggerCountText: `${triggerCount} recorded ${triggerCount === 1 ? 'trigger' : 'triggers'}`,
    triggersTruncated: model.triggers_truncated,
    triggers: model.triggers.map(triggerViewRow),
  };
}
