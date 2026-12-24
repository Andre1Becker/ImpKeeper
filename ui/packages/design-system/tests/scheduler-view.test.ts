import { readFileSync } from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { describe, expect, it } from 'vitest';
import {
  SCHEDULER_ACTOR_MAX_CHARS,
  SCHEDULER_KIND_ICONS,
  SCHEDULER_KIND_LABELS,
  SCHEDULER_KIND_ORDER,
  SCHEDULER_MAX_BUDGET_TOKENS,
  SCHEDULER_MAX_DEADLINE_SECONDS,
  SCHEDULER_MAX_FIRINGS,
  SCHEDULER_MAX_INTERVAL_SECONDS,
  SCHEDULER_MAX_TRIGGERS,
  SCHEDULER_MIN_INTERVAL_SECONDS,
  SCHEDULER_MISSED_POLICY_LABELS,
  SCHEDULER_MISSED_POLICY_ORDER,
  SCHEDULER_OUTCOME_ICONS,
  SCHEDULER_OUTCOME_LABELS,
  SCHEDULER_OUTCOME_ORDER,
  SCHEDULER_PAYLOAD_INVALID,
  SCHEDULER_PLAN_OUTCOME_ICONS,
  SCHEDULER_PLAN_OUTCOME_LABELS,
  SCHEDULER_PLAN_OUTCOME_ORDER,
  SCHEDULER_PROJECT_TOKEN_MAX_CHARS,
  SCHEDULER_STATE_ICONS,
  SCHEDULER_STATE_LABELS,
  SCHEDULER_STATE_ORDER,
  SCHEDULER_TASK_ID_MAX_CHARS,
  SCHEDULER_TIMEZONE_MAX_CHARS,
  SCHEDULER_TRIGGER_ID_MAX_CHARS,
  SCHEDULER_UNIX_SECONDS_MAX,
  SCHEDULER_VERSION_MAX,
  SCHEDULER_VIEW_CONTRACT_VERSION,
  SCHEDULER_WINDOW_MAX_MINUTES,
  buildSchedulerView,
  parseSchedulerReadModel,
  type SchedulerReadModel,
  type SchedulerTrigger,
} from '../src/index';

const here = path.dirname(fileURLToPath(import.meta.url));
const repoRoot = path.resolve(here, '../../../..');
const triggersSource = readFileSync(
  path.join(repoRoot, 'crates/synapbench-storage/src/triggers.rs'),
  'utf8',
);

function triggerEnumArms(source: string, name: string): string[] {
  const marker = `impl ${name} {`;
  const start = source.indexOf(marker);
  if (start === -1) {
    throw new Error(`missing Rust enum ${name}`);
  }
  const end = source.indexOf('\n}', start);
  const section = source.slice(start, end === -1 ? undefined : end);
  return [...section.matchAll(/Self::[A-Za-z0-9]+ => "([a-z_]+)"/g)].map((entry) => entry[1]!);
}

function triggerConst(source: string, name: string): number {
  const match = new RegExp(`pub const ${name}: [a-z0-9]+ = ([0-9_ *]+);`).exec(source);
  if (!match) {
    throw new Error(`missing Rust constant ${name}`);
  }
  return match[1]!.split('*').reduce((product, part) => {
    const cleaned = part.trim().replaceAll('_', '');
    if (!/^\d+$/.test(cleaned)) {
      throw new Error(`unsupported Rust constant expression for ${name}`);
    }
    return product * Number(cleaned);
  }, 1);
}

const CANARY = 'canary-scheduler-content-secret-3f8a';

function validTriggerA(): SchedulerTrigger {
  return {
    trigger_id: 'trigger-a',
    kind: 'recurring',
    state: 'enabled',
    missed_policy: 'skip',
    timezone: 'Europe/Berlin',
    local_date: null,
    local_time: '03:30',
    interval_seconds: null,
    window: { start_minute: 180, end_minute: 300 },
    budget: { tokens_spent: 2_500, total_tokens: 10_000, tokens_per_firing: 2_500 },
    deadline_seconds: 900,
    last_slot: 1_767_999_000,
    version: 3,
    actor: 'owner',
    created_at: 1_767_990_000,
    updated_at: 1_767_999_000,
    plan: {
      state: 'enabled',
      outcome: 'would_fire',
      scheduled_slot: 1_768_002_000,
      due_slots: 1,
    },
    firings: [
      {
        scheduled_slot: 1_767_993_000,
        outcome: 'fired',
        task_id: 'trigger:12:project-test:trigger-a:1767993000',
        debit_tokens: 2_500,
        recorded_at: 1_767_993_005,
      },
      {
        scheduled_slot: 1_767_996_000,
        outcome: 'refused_budget',
        task_id: null,
        debit_tokens: 0,
        recorded_at: 1_767_996_010,
      },
    ],
    firings_truncated: false,
  };
}

function validTriggerB(): SchedulerTrigger {
  return {
    trigger_id: 'trigger-b',
    kind: 'one_time',
    state: 'disabled',
    missed_policy: 'coalesce_one',
    timezone: 'UTC',
    local_date: '2026-01-12',
    local_time: '12:00',
    interval_seconds: null,
    window: null,
    budget: null,
    deadline_seconds: null,
    last_slot: null,
    version: 1,
    actor: null,
    created_at: 1_768_000_000,
    updated_at: 1_768_000_000,
    plan: { state: 'disabled', outcome: 'disabled', scheduled_slot: null, due_slots: 0 },
    firings: [],
    firings_truncated: false,
  };
}

function validTriggerC(): SchedulerTrigger {
  return {
    trigger_id: 'trigger-c',
    kind: 'interval',
    state: 'cancelled',
    missed_policy: 'coalesce_one',
    timezone: 'UTC',
    local_date: null,
    local_time: null,
    interval_seconds: 604_800,
    window: null,
    budget: null,
    deadline_seconds: null,
    last_slot: null,
    version: 2,
    actor: 'bot',
    created_at: 1_767_999_000,
    updated_at: 1_767_999_500,
    plan: { state: 'cancelled', outcome: 'cancelled', scheduled_slot: null, due_slots: 0 },
    firings: [],
    firings_truncated: false,
  };
}

function validModel(): SchedulerReadModel {
  return {
    schema_version: 1,
    project_id: 'project-test',
    captured_at: 1_768_004_000,
    triggers: [validTriggerA(), validTriggerB(), validTriggerC()],
    triggers_truncated: false,
  };
}

const FAIL = { ok: false as const, label: SCHEDULER_PAYLOAD_INVALID };

describe('scheduler view contract binding', () => {
  it('binds the trigger vocabulary orders to the WP05 storage enums', () => {
    const kinds = triggerEnumArms(triggersSource, 'TriggerKind');
    const states = triggerEnumArms(triggersSource, 'TriggerState');
    const missedPolicies = triggerEnumArms(triggersSource, 'MissedPolicy');
    const outcomes = triggerEnumArms(triggersSource, 'TriggerOutcome');
    const planOutcomes = triggerEnumArms(triggersSource, 'TriggerPlanOutcome');

    expect(kinds).toEqual(['one_time', 'interval', 'recurring']);
    expect([...SCHEDULER_KIND_ORDER]).toEqual(kinds);
    expect(states).toEqual(['disabled', 'enabled', 'cancelled']);
    expect([...SCHEDULER_STATE_ORDER]).toEqual(states);
    expect(missedPolicies).toEqual(['skip', 'coalesce_one']);
    expect([...SCHEDULER_MISSED_POLICY_ORDER]).toEqual(missedPolicies);
    expect(outcomes).toEqual([
      'fired',
      'fired_coalesced',
      'skipped_missed',
      'skipped_outside_window',
      'skipped_deadline_passed',
      'skipped_nonexistent_time',
      'refused_budget',
    ]);
    expect([...SCHEDULER_OUTCOME_ORDER]).toEqual(outcomes);
    expect(planOutcomes).toEqual([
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
    ]);
    expect([...SCHEDULER_PLAN_OUTCOME_ORDER]).toEqual(planOutcomes);
  });

  it('binds the WP05 storage constants and records the UI-defined vocabulary', () => {
    expect(triggerConst(triggersSource, 'MAX_TRIGGER_ID_CHARS')).toBe(
      SCHEDULER_TRIGGER_ID_MAX_CHARS,
    );
    expect(triggerConst(triggersSource, 'MAX_TRIGGER_TIMEZONE_CHARS')).toBe(
      SCHEDULER_TIMEZONE_MAX_CHARS,
    );
    expect(triggerConst(triggersSource, 'MAX_TRIGGER_ACTOR_CHARS')).toBe(SCHEDULER_ACTOR_MAX_CHARS);
    expect(triggerConst(triggersSource, 'MIN_TRIGGER_INTERVAL_SECONDS')).toBe(
      SCHEDULER_MIN_INTERVAL_SECONDS,
    );
    expect(triggerConst(triggersSource, 'MAX_TRIGGER_INTERVAL_SECONDS')).toBe(
      SCHEDULER_MAX_INTERVAL_SECONDS,
    );
    expect(triggerConst(triggersSource, 'MAX_TRIGGER_DEADLINE_SECONDS')).toBe(
      SCHEDULER_MAX_DEADLINE_SECONDS,
    );
    expect(triggerConst(triggersSource, 'MAX_TRIGGER_BUDGET_TOKENS')).toBe(
      SCHEDULER_MAX_BUDGET_TOKENS,
    );
    expect(triggerConst(triggersSource, 'MAX_TRIGGER_HISTORY')).toBe(SCHEDULER_MAX_FIRINGS);

    expect(SCHEDULER_MAX_TRIGGERS).toBe(16);
    expect(SCHEDULER_MAX_FIRINGS).toBe(64);
    expect(SCHEDULER_TRIGGER_ID_MAX_CHARS).toBe(64);
    expect(SCHEDULER_TIMEZONE_MAX_CHARS).toBe(64);
    expect(SCHEDULER_ACTOR_MAX_CHARS).toBe(128);
    expect(SCHEDULER_TASK_ID_MAX_CHARS).toBe(256);
    expect(SCHEDULER_PROJECT_TOKEN_MAX_CHARS).toBe(128);
    expect(SCHEDULER_MIN_INTERVAL_SECONDS).toBe(60);
    expect(SCHEDULER_MAX_INTERVAL_SECONDS).toBe(31_622_400);
    expect(SCHEDULER_MAX_DEADLINE_SECONDS).toBe(31_622_400);
    expect(SCHEDULER_MAX_BUDGET_TOKENS).toBe(1_000_000_000_000);
    expect(SCHEDULER_VERSION_MAX).toBe(4_294_967_295);
    expect(SCHEDULER_WINDOW_MAX_MINUTES).toBe(1440);
    expect(SCHEDULER_UNIX_SECONDS_MAX).toBe(8_640_000_000_000);
    expect(SCHEDULER_VIEW_CONTRACT_VERSION).toBe(1);
    expect(SCHEDULER_PAYLOAD_INVALID).toBe('interface_scheduler_payload');

    const labelSets = [
      [SCHEDULER_KIND_LABELS, SCHEDULER_KIND_ORDER],
      [SCHEDULER_STATE_LABELS, SCHEDULER_STATE_ORDER],
      [SCHEDULER_MISSED_POLICY_LABELS, SCHEDULER_MISSED_POLICY_ORDER],
      [SCHEDULER_OUTCOME_LABELS, SCHEDULER_OUTCOME_ORDER],
      [SCHEDULER_PLAN_OUTCOME_LABELS, SCHEDULER_PLAN_OUTCOME_ORDER],
    ] as const;
    for (const [labels, order] of labelSets) {
      expect(Object.keys(labels).sort()).toEqual([...order].sort());
      for (const key of order) {
        expect((labels as Record<string, string>)[key]!.length).toBeGreaterThan(0);
      }
    }
    for (const icons of [
      SCHEDULER_KIND_ICONS,
      SCHEDULER_STATE_ICONS,
      SCHEDULER_OUTCOME_ICONS,
      SCHEDULER_PLAN_OUTCOME_ICONS,
    ]) {
      for (const icon of Object.values(icons)) {
        expect(icon.startsWith('ph-')).toBe(true);
      }
    }
  });

  it('records the exact UI-defined label and icon vocabulary', () => {
    expect(SCHEDULER_KIND_LABELS).toEqual({
      one_time: 'One-time',
      interval: 'Interval',
      recurring: 'Recurring',
    });
    expect(SCHEDULER_KIND_ICONS).toEqual({
      one_time: 'ph-calendar-blank',
      interval: 'ph-timer',
      recurring: 'ph-arrows-clockwise',
    });
    expect(SCHEDULER_STATE_LABELS).toEqual({
      disabled: 'Disabled',
      enabled: 'Enabled',
      cancelled: 'Cancelled',
    });
    expect(SCHEDULER_STATE_ICONS).toEqual({
      disabled: 'ph-pause',
      enabled: 'ph-play',
      cancelled: 'ph-prohibit',
    });
    expect(SCHEDULER_MISSED_POLICY_LABELS).toEqual({
      skip: 'Skip',
      coalesce_one: 'Coalesce into one',
    });
    expect(SCHEDULER_OUTCOME_LABELS).toEqual({
      fired: 'Fired',
      fired_coalesced: 'Fired (coalesced)',
      skipped_missed: 'Skipped (missed)',
      skipped_outside_window: 'Skipped (outside window)',
      skipped_deadline_passed: 'Skipped (deadline passed)',
      skipped_nonexistent_time: 'Skipped (nonexistent local time)',
      refused_budget: 'Refused (budget)',
    });
    expect(SCHEDULER_OUTCOME_ICONS).toEqual({
      fired: 'ph-play',
      fired_coalesced: 'ph-arrows-clockwise',
      skipped_missed: 'ph-skip-forward',
      skipped_outside_window: 'ph-clock',
      skipped_deadline_passed: 'ph-hourglass',
      skipped_nonexistent_time: 'ph-question',
      refused_budget: 'ph-warning-circle',
    });
    expect(SCHEDULER_PLAN_OUTCOME_LABELS).toEqual({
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
    });
    expect(SCHEDULER_PLAN_OUTCOME_ICONS).toEqual({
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
    });
  });
});

describe('scheduler read model validation', () => {
  it('accepts a valid payload and returns normalized values', () => {
    const parsed = parseSchedulerReadModel(validModel());
    expect(parsed.ok).toBe(true);
    if (parsed.ok) {
      expect(parsed.value.triggers).toHaveLength(3);
      expect(parsed.value.triggers.map((trigger) => trigger.trigger_id)).toEqual([
        'trigger-a',
        'trigger-b',
        'trigger-c',
      ]);
      expect(parsed.value.triggers_truncated).toBe(false);
      expect(parsed.value.triggers[0]!.firings).toHaveLength(2);
    }
  });

  it('accepts an empty trigger list and optional window and budget objects as null', () => {
    const empty: SchedulerReadModel = {
      schema_version: 1,
      project_id: 'project-test',
      captured_at: 1_768_004_000,
      triggers: [],
      triggers_truncated: false,
    };
    expect(parseSchedulerReadModel(empty).ok).toBe(true);
    const noOptionals = validModel();
    noOptionals.triggers[0]!.window = null;
    noOptionals.triggers[0]!.budget = null;
    noOptionals.triggers[0]!.deadline_seconds = null;
    noOptionals.triggers[0]!.actor = null;
    noOptionals.triggers[0]!.last_slot = null;
    expect(parseSchedulerReadModel(noOptionals).ok).toBe(true);
  });

  it('fails closed on malformed top-level shapes, reserved global and unsafe values', () => {
    expect(parseSchedulerReadModel(null)).toEqual(FAIL);
    expect(parseSchedulerReadModel([])).toEqual(FAIL);
    expect(parseSchedulerReadModel({ ...validModel(), schema_version: 2 })).toEqual(FAIL);
    expect(parseSchedulerReadModel({ ...validModel(), schema_version: '1' })).toEqual(FAIL);
    expect(parseSchedulerReadModel({ ...validModel(), project_id: 'global' })).toEqual(FAIL);
    expect(parseSchedulerReadModel({ ...validModel(), project_id: '' })).toEqual(FAIL);
    expect(parseSchedulerReadModel({ ...validModel(), project_id: 'project/a' })).toEqual(FAIL);
    expect(
      parseSchedulerReadModel({
        ...validModel(),
        project_id: 'x'.repeat(SCHEDULER_PROJECT_TOKEN_MAX_CHARS + 1),
      }),
    ).toEqual(FAIL);
    expect(parseSchedulerReadModel({ ...validModel(), captured_at: -1 })).toEqual(FAIL);
    expect(parseSchedulerReadModel({ ...validModel(), captured_at: 1.5 })).toEqual(FAIL);
    expect(
      parseSchedulerReadModel({ ...validModel(), captured_at: SCHEDULER_UNIX_SECONDS_MAX + 1 }),
    ).toEqual(FAIL);
    expect(
      parseSchedulerReadModel({ ...validModel(), captured_at: Number.MAX_SAFE_INTEGER }),
    ).toEqual(FAIL);
    const missingKey = validModel() as unknown as Record<string, unknown>;
    delete missingKey.captured_at;
    expect(parseSchedulerReadModel(missingKey)).toEqual(FAIL);
    expect(parseSchedulerReadModel({ ...validModel(), extra: true })).toEqual(FAIL);
    expect(parseSchedulerReadModel({ ...validModel(), triggers: 'none' })).toEqual(FAIL);
    expect(parseSchedulerReadModel({ ...validModel(), triggers_truncated: 'false' })).toEqual(FAIL);
    expect(parseSchedulerReadModel({ ...validModel(), triggers_truncated: true })).toEqual(FAIL);
    const fifteen: SchedulerReadModel = {
      ...validModel(),
      triggers: Array.from({ length: SCHEDULER_MAX_TRIGGERS - 1 }, (_, index) => {
        const trigger = validTriggerB();
        trigger.trigger_id = `trigger-${String(index).padStart(2, '0')}`;
        return trigger;
      }),
      triggers_truncated: true,
    };
    expect(parseSchedulerReadModel(fifteen)).toEqual(FAIL);
    const seventeen = validModel();
    seventeen.triggers = Array.from({ length: SCHEDULER_MAX_TRIGGERS + 1 }, (_, index) => {
      const trigger = validTriggerB();
      trigger.trigger_id = `trigger-${String(index).padStart(2, '0')}`;
      return trigger;
    });
    expect(parseSchedulerReadModel(seventeen)).toEqual(FAIL);
  });

  it('fails closed on malformed trigger rows and kind-specific presence rules', () => {
    const badTrigger = (mutate: (trigger: Record<string, unknown>) => void) => {
      const model = validModel() as unknown as { triggers: Record<string, unknown>[] };
      mutate(model.triggers[0]!);
      expect(parseSchedulerReadModel(model)).toEqual(FAIL);
    };
    badTrigger((trigger) => {
      delete trigger.kind;
    });
    badTrigger((trigger) => {
      trigger.extra = true;
    });
    badTrigger((trigger) => {
      trigger.trigger_id = '';
    });
    badTrigger((trigger) => {
      trigger.trigger_id = 'bad trigger';
    });
    badTrigger((trigger) => {
      trigger.trigger_id = 'x'.repeat(SCHEDULER_TRIGGER_ID_MAX_CHARS + 1);
    });
    badTrigger((trigger) => {
      trigger.kind = 'invented';
    });
    badTrigger((trigger) => {
      trigger.state = 'invented';
    });
    badTrigger((trigger) => {
      trigger.missed_policy = 'invented';
    });
    badTrigger((trigger) => {
      trigger.timezone = '';
    });
    badTrigger((trigger) => {
      trigger.timezone = 'Europe Berlin';
    });
    badTrigger((trigger) => {
      trigger.timezone = 'x'.repeat(SCHEDULER_TIMEZONE_MAX_CHARS + 1);
    });
    badTrigger((trigger) => {
      trigger.local_time = '24:00';
    });
    badTrigger((trigger) => {
      trigger.local_time = '12:60';
    });
    badTrigger((trigger) => {
      trigger.local_time = '9:00';
    });
    badTrigger((trigger) => {
      trigger.version = 0;
    });
    badTrigger((trigger) => {
      trigger.version = SCHEDULER_VERSION_MAX + 1;
    });
    badTrigger((trigger) => {
      trigger.version = 1.5;
    });
    badTrigger((trigger) => {
      trigger.actor = '';
    });
    badTrigger((trigger) => {
      trigger.actor = 'bad actor';
    });
    badTrigger((trigger) => {
      trigger.actor = 'a@b';
    });
    badTrigger((trigger) => {
      trigger.actor = 'x'.repeat(SCHEDULER_ACTOR_MAX_CHARS + 1);
    });
    badTrigger((trigger) => {
      trigger.last_slot = 1_768_004_001;
    });
    badTrigger((trigger) => {
      trigger.last_slot = -1;
    });
    badTrigger((trigger) => {
      trigger.created_at = 1_768_004_001;
    });
    badTrigger((trigger) => {
      trigger.updated_at = 1_768_004_001;
    });
    badTrigger((trigger) => {
      trigger.created_at = 1_767_999_500;
      trigger.updated_at = 1_767_999_000;
    });
    badTrigger((trigger) => {
      trigger.created_at = 'now';
    });
    badTrigger((trigger) => {
      trigger.state = 'cancelled';
    });
    badTrigger((trigger) => {
      trigger.plan = { ...(trigger.plan as Record<string, unknown>), state: 'published' };
    });

    const badKind = (mutate: (trigger: SchedulerTrigger) => void) => {
      const model = validModel();
      mutate(model.triggers[0]!);
      expect(parseSchedulerReadModel(model)).toEqual(FAIL);
    };
    // recurring rules
    badKind((trigger) => {
      trigger.local_date = '2026-01-12';
    });
    badKind((trigger) => {
      trigger.interval_seconds = 120;
    });
    badKind((trigger) => {
      trigger.local_time = null;
    });
    // one_time rules
    const badOneTime = (mutate: (trigger: SchedulerTrigger) => void) => {
      const model = validModel();
      mutate(model.triggers[1]!);
      expect(parseSchedulerReadModel(model)).toEqual(FAIL);
    };
    badOneTime((trigger) => {
      trigger.local_date = null;
    });
    badOneTime((trigger) => {
      trigger.local_time = null;
    });
    badOneTime((trigger) => {
      trigger.interval_seconds = 120;
    });
    badOneTime((trigger) => {
      trigger.local_date = '2026-02-30';
    });
    badOneTime((trigger) => {
      trigger.local_date = '2026-13-01';
    });
    badOneTime((trigger) => {
      trigger.local_date = '2026-1-01';
    });
    badOneTime((trigger) => {
      trigger.local_time = '12:0';
    });
    // interval rules
    const badInterval = (mutate: (trigger: SchedulerTrigger) => void) => {
      const model = validModel();
      mutate(model.triggers[2]!);
      expect(parseSchedulerReadModel(model)).toEqual(FAIL);
    };
    badInterval((trigger) => {
      trigger.local_date = '2026-01-12';
    });
    badInterval((trigger) => {
      trigger.local_time = '12:00';
    });
    badInterval((trigger) => {
      trigger.interval_seconds = null;
    });
    badInterval((trigger) => {
      trigger.interval_seconds = SCHEDULER_MIN_INTERVAL_SECONDS - 1;
    });
    badInterval((trigger) => {
      trigger.interval_seconds = SCHEDULER_MAX_INTERVAL_SECONDS + 1;
    });

    const ordered = validModel();
    ordered.triggers = [ordered.triggers[1]!, ordered.triggers[0]!, ordered.triggers[2]!];
    expect(parseSchedulerReadModel(ordered)).toEqual(FAIL);
    const duplicate = validModel();
    duplicate.triggers = [duplicate.triggers[0]!, duplicate.triggers[0]!, duplicate.triggers[2]!];
    expect(parseSchedulerReadModel(duplicate)).toEqual(FAIL);
  });

  it('fails closed on malformed window, budget and deadline fields', () => {
    const badField = (mutate: (trigger: Record<string, unknown>) => void) => {
      const model = validModel() as unknown as { triggers: Record<string, unknown>[] };
      mutate(model.triggers[0]!);
      expect(parseSchedulerReadModel(model)).toEqual(FAIL);
    };
    badField((trigger) => {
      (trigger.window as Record<string, unknown>).extra = true;
    });
    badField((trigger) => {
      delete (trigger.window as Record<string, unknown>).start_minute;
    });
    badField((trigger) => {
      (trigger.window as Record<string, unknown>).start_minute = -1;
    });
    badField((trigger) => {
      (trigger.window as Record<string, unknown>).end_minute = SCHEDULER_WINDOW_MAX_MINUTES + 1;
    });
    badField((trigger) => {
      (trigger.window as Record<string, unknown>).end_minute = 180;
    });
    badField((trigger) => {
      (trigger.window as Record<string, unknown>).start_minute = 1.5;
    });
    badField((trigger) => {
      trigger.window = 'window';
    });
    badField((trigger) => {
      (trigger.budget as Record<string, unknown>).extra = true;
    });
    badField((trigger) => {
      delete (trigger.budget as Record<string, unknown>).tokens_spent;
    });
    badField((trigger) => {
      (trigger.budget as Record<string, unknown>).tokens_per_firing = 0;
    });
    badField((trigger) => {
      (trigger.budget as Record<string, unknown>).tokens_per_firing = 10_001;
    });
    badField((trigger) => {
      (trigger.budget as Record<string, unknown>).tokens_spent = 10_001;
    });
    badField((trigger) => {
      (trigger.budget as Record<string, unknown>).tokens_spent = -1;
    });
    badField((trigger) => {
      (trigger.budget as Record<string, unknown>).tokens_per_firing = 1.5;
    });
    badField((trigger) => {
      trigger.budget = 'budget';
    });
    badField((trigger) => {
      trigger.deadline_seconds = -1;
    });
    badField((trigger) => {
      trigger.deadline_seconds = SCHEDULER_MAX_DEADLINE_SECONDS + 1;
    });
    badField((trigger) => {
      trigger.deadline_seconds = 1.5;
    });

    const edge = validModel();
    edge.triggers[0]!.window = { start_minute: 0, end_minute: SCHEDULER_WINDOW_MAX_MINUTES };
    edge.triggers[0]!.budget = {
      tokens_spent: 1_000_000_000_000,
      total_tokens: 1_000_000_000_000,
      tokens_per_firing: 1,
    };
    edge.triggers[0]!.deadline_seconds = 0;
    edge.triggers[0]!.version = SCHEDULER_VERSION_MAX;
    expect(parseSchedulerReadModel(edge).ok).toBe(true);
  });

  it('fails closed on violated plan invariants', () => {
    const badPlan = (mutate: (plan: Record<string, unknown>) => void, index = 0) => {
      const model = validModel() as unknown as { triggers: Record<string, unknown>[] };
      mutate(model.triggers[index]!.plan as Record<string, unknown>);
      expect(parseSchedulerReadModel(model)).toEqual(FAIL);
    };
    badPlan((plan) => {
      delete plan.due_slots;
    });
    badPlan((plan) => {
      plan.extra = true;
    });
    badPlan((plan) => {
      plan.state = 'cancelled';
    });
    badPlan((plan) => {
      plan.state = 'invented';
    });
    badPlan((plan) => {
      plan.outcome = 'invented';
    });
    badPlan((plan) => {
      plan.outcome = 'disabled';
    });
    badPlan((plan) => {
      plan.outcome = 'cancelled';
    });
    badPlan((plan) => {
      plan.scheduled_slot = null;
    });
    badPlan((plan) => {
      plan.scheduled_slot = 1_768_004_001;
    });
    badPlan((plan) => {
      plan.scheduled_slot = -1;
    });
    badPlan((plan) => {
      plan.due_slots = 0;
    });
    badPlan((plan) => {
      plan.due_slots = 1.5;
    });
    badPlan((plan) => {
      plan.due_slots = SCHEDULER_VERSION_MAX + 1;
    });
    // disabled state cannot carry a scheduled slot or enabled outcomes
    badPlan((plan) => {
      plan.outcome = 'would_fire';
      plan.scheduled_slot = 1_768_002_000;
      plan.due_slots = 1;
    }, 1);
    badPlan((plan) => {
      plan.scheduled_slot = 1_768_002_000;
    }, 1);
    badPlan((plan) => {
      plan.due_slots = 1;
    }, 1);
    // cancelled state cannot carry a scheduled slot or enabled outcomes
    badPlan((plan) => {
      plan.outcome = 'no_due';
    }, 2);
    badPlan((plan) => {
      plan.scheduled_slot = 1_768_002_000;
    }, 2);
    // no_due is slotless and cannot carry due slots
    badPlan((plan) => {
      plan.outcome = 'no_due';
      plan.scheduled_slot = 1_768_002_000;
      plan.due_slots = 0;
    });
    badPlan((plan) => {
      plan.outcome = 'no_due';
      plan.scheduled_slot = null;
      plan.due_slots = 1;
    });

    const noDue = validModel();
    noDue.triggers[0]!.plan = {
      state: 'enabled',
      outcome: 'no_due',
      scheduled_slot: null,
      due_slots: 0,
    };
    expect(parseSchedulerReadModel(noDue).ok).toBe(true);
  });

  it('fails closed on malformed firing rows, duplicates and out-of-order slots', () => {
    const badFiring = (mutate: (firing: Record<string, unknown>) => void) => {
      const model = validModel() as unknown as {
        triggers: { firings: Record<string, unknown>[] }[];
      };
      mutate(model.triggers[0]!.firings[0]!);
      expect(parseSchedulerReadModel(model)).toEqual(FAIL);
    };
    badFiring((firing) => {
      delete firing.recorded_at;
    });
    badFiring((firing) => {
      firing.extra = true;
    });
    badFiring((firing) => {
      firing.scheduled_slot = 1_768_004_001;
    });
    badFiring((firing) => {
      firing.scheduled_slot = -1;
    });
    badFiring((firing) => {
      firing.scheduled_slot = 1.5;
    });
    badFiring((firing) => {
      firing.outcome = 'invented';
    });
    badFiring((firing) => {
      firing.task_id = null;
    });
    badFiring((firing) => {
      firing.task_id = 'bad task';
    });
    badFiring((firing) => {
      firing.task_id = 'bad/task';
    });
    badFiring((firing) => {
      firing.task_id = 'x'.repeat(SCHEDULER_TASK_ID_MAX_CHARS + 1);
    });
    badFiring((firing) => {
      firing.debit_tokens = -1;
    });
    badFiring((firing) => {
      firing.debit_tokens = SCHEDULER_MAX_BUDGET_TOKENS + 1;
    });
    badFiring((firing) => {
      firing.debit_tokens = 1.5;
    });
    badFiring((firing) => {
      firing.recorded_at = 1_768_004_001;
    });
    badFiring((firing) => {
      firing.recorded_at = 1_767_993_000 - 1;
    });
    badFiring((firing) => {
      firing.recorded_at = 'now';
    });

    const badSkippedTask = validModel() as unknown as {
      triggers: { firings: Record<string, unknown>[] }[];
    };
    badSkippedTask.triggers[0]!.firings[1]!.task_id = 'task-should-be-null';
    expect(parseSchedulerReadModel(badSkippedTask)).toEqual(FAIL);

    const unordered = validModel();
    unordered.triggers[0]!.firings = [
      unordered.triggers[0]!.firings[1]!,
      unordered.triggers[0]!.firings[0]!,
    ];
    expect(parseSchedulerReadModel(unordered)).toEqual(FAIL);
    const duplicate = validModel();
    duplicate.triggers[0]!.firings = [
      duplicate.triggers[0]!.firings[0]!,
      duplicate.triggers[0]!.firings[0]!,
    ];
    expect(parseSchedulerReadModel(duplicate)).toEqual(FAIL);
  });

  it('enforces the trigger and firing truncation rules', () => {
    const fullTriggers = validModel();
    fullTriggers.triggers = Array.from({ length: SCHEDULER_MAX_TRIGGERS }, (_, index) => {
      const trigger = validTriggerB();
      trigger.trigger_id = `trigger-${String(index).padStart(2, '0')}`;
      return trigger;
    });
    fullTriggers.triggers_truncated = true;
    expect(parseSchedulerReadModel(fullTriggers).ok).toBe(true);
    const wrongTriggerFlag = validModel();
    wrongTriggerFlag.triggers = fullTriggers.triggers;
    wrongTriggerFlag.triggers_truncated = false;
    expect(parseSchedulerReadModel(wrongTriggerFlag)).toEqual(FAIL);

    const fullFirings = validModel();
    fullFirings.triggers[0]!.firings = Array.from({ length: SCHEDULER_MAX_FIRINGS }, (_, index) => {
      const slot = 1_767_900_000 + index * 100;
      return {
        scheduled_slot: slot,
        outcome: 'skipped_missed' as const,
        task_id: null,
        debit_tokens: 0,
        recorded_at: slot + 5,
      };
    });
    fullFirings.triggers[0]!.firings_truncated = true;
    expect(parseSchedulerReadModel(fullFirings).ok).toBe(true);
    const wrongFlag = validModel();
    wrongFlag.triggers[0]!.firings = [...fullFirings.triggers[0]!.firings];
    wrongFlag.triggers[0]!.firings_truncated = false;
    expect(parseSchedulerReadModel(wrongFlag)).toEqual(FAIL);
    const shortWithTrue = validModel();
    shortWithTrue.triggers[0]!.firings_truncated = true;
    expect(parseSchedulerReadModel(shortWithTrue)).toEqual(FAIL);
    const tooMany = validModel();
    tooMany.triggers[0]!.firings = [
      ...fullFirings.triggers[0]!.firings,
      {
        scheduled_slot: 1_767_900_000 + SCHEDULER_MAX_FIRINGS * 100,
        outcome: 'skipped_missed',
        task_id: null,
        debit_tokens: 0,
        recorded_at: 1_767_900_000 + SCHEDULER_MAX_FIRINGS * 100 + 5,
      },
    ];
    expect(parseSchedulerReadModel(tooMany)).toEqual(FAIL);
  });

  it('rejects control characters in string fields without echoing the value', () => {
    const controlCanary = 'canary-control-5d2e';
    const expectRejected = (mutate: (model: Record<string, unknown>) => void) => {
      const model = validModel() as unknown as Record<string, unknown>;
      mutate(model);
      const result = parseSchedulerReadModel(model);
      expect(result).toEqual(FAIL);
      expect(JSON.stringify(result)).not.toContain(controlCanary);
    };
    for (const control of ['\u0000', '\u0001', '\n']) {
      expectRejected((model) => {
        const trigger = (model.triggers as Record<string, unknown>[])[0]!;
        trigger.trigger_id = `trigger${control}${controlCanary}`;
      });
      expectRejected((model) => {
        const trigger = (model.triggers as Record<string, unknown>[])[0]!;
        trigger.timezone = `UTC${control}${controlCanary}`;
      });
      expectRejected((model) => {
        const trigger = (model.triggers as Record<string, unknown>[])[0]!;
        trigger.actor = `owner${control}${controlCanary}`;
      });
      expectRejected((model) => {
        const triggers = model.triggers as { firings: Record<string, unknown>[] }[];
        triggers[0]!.firings[0]!.task_id = `task${control}${controlCanary}`;
      });
      expectRejected((model) => {
        const trigger = (model.triggers as Record<string, unknown>[])[1]!;
        trigger.local_date = `2026-01-12${control}${controlCanary}`;
      });
      expectRejected((model) => {
        const trigger = (model.triggers as Record<string, unknown>[])[1]!;
        trigger.local_time = `12:00${control}${controlCanary}`;
      });
    }
  });

  it('refuses template and secret-shaped extra keys without echoing the canary', () => {
    for (const forbiddenKey of [
      'template',
      'prompt',
      'goal',
      'instructions',
      'content',
      'output',
      'reasoning',
      'message',
      'secret',
      'token',
    ]) {
      const atTop = { ...validModel(), [forbiddenKey]: CANARY };
      const topResult = parseSchedulerReadModel(atTop);
      expect(topResult).toEqual(FAIL);
      expect(JSON.stringify(topResult)).not.toContain(CANARY);

      const atTrigger = validModel() as unknown as Record<string, unknown>;
      (atTrigger.triggers as Record<string, unknown>[])[0]![forbiddenKey] = CANARY;
      const triggerResult = parseSchedulerReadModel(atTrigger);
      expect(triggerResult).toEqual(FAIL);
      expect(JSON.stringify(triggerResult)).not.toContain(CANARY);

      const atPlan = validModel() as unknown as Record<string, unknown>;
      const planTriggers = atPlan.triggers as { plan: Record<string, unknown> }[];
      planTriggers[0]!.plan[forbiddenKey] = CANARY;
      const planResult = parseSchedulerReadModel(atPlan);
      expect(planResult).toEqual(FAIL);
      expect(JSON.stringify(planResult)).not.toContain(CANARY);

      const atFiring = validModel() as unknown as Record<string, unknown>;
      const firingTriggers = atFiring.triggers as { firings: Record<string, unknown>[] }[];
      firingTriggers[0]!.firings[0]![forbiddenKey] = CANARY;
      const firingResult = parseSchedulerReadModel(atFiring);
      expect(firingResult).toEqual(FAIL);
      expect(JSON.stringify(firingResult)).not.toContain(CANARY);

      const atWindow = validModel() as unknown as Record<string, unknown>;
      const windowTriggers = atWindow.triggers as { window: Record<string, unknown> }[];
      windowTriggers[0]!.window[forbiddenKey] = CANARY;
      const windowResult = parseSchedulerReadModel(atWindow);
      expect(windowResult).toEqual(FAIL);
      expect(JSON.stringify(windowResult)).not.toContain(CANARY);

      const atBudget = validModel() as unknown as Record<string, unknown>;
      const budgetTriggers = atBudget.triggers as { budget: Record<string, unknown> }[];
      budgetTriggers[0]!.budget[forbiddenKey] = CANARY;
      const budgetResult = parseSchedulerReadModel(atBudget);
      expect(budgetResult).toEqual(FAIL);
      expect(JSON.stringify(budgetResult)).not.toContain(CANARY);
    }
  });
});

describe('scheduler view model', () => {
  it('derives trigger rows, schedule facts, plans and firings', () => {
    const parsed = parseSchedulerReadModel(validModel());
    expect(parsed.ok).toBe(true);
    if (!parsed.ok) {
      return;
    }
    const view = buildSchedulerView(parsed.value);
    expect(view.capturedAt).toBe(1_768_004_000);
    expect(view.triggerCount).toBe(3);
    expect(view.triggerCountText).toBe('3 recorded triggers');
    expect(view.triggersTruncated).toBe(false);
    expect(view.triggers.map((trigger) => trigger.triggerId)).toEqual([
      'trigger-a',
      'trigger-b',
      'trigger-c',
    ]);

    const triggerA = view.triggers[0]!;
    expect(triggerA).toMatchObject({
      kind: 'recurring',
      kindLabel: 'Recurring',
      state: 'enabled',
      stateLabel: 'Enabled',
      missedPolicy: 'skip',
      missedPolicyLabel: 'Skip',
      timezone: 'Europe/Berlin',
      localDateText: 'Not recorded.',
      localTimeText: '03:30',
      intervalText: 'Not recorded.',
      windowText: '180–300 minutes',
      deadlineText: '900 seconds',
      budgetTotalText: '10000 tokens',
      budgetPerFiringText: '2500 tokens',
      budgetSpentText: '2500 tokens',
      version: 3,
      actorText: 'owner',
      createdText: '2026-01-09 20:20 UTC',
      updatedText: '2026-01-09 22:50 UTC',
      lastSlotText: '2026-01-09 22:50 UTC',
      firingsTruncated: false,
    });
    expect(triggerA.kindIcon.startsWith('ph-')).toBe(true);
    expect(triggerA.stateIcon.startsWith('ph-')).toBe(true);
    expect(triggerA.plan).toMatchObject({
      outcome: 'would_fire',
      outcomeLabel: 'Would fire',
      scheduledSlot: 1_768_002_000,
      scheduledSlotText: '2026-01-09 23:40 UTC',
      dueSlots: 1,
      dueSlotsText: '1 due slot',
    });
    expect(triggerA.plan.outcomeIcon.startsWith('ph-')).toBe(true);
    expect(triggerA.firings).toHaveLength(2);
    expect(triggerA.firings[0]).toMatchObject({
      scheduledSlot: 1_767_993_000,
      scheduledSlotText: '2026-01-09 21:10 UTC',
      outcome: 'fired',
      outcomeLabel: 'Fired',
      taskId: 'trigger:12:project-test:trigger-a:1767993000',
      taskIdText: 'trigger:12:project-test:trigger-a:1767993000',
      debitTokens: 2_500,
      debitText: '2500 tokens',
      recordedAtText: '2026-01-09 21:10 UTC',
    });
    expect(triggerA.firings[0]!.outcomeIcon.startsWith('ph-')).toBe(true);
    expect(triggerA.firings[1]).toMatchObject({
      outcome: 'refused_budget',
      outcomeLabel: 'Refused (budget)',
      taskId: null,
      taskIdText: 'None',
      debitTokens: 0,
      debitText: '0 tokens',
    });

    const triggerB = view.triggers[1]!;
    expect(triggerB.stateLabel).toBe('Disabled');
    expect(triggerB.kindLabel).toBe('One-time');
    expect(triggerB.missedPolicyLabel).toBe('Coalesce into one');
    expect(triggerB.localDateText).toBe('2026-01-12');
    expect(triggerB.localTimeText).toBe('12:00');
    expect(triggerB.intervalText).toBe('Not recorded.');
    expect(triggerB.windowText).toBe('Not recorded.');
    expect(triggerB.deadlineText).toBe('Not recorded.');
    expect(triggerB.budgetTotalText).toBe('Not recorded.');
    expect(triggerB.budgetPerFiringText).toBe('Not recorded.');
    expect(triggerB.budgetSpentText).toBe('Not recorded.');
    expect(triggerB.actorText).toBe('None');
    expect(triggerB.lastSlotText).toBe('No slot processed yet.');
    expect(triggerB.plan).toMatchObject({
      outcome: 'disabled',
      outcomeLabel: 'Disabled',
      scheduledSlotText: 'None',
      dueSlotsText: 'No due slots.',
    });
    expect(triggerB.firings).toEqual([]);

    const triggerC = view.triggers[2]!;
    expect(triggerC.stateLabel).toBe('Cancelled');
    expect(triggerC.kindLabel).toBe('Interval');
    expect(triggerC.intervalText).toBe('604800 seconds');
    expect(triggerC.plan.outcomeLabel).toBe('Cancelled');
    expect(triggerC.firings).toEqual([]);
  });

  it('keeps singular counts and truncation state explicit in the pure view', () => {
    const model = validModel();
    model.triggers = [model.triggers[0]!];
    model.triggers_truncated = true;
    const view = buildSchedulerView(model);
    expect(view.triggerCount).toBe(1);
    expect(view.triggerCountText).toBe('1 recorded trigger');
    expect(view.triggersTruncated).toBe(true);
    const noDue = buildSchedulerView({
      ...validModel(),
      triggers: [
        {
          ...validTriggerA(),
          plan: { state: 'enabled', outcome: 'no_due', scheduled_slot: null, due_slots: 0 },
        },
        {
          ...validTriggerA(),
          trigger_id: 'trigger-d',
          plan: {
            state: 'enabled',
            outcome: 'would_fire',
            scheduled_slot: 1_768_002_000,
            due_slots: 2,
          },
        },
      ],
    });
    expect(noDue.triggers[0]!.plan.dueSlotsText).toBe('No due slots.');
    expect(noDue.triggers[1]!.plan.dueSlotsText).toBe('2 due slots');
  });
});
