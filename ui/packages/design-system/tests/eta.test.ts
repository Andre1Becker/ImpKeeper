import { readFileSync } from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { describe, expect, it } from 'vitest';
import {
  ETA_COARSE_STAGES,
  ETA_SOURCE_LABELS,
  ETA_MAX_AGENT_ESTIMATE_SECONDS,
  ETA_MAX_DISPLAY_SECONDS,
  ETA_MAX_U32,
  ETA_PAYLOAD_INVALID,
  ETA_PAYLOAD_KEYS,
  ETA_ROUNDING_SECONDS,
  ETA_SCOPES,
  ETA_SOURCES,
  EVENT_SCHEMA_VERSION,
  TASK_STATUSES,
  etaCoarseStage,
  etaSuppressedResumes,
  etaEventsValid,
  etaNowSeconds,
  etaPrimaryText,
  etaSuppressedText,
  fixtureEtaReference,
  formatApproxDuration,
  formatEtaClock,
  formatKnownReset,
  formatRemaining,
  latestTaskEta,
  officeEtaText,
  parseEtaEvent,
  parseEventEnvelope,
  roundEtaToFiveMinutes,
  taskEtaDisplay,
  type EventEnvelope,
} from '../src/index';

const here = path.dirname(fileURLToPath(import.meta.url));
const repoRoot = path.resolve(here, '../../../..');
const etaRs = readFileSync(path.join(repoRoot, 'crates/impkeeper-storage/src/eta.rs'), 'utf8');

const BASE = 1_768_000_000;

function etaEvent(
  seq: number,
  payload: Record<string, unknown>,
  taskId = 'task-eta',
): EventEnvelope {
  return {
    seq,
    project_id: 'project-test',
    task_id: taskId,
    type: 'eta_updated',
    payload,
    state_version: seq,
    created_at: BASE + seq * 60,
    schema_version: EVENT_SCHEMA_VERSION,
  };
}

function plain(seq: number, type: EventEnvelope['type'], payload: Record<string, unknown> = {}) {
  return { ...etaEvent(seq, payload), type };
}

/** Deadline payload computed at `BASE + seq * 60`, overridable per field. */
function deadlinePayload(
  seq: number,
  estimatedAt: number,
  overrides: Record<string, unknown> = {},
): Record<string, unknown> {
  const computedAt = BASE + seq * 60;
  const remaining = Math.max(0, estimatedAt - computedAt);
  const stage =
    remaining <= 900
      ? 'under_15_min'
      : remaining <= 3600
        ? 'under_1_hour'
        : remaining <= 14_400
          ? 'under_4_hours'
          : remaining <= 86_400
            ? 'under_1_day'
            : 'later';
  return {
    scope: 'task',
    scope_ref: '',
    source: 'deadline',
    computed_at: computedAt,
    estimated_at: estimatedAt,
    rounded_estimated_at: Math.floor((estimatedAt + 150) / 300) * 300,
    remaining_seconds: remaining,
    earliest_at: null,
    latest_at: estimatedAt,
    coarse_stage: stage,
    agent_estimate_seconds: null,
    agent_model: null,
    agent_attempt: null,
    sample_size: null,
    ...overrides,
  };
}

function unknownPayload(seq: number, overrides: Record<string, unknown> = {}) {
  return {
    scope: 'task',
    scope_ref: '',
    source: 'unknown',
    computed_at: BASE + seq * 60,
    estimated_at: null,
    rounded_estimated_at: null,
    remaining_seconds: null,
    earliest_at: null,
    latest_at: null,
    coarse_stage: 'unknown',
    agent_estimate_seconds: null,
    agent_model: null,
    agent_attempt: null,
    sample_size: null,
    ...overrides,
  };
}

describe('WP05 ETA contract binding', () => {
  it('matches the exact Rust eta_updated payload key set, labels and constants', () => {
    const payloadStart = etaRs.indexOf('let payload = json!({');
    const payloadEnd = etaRs.indexOf('});', payloadStart);
    const rustKeys = [...etaRs.slice(payloadStart, payloadEnd).matchAll(/"([a-z_]+)":/g)].map(
      (match) => match[1]!,
    );
    expect(rustKeys.length).toBeGreaterThan(0);
    expect([...ETA_PAYLOAD_KEYS]).toEqual(rustKeys);

    const sourceArms = [
      ...etaRs.matchAll(/Self::(?:Deadline|Historical|AgentEstimate|Unknown) => "([a-z ]+)"/g),
    ]
      .map((match) => match[1]!)
      .slice(0, 4);
    expect([...ETA_SOURCES]).toEqual(sourceArms);

    const stageBlock = etaRs.slice(
      etaRs.indexOf('impl EtaStage {'),
      etaRs.indexOf('pub fn from_remaining'),
    );
    const stageArms = [...stageBlock.matchAll(/Self::\w+ => "([a-z0-9_]+)"/g)].map(
      (match) => match[1]!,
    );
    expect(stageArms).toEqual([...ETA_COARSE_STAGES]);

    const scopeArms = [...etaRs.matchAll(/Self::(?:Task|Attempt|Slot) => "([a-z]+)"/g)].map(
      (match) => match[1]!,
    );
    expect(scopeArms.slice(0, 3)).toEqual([...ETA_SCOPES]);

    expect(etaRs).toContain(`pub const ETA_ROUNDING_SECONDS: i64 = ${ETA_ROUNDING_SECONDS};`);
    expect(etaRs).toContain('pub const MAX_AGENT_ESTIMATE_SECONDS: u64 = 30 * 24 * 60 * 60;');
    expect(ETA_MAX_AGENT_ESTIMATE_SECONDS).toBe(30 * 24 * 60 * 60);
  });

  it('mirrors the Rust 5-minute rounding and coarse stage thresholds', () => {
    const grid = 1_767_232_800;
    expect(roundEtaToFiveMinutes(grid + 149)).toBe(grid);
    expect(roundEtaToFiveMinutes(grid + 150)).toBe(grid + 300);
    expect(roundEtaToFiveMinutes(grid + 449)).toBe(grid + 300);
    expect(roundEtaToFiveMinutes(grid + 450)).toBe(grid + 600);
    expect(etaCoarseStage(null)).toBe('unknown');
    expect(etaCoarseStage(0)).toBe('under_15_min');
    expect(etaCoarseStage(900)).toBe('under_15_min');
    expect(etaCoarseStage(901)).toBe('under_1_hour');
    expect(etaCoarseStage(3600)).toBe('under_1_hour');
    expect(etaCoarseStage(3601)).toBe('under_4_hours');
    expect(etaCoarseStage(14_400)).toBe('under_4_hours');
    expect(etaCoarseStage(14_401)).toBe('under_1_day');
    expect(etaCoarseStage(86_400)).toBe('under_1_day');
    expect(etaCoarseStage(86_401)).toBe('later');
    expect(etaRs).toContain('(value + ETA_ROUNDING_SECONDS / 2).div_euclid(ETA_ROUNDING_SECONDS)');
    // Integer-arithmetic results near the display bound (independent literals).
    expect(roundEtaToFiveMinutes(8_639_999_999_700)).toBe(8_639_999_999_700);
    expect(roundEtaToFiveMinutes(8_639_999_999_850)).toBe(8_640_000_000_000);
    expect(roundEtaToFiveMinutes(1_768_006_100)).toBe(1_768_006_200);
    expect(roundEtaToFiveMinutes(1_768_005_530)).toBe(1_768_005_600);
    expect(roundEtaToFiveMinutes(1_768_006_300)).toBe(1_768_006_200);
  });
});

describe('eta_updated payload validation', () => {
  it('accepts a deadline value, an unknown value and an attempt scope value', () => {
    const deadline = parseEtaEvent(etaEvent(20, deadlinePayload(20, BASE + 6100)));
    expect(deadline.ok).toBe(true);
    if (deadline.ok) {
      expect(deadline.value.source).toBe('deadline');
      expect(deadline.value.roundedEstimatedAt).toBe(BASE + 6200);
      expect(deadline.value.remainingSeconds).toBe(4900);
      expect(deadline.value.coarseStage).toBe('under_4_hours');
      expect(deadline.value.agentHint).toBeNull();
    }
    const unknown = parseEtaEvent(etaEvent(30, unknownPayload(30)));
    expect(unknown.ok).toBe(true);
    if (unknown.ok) {
      expect(unknown.value.source).toBe('unknown');
      expect(unknown.value.estimatedAt).toBeNull();
      expect(unknown.value.remainingSeconds).toBeNull();
    }
    const attempt = parseEtaEvent(
      etaEvent(21, deadlinePayload(21, BASE + 9900, { scope: 'attempt', scope_ref: '2' })),
    );
    expect(attempt.ok && attempt.value.scope === 'attempt').toBe(true);
    const slot = parseEtaEvent(
      etaEvent(21, deadlinePayload(21, BASE + 9900, { scope: 'slot', scope_ref: 'slot-1' })),
    );
    expect(slot.ok).toBe(true);
  });

  it('accepts an agent hint as detail and a historical value with enough samples', () => {
    const hinted = parseEtaEvent(
      etaEvent(
        23,
        deadlinePayload(23, BASE + 5530, {
          agent_estimate_seconds: 1500,
          agent_model: 'fixture-model:1',
          agent_attempt: 1,
        }),
      ),
    );
    expect(hinted.ok).toBe(true);
    if (hinted.ok) {
      expect(hinted.value.agentHint).toEqual({
        remainingSeconds: 1500,
        model: 'fixture-model:1',
        attempt: 1,
      });
    }
    const hintOnly = parseEtaEvent(
      etaEvent(
        24,
        unknownPayload(24, {
          agent_estimate_seconds: 600,
          agent_model: 'fixture-model',
          agent_attempt: 2,
        }),
      ),
    );
    expect(hintOnly.ok).toBe(true);
    const historical = parseEtaEvent(
      etaEvent(25, deadlinePayload(25, BASE + 7200, { source: 'historical', sample_size: 5 })),
    );
    expect(historical.ok && historical.value.sampleSize === 5).toBe(true);
  });

  it('fails closed on every malformed payload shape', () => {
    const good = deadlinePayload(20, BASE + 6100);
    const withExtra = { ...good, reasoning: 'hidden-reasoning-marker-must-not-render' };
    const withoutKey: Record<string, unknown> = { ...good };
    delete withoutKey.sample_size;
    const cases: Record<string, Record<string, unknown>> = {
      extraKey: withExtra,
      missingKey: withoutKey,
      badScope: { ...good, scope: 'goal' },
      taskWithScopeRef: { ...good, scope_ref: '1' },
      attemptBadRef: { ...good, scope: 'attempt', scope_ref: 'x' },
      slotBadRef: { ...good, scope: 'slot', scope_ref: 'bad slot!' },
      badSource: { ...good, source: 'guess' },
      nonGridRounded: { ...good, rounded_estimated_at: (good.rounded_estimated_at as number) + 60 },
      wrongRemaining: { ...good, remaining_seconds: 1 },
      wrongStage: { ...good, coarse_stage: 'under_15_min' },
      unknownStage: { ...good, coarse_stage: 'soon' },
      negativeEstimate: { ...good, estimated_at: -5 },
      fractionalEstimate: { ...good, estimated_at: 1.5 },
      stringEstimate: { ...good, estimated_at: '1768006100' },
      deadlineWithoutEstimate: { ...good, estimated_at: null },
      earliestAfterEstimate: { ...good, earliest_at: BASE + 99_999 },
      latestBeforeEstimate: { ...good, latest_at: BASE + 1 },
      unknownWithValue: { ...unknownPayload(30), estimated_at: BASE + 6000 },
      unknownWithStage: { ...unknownPayload(30), coarse_stage: 'later' },
      unknownZeroRemaining: { ...unknownPayload(30), remaining_seconds: 0 },
      agentAsPrimary: { ...good, source: 'agent estimate' },
      agentSourceWithoutHint: unknownPayload(30, { source: 'agent estimate' }),
      partialHint: { ...good, agent_estimate_seconds: 60 },
      hintZero: { ...good, agent_estimate_seconds: 0, agent_model: 'm', agent_attempt: 1 },
      hintTooLarge: {
        ...good,
        agent_estimate_seconds: ETA_MAX_AGENT_ESTIMATE_SECONDS + 1,
        agent_model: 'm',
        agent_attempt: 1,
      },
      hintBadModel: {
        ...good,
        agent_estimate_seconds: 60,
        agent_model: 'free text model',
        agent_attempt: 1,
      },
      sampleZero: { ...good, sample_size: 0 },
      historicalFewSamples: { ...good, source: 'historical', sample_size: 4 },
      historicalNoSamples: { ...good, source: 'historical' },
      attemptLeadingZero: { ...good, scope: 'attempt', scope_ref: '01' },
      attemptOverU32: { ...good, scope: 'attempt', scope_ref: String(ETA_MAX_U32 + 1) },
      hintAttemptOverU32: {
        ...good,
        agent_estimate_seconds: 60,
        agent_model: 'm',
        agent_attempt: ETA_MAX_U32 + 1,
      },
      sampleOverU32: { ...good, sample_size: ETA_MAX_U32 + 1 },
      computedBeyondDisplay: { ...good, computed_at: ETA_MAX_DISPLAY_SECONDS + 1 },
      // A far-future recorded value within i64 must not reach Intl (RangeError).
      estimateBeyondDisplay: {
        ...good,
        estimated_at: ETA_MAX_DISPLAY_SECONDS + 300,
        rounded_estimated_at: ETA_MAX_DISPLAY_SECONDS + 300,
        remaining_seconds: 0,
        latest_at: ETA_MAX_DISPLAY_SECONDS + 300,
        coarse_stage: 'under_15_min',
      },
    };
    for (const [name, payload] of Object.entries(cases)) {
      expect(parseEtaEvent(etaEvent(20, payload)), name).toEqual({
        ok: false,
        label: ETA_PAYLOAD_INVALID,
      });
    }
    expect(parseEtaEvent(plain(20, 'task_created', good))).toEqual({
      ok: false,
      label: ETA_PAYLOAD_INVALID,
    });
    const tooLongToken = 'x'.repeat(65);
    expect(
      parseEtaEvent(etaEvent(20, { ...good, scope: 'slot', scope_ref: tooLongToken })).ok,
    ).toBe(false);
  });

  it('exposes only the validated EtaValue fields and never carries marker text', () => {
    const marker = 'hidden-reasoning-marker-must-not-render';
    const parsed = parseEtaEvent(etaEvent(20, deadlinePayload(20, BASE + 6100)));
    expect(parsed.ok).toBe(true);
    if (parsed.ok) {
      expect(Object.keys(parsed.value).sort()).toEqual([
        'agentHint',
        'coarseStage',
        'computedAt',
        'earliestAt',
        'estimatedAt',
        'latestAt',
        'remainingSeconds',
        'roundedEstimatedAt',
        'sampleSize',
        'scope',
        'scopeRef',
        'seq',
        'source',
      ]);
    }
    // The marker lives in a non-ETA event of the task: the ETA model never reads it.
    const overlapping = [
      plain(19, 'checkpoint_saved', { reasoning: marker }),
      etaEvent(20, deadlinePayload(20, BASE + 6100)),
    ];
    expect(JSON.stringify(latestTaskEta(overlapping))).not.toContain(marker);
    // A marker smuggled into the ETA payload itself rejects the whole payload.
    expect(
      parseEtaEvent(etaEvent(20, { ...deadlinePayload(20, BASE + 6100), reasoning: marker })),
    ).toEqual({ ok: false, label: ETA_PAYLOAD_INVALID });
  });

  it('accepts the largest displayable instant and never formats beyond it', () => {
    const atBound = parseEtaEvent(
      etaEvent(0, {
        ...unknownPayload(0),
        source: 'deadline',
        computed_at: ETA_MAX_DISPLAY_SECONDS - 600,
        estimated_at: ETA_MAX_DISPLAY_SECONDS,
        rounded_estimated_at: ETA_MAX_DISPLAY_SECONDS,
        remaining_seconds: 600,
        latest_at: ETA_MAX_DISPLAY_SECONDS,
        coarse_stage: 'under_15_min',
      }),
    );
    expect(atBound.ok).toBe(true);
    expect(() => formatEtaClock(ETA_MAX_DISPLAY_SECONDS, BASE, 'UTC')).not.toThrow();
    expect(formatEtaClock(ETA_MAX_DISPLAY_SECONDS + 1, BASE, 'UTC')).toBeNull();
    expect(formatEtaClock(BASE, ETA_MAX_DISPLAY_SECONDS + 1, 'UTC')).toBeNull();
    expect(formatKnownReset(ETA_MAX_DISPLAY_SECONDS + 1, BASE, 'UTC')).toBeNull();
    // The primary formatter stays total at the bound: text or null, never a throw.
    if (atBound.ok) {
      expect(typeof etaPrimaryText(atBound.value, BASE, 'UTC')).toBe('string');
    }
  });
});

describe('latest task ETA and replay determinism', () => {
  it('uses the highest task-scope sequence and ignores attempt and slot scope values', () => {
    const valid: EventEnvelope[] = [
      etaEvent(20, deadlinePayload(20, BASE + 6100)),
      etaEvent(21, deadlinePayload(21, BASE + 9900, { scope: 'attempt', scope_ref: '1' })),
      etaEvent(22, deadlinePayload(22, BASE + 9900, { scope: 'slot', scope_ref: 's1' })),
      etaEvent(23, deadlinePayload(23, BASE + 5530)),
    ];
    const latest = latestTaskEta(valid);
    expect(latest?.seq).toBe(23);
    expect(latest?.roundedEstimatedAt).toBe(BASE + 5600);
    expect(latestTaskEta([...valid].reverse())?.seq).toBe(23);
    expect(latestTaskEta(valid)).toEqual(latestTaskEta(valid));
    expect(latestTaskEta([plain(1, 'task_created')])).toBeNull();
    expect(etaEventsValid(valid)).toBe(true);
  });

  it('gives an office worker its own scope and never the other one', () => {
    const events = [
      etaEvent(20, deadlinePayload(20, BASE + 6100)),
      etaEvent(21, deadlinePayload(21, BASE + 9900, { scope: 'slot', scope_ref: 's1' })),
    ];
    const text = (status: string, slot: string | null) =>
      officeEtaText({ status, slot, events }, BASE, 'UTC');
    const clock = (at: number) =>
      `ca. ${formatEtaClock(roundEtaToFiveMinutes(at), BASE, 'UTC')} · Deadline`;
    expect(text('running', null)).toBe(clock(BASE + 6100));
    expect(text('running', 's1')).toBe(clock(BASE + 9900));
    expect(text('running', 's2')).toBe('ETA unknown');
    expect(text('paused', 's1')).toBe('No ETA while paused');
  });

  it('fails closed on a malformed newer event instead of resurfacing an older value', () => {
    const valid: EventEnvelope[] = [
      etaEvent(20, deadlinePayload(20, BASE + 6100)),
      etaEvent(23, deadlinePayload(23, BASE + 5530)),
    ];
    const malformedTask = etaEvent(24, {
      ...deadlinePayload(24, BASE + 4000),
      rounded_estimated_at: 1,
    });
    const malformedAttempt = etaEvent(25, {
      ...deadlinePayload(25, BASE + 9000, { scope: 'attempt', scope_ref: '1' }),
      remaining_seconds: 1,
    });
    for (const malformed of [malformedTask, malformedAttempt]) {
      const events = [...valid, malformed];
      expect(etaEventsValid(events)).toBe(false);
      expect(latestTaskEta(events)).toBeNull();
      const display = taskEtaDisplay({
        status: 'running',
        waitReason: null,
        events,
        nextEligibleAt: null,
      });
      expect(display.kind).toBe('unknown');
      expect(display.value).toBeNull();
      expect(display.agentHint).toBeNull();
      // Even with the malformed event placed before the last valid one, no stale value.
      expect(latestTaskEta([malformed, ...valid])).toBeNull();
    }
    expect(latestTaskEta(valid)?.seq).toBe(23);
  });

  it('computes the estimate anew after a pause and resume instead of keeping the old value', () => {
    const run = (seq: number, status: string) => plain(seq, 'task_status_changed', { status });
    const first = etaEvent(33, deadlinePayload(33, BASE + 5000));
    const paused = run(34, 'paused');
    const cleared = etaEvent(35, unknownPayload(35));
    const resumed = run(36, 'running');
    const second = etaEvent(37, deadlinePayload(37, BASE + 6300));

    const running = taskEtaDisplay({
      status: 'running',
      waitReason: null,
      events: [first],
      nextEligibleAt: null,
    });
    expect(running.kind).toBe('estimate');
    expect(running.value?.roundedEstimatedAt).toBe(BASE + 5000);

    const whilePaused = taskEtaDisplay({
      status: 'paused',
      waitReason: null,
      events: [first, paused, cleared],
      nextEligibleAt: null,
    });
    expect(whilePaused.kind).toBe('suppressed');
    expect(whilePaused.value).toBeNull();
    expect(whilePaused.suppressedText).toBe('No ETA while paused');

    // Even before the recorded `unknown` event arrives, the paused status
    // suppresses the earlier value.
    expect(
      taskEtaDisplay({
        status: 'paused',
        waitReason: null,
        events: [first, paused],
        nextEligibleAt: null,
      }).kind,
    ).toBe('suppressed');

    const afterResume = taskEtaDisplay({
      status: 'running',
      waitReason: null,
      events: [first, paused, cleared, resumed, second],
      nextEligibleAt: null,
    });
    expect(afterResume.kind).toBe('estimate');
    expect(afterResume.value?.seq).toBe(37);
    expect(afterResume.value?.roundedEstimatedAt).toBe(BASE + 6200);
    expect(afterResume.value?.roundedEstimatedAt).not.toBe(running.value?.roundedEstimatedAt);

    // Resumed but with the recomputation not yet recorded: `unknown`, never the stale value.
    const resumedUnknown = taskEtaDisplay({
      status: 'running',
      waitReason: null,
      events: [first, paused, cleared, resumed],
      nextEligibleAt: null,
    });
    expect(resumedUnknown.kind).toBe('unknown');
    expect(resumedUnknown.value?.source).toBe('unknown');
  });
});

describe('task ETA display decision', () => {
  const events = [etaEvent(20, deadlinePayload(20, BASE + 6100))];

  it('shows an estimate only for execution statuses and a reason for every other status', () => {
    const estimating = new Set(['queued', 'planning', 'running', 'retrying', 'verifying']);
    expect(TASK_STATUSES).toHaveLength(16);
    for (const status of TASK_STATUSES) {
      const display = taskEtaDisplay({
        status,
        waitReason: null,
        events,
        nextEligibleAt: BASE + 9017,
      });
      if (estimating.has(status)) {
        expect(display.kind, status).toBe('estimate');
        expect(display.suppressedText, status).toBeNull();
        expect(display.quotaResetAt, status).toBeNull();
        expect(display.resumes, status).toBe(false);
      } else {
        expect(display.kind, status).toBe('suppressed');
        expect(display.value, status).toBeNull();
        expect(display.agentHint, status).toBeNull();
        expect(display.suppressedText, status).toMatch(/^No ETA/);
        // A recorded eligibility is never shown as a known quota reset unless
        // the task actually waits for quota with the quota reason.
        expect(display.quotaResetAt, status).toBeNull();
      }
    }
    // The known reset appears only for a waiting_for_quota task waiting on quota.
    const quotaWait = taskEtaDisplay({
      status: 'waiting_for_quota',
      waitReason: 'quota',
      events,
      nextEligibleAt: BASE + 9017,
    });
    expect(quotaWait.kind).toBe('suppressed');
    expect(quotaWait.quotaResetAt).toBe(BASE + 9017);
    expect(quotaWait.resumes).toBe(true);
    for (const [status, waitReason] of [
      ['waiting_for_quota', 'approval'],
      ['waiting_for_quota', null],
      ['waiting', 'quota'],
      ['waiting', 'budget'],
      ['waiting_for_approval', 'approval'],
      ['blocked', 'dependency'],
      ['paused', null],
      ['completed', null],
      ['failed', 'quota'],
      ['cancelled', null],
      ['draft', null],
    ] as const) {
      const suppressed = taskEtaDisplay({
        status,
        waitReason,
        events,
        nextEligibleAt: BASE + 9017,
      });
      expect(suppressed.kind, `${status}/${waitReason}`).toBe('suppressed');
      expect(suppressed.quotaResetAt, `${status}/${waitReason}`).toBeNull();
    }
    const resumable = [
      'waiting',
      'waiting_for_approval',
      'waiting_for_quota',
      'paused',
      'reconciling',
      'stopped',
      'blocked',
    ];
    for (const status of TASK_STATUSES) {
      expect(etaSuppressedResumes(status), status).toBe(resumable.includes(status));
    }
    expect(etaSuppressedText('waiting_for_approval')).toBe('No ETA while waiting for approval');
    expect(etaSuppressedText('waiting_for_quota')).toBe('No ETA while waiting for quota');
    expect(etaSuppressedText('stopped')).toBe('No ETA while stopped');
    expect(etaSuppressedText('blocked')).toBe('No ETA while blocked');
    expect(etaSuppressedText('completed')).toBe('No ETA: task is completed');
    expect(etaSuppressedText('running')).toBeNull();
  });

  it('keeps unknown as unknown for a missing basis and an unknown status, never zero', () => {
    expect(
      taskEtaDisplay({
        status: 'running',
        waitReason: null,
        events: [],
        nextEligibleAt: null,
      }),
    ).toEqual({
      kind: 'unknown',
      value: null,
      suppressedText: null,
      resumes: false,
      quotaResetAt: null,
      agentHint: null,
    });
    const invented = taskEtaDisplay({
      status: 'invented',
      waitReason: null,
      events,
      nextEligibleAt: BASE + 9017,
    });
    expect(invented).toEqual({
      kind: 'unknown',
      value: null,
      suppressedText: null,
      resumes: false,
      quotaResetAt: null,
      agentHint: null,
    });
    const onlyUnknown = taskEtaDisplay({
      status: 'running',
      waitReason: null,
      events: [etaEvent(30, unknownPayload(30))],
      nextEligibleAt: null,
    });
    expect(onlyUnknown.kind).toBe('unknown');
    expect(onlyUnknown.value?.remainingSeconds).toBeNull();
    expect(
      taskEtaDisplay({
        status: 'running',
        waitReason: null,
        events: [etaEvent(30, { ...unknownPayload(30), estimated_at: 0 })],
        nextEligibleAt: null,
      }).kind,
    ).toBe('unknown');
  });

  it('keeps the agent hint as advisory detail that never replaces the primary value', () => {
    const hinted = taskEtaDisplay({
      status: 'running',
      waitReason: null,
      events: [
        etaEvent(
          23,
          deadlinePayload(23, BASE + 5530, {
            agent_estimate_seconds: 1500,
            agent_model: 'fixture-model:1',
            agent_attempt: 1,
          }),
        ),
      ],
      nextEligibleAt: null,
    });
    expect(hinted.kind).toBe('estimate');
    expect(hinted.value?.roundedEstimatedAt).toBe(BASE + 5600);
    expect(hinted.agentHint?.remainingSeconds).toBe(1500);
    const hintOnly = taskEtaDisplay({
      status: 'running',
      waitReason: null,
      events: [
        etaEvent(
          24,
          unknownPayload(24, {
            agent_estimate_seconds: 600,
            agent_model: 'm',
            agent_attempt: 2,
          }),
        ),
      ],
      nextEligibleAt: null,
    });
    expect(hintOnly.kind).toBe('unknown');
    expect(hintOnly.value?.roundedEstimatedAt).toBeNull();
    expect(hintOnly.agentHint?.attempt).toBe(2);
  });
});

describe('ETA text formatting', () => {
  const reference = BASE + 42 * 60;
  const a2 = parseEtaEvent(etaEvent(23, deadlinePayload(23, BASE + 5530)));

  it('renders one clock time on the 5-minute grid in the requested local time zone', () => {
    expect(a2.ok).toBe(true);
    if (!a2.ok) {
      return;
    }
    // Expected clock times computed independently (UTC, +05:30, -05:00, +01:00).
    expect(etaPrimaryText(a2.value, reference, 'UTC')).toBe('ca. 10 Jan 00:40');
    expect(etaPrimaryText(a2.value, reference, 'Asia/Kolkata')).toBe('ca. 06:10');
    expect(etaPrimaryText(a2.value, reference, 'America/New_York')).toBe('ca. 19:40');
    expect(etaPrimaryText(a2.value, reference, 'Europe/Berlin')).toBe('ca. 01:40');
    for (const zone of ['UTC', 'Asia/Kolkata', 'America/New_York', 'Europe/Berlin']) {
      const text = etaPrimaryText(a2.value, reference, zone)!;
      expect(text).toMatch(/^ca\. /);
      expect(text).not.toMatch(/[~≈]/);
      const minutes = Number(text.slice(-2));
      expect(minutes % 5).toBe(0);
    }
    expect(formatEtaClock(BASE + 6200, reference, 'Asia/Kolkata')).toBe('06:20');
    expect(formatEtaClock(BASE + 6200, BASE, 'UTC')).toBe('10 Jan 00:50');
    // A different year than the reference carries the year, so it stays unambiguous.
    expect(formatEtaClock(BASE + 400 * 86_400, reference, 'UTC')).toMatch(
      /^\d{1,2} [A-Z][a-z]{2} 2027 \d{2}:\d{2}$/,
    );
    expect(formatEtaClock(ETA_MAX_DISPLAY_SECONDS + 1, reference, 'UTC')).toBeNull();
    expect(formatEtaClock(reference, ETA_MAX_DISPLAY_SECONDS + 1, 'UTC')).toBeNull();
    expect(formatKnownReset(1_768_009_017, reference, 'Asia/Kolkata')).toBe('Known reset at 07:06');
    expect(formatKnownReset(1_768_009_017, reference, 'America/New_York')).toBe(
      'Known reset at 20:36',
    );
  });

  it('returns no primary text for a value without a rounded time and never a tilde', () => {
    const unknown = parseEtaEvent(etaEvent(30, unknownPayload(30)));
    expect(unknown.ok).toBe(true);
    if (unknown.ok) {
      expect(etaPrimaryText(unknown.value, reference, 'UTC')).toBeNull();
    }
    for (const status of TASK_STATUSES) {
      const text = etaSuppressedText(status) ?? '';
      expect(text).not.toMatch(/[~≈%]/);
    }
  });

  it('formats a relative countdown that never goes negative or invents precision', () => {
    expect(formatRemaining(3010)).toBe('about 51 min left');
    expect(formatRemaining(2710)).toBe('about 46 min left');
    expect(formatRemaining(3780)).toBe('about 1 h 3 min left');
    expect(formatRemaining(7200)).toBe('about 2 h left');
    expect(formatRemaining(90_000)).toBe('about 1 d 1 h left');
    expect(formatRemaining(172_800)).toBe('about 2 d left');
    expect(formatRemaining(59)).toBe('under 1 min left');
    expect(formatRemaining(1)).toBe('under 1 min left');
    expect(formatRemaining(0)).toBe('Estimated time reached; waiting for the next recorded update');
    expect(formatRemaining(-500)).toBe(
      'Estimated time reached; waiting for the next recorded update',
    );
    expect(formatApproxDuration(1500)).toBe('about 25 min');
    expect(formatApproxDuration(30)).toBe('under 1 min');
  });

  it('counts down on the client clock without any server event', () => {
    const context = { referenceUnixSeconds: reference, startedAtMs: 1_000_000 };
    expect(etaNowSeconds(context, 1_000_000)).toBe(reference);
    expect(etaNowSeconds(context, 1_000_000 + 300_000)).toBe(reference + 300);
    // A clock moving backwards never extends the countdown beyond the reference.
    expect(etaNowSeconds(context, 900_000)).toBe(reference);
    const estimatedAt = BASE + 5530;
    expect(formatRemaining(estimatedAt - etaNowSeconds(context, 1_000_000))).toBe(
      'about 51 min left',
    );
    expect(formatRemaining(estimatedAt - etaNowSeconds(context, 1_000_000 + 300_000))).toBe(
      'about 46 min left',
    );
  });

  it('derives the fixture reference from the latest recorded event time', () => {
    expect(fixtureEtaReference([])).toBe(0);
    expect(
      fixtureEtaReference([
        [etaEvent(20, deadlinePayload(20, BASE + 6100))],
        [plain(42, 'task_created')],
      ]),
    ).toBe(BASE + 42 * 60);
  });
});

describe('Rust-generated golden eta_updated envelopes', () => {
  const goldenRaw = readFileSync(path.join(here, 'fixtures/eta-rust-golden.json'), 'utf8');
  const golden = JSON.parse(goldenRaw) as {
    generated_by: string;
    contract: string;
    records: Record<string, unknown>[];
  };

  it('accepts every payload the WP05 read model emits', () => {
    expect(golden.records.length).toBeGreaterThanOrEqual(10);
    const scopes = new Set<string>();
    const sources = new Set<string>();
    let hinted = 0;
    for (const raw of golden.records) {
      const envelope = parseEventEnvelope(raw);
      expect(envelope.ok, JSON.stringify(raw.seq)).toBe(true);
      if (!envelope.ok) {
        continue;
      }
      expect(envelope.value.type).toBe('eta_updated');
      expect(Object.keys(envelope.value.payload).sort()).toEqual([...ETA_PAYLOAD_KEYS].sort());
      const parsed = parseEtaEvent(envelope.value);
      expect(parsed.ok, `seq ${envelope.value.seq} ${JSON.stringify(parsed)}`).toBe(true);
      if (!parsed.ok) {
        continue;
      }
      scopes.add(parsed.value.scope);
      sources.add(parsed.value.source);
      if (parsed.value.agentHint !== null) {
        hinted += 1;
        expect(parsed.value.agentHint.model).toBe('golden-model');
        expect(parsed.value.agentHint.remainingSeconds).toBe(1800);
        expect(parsed.value.agentHint.attempt).toBe(1);
      }
    }
    expect([...scopes].sort()).toEqual(['attempt', 'slot', 'task']);
    expect([...sources].sort()).toEqual(['deadline', 'historical', 'unknown']);
    expect(hinted).toBeGreaterThan(0);
  });

  it('derives the same display decisions from the Rust events', () => {
    const byTask = (taskId: string) =>
      golden.records
        .map((raw) => parseEventEnvelope(raw))
        .filter((result) => result.ok && result.value.task_id === taskId)
        .map((result) => (result as { ok: true; value: EventEnvelope }).value);
    const deadlineEvents = byTask('golden-deadline');
    // After pause and resume the latest task value is the recomputed deadline.
    const running = taskEtaDisplay({
      status: 'running',
      waitReason: null,
      events: deadlineEvents,
      nextEligibleAt: null,
    });
    expect(running.kind).toBe('estimate');
    expect(running.value?.seq).toBe(13);
    expect(running.value?.scope).toBe('task');
    expect(running.value?.estimatedAt).toBe(1_767_234_000);
    expect(running.agentHint).toBeNull();
    // While paused the value is suppressed even though the stream has values.
    const paused = taskEtaDisplay({
      status: 'paused',
      waitReason: null,
      events: deadlineEvents.slice(0, 8),
      nextEligibleAt: null,
    });
    expect(paused.kind).toBe('suppressed');
    expect(paused.quotaResetAt).toBeNull();
    // The hint-bearing event is accepted and the hint only ever becomes detail.
    const hinted = deadlineEvents.find(
      (event) => event.type === 'eta_updated' && event.payload.agent_model === 'golden-model',
    );
    expect(hinted).toBeDefined();
    const hintParsed = parseEtaEvent(hinted!);
    expect(hintParsed.ok).toBe(true);
    if (hintParsed.ok) {
      expect(ETA_SOURCE_LABELS[hintParsed.value.source]).toBe('Deadline');
      expect(hintParsed.value.agentHint?.model).toBe('golden-model');
      expect(hintParsed.value.roundedEstimatedAt).toBe(
        roundEtaToFiveMinutes(hintParsed.value.estimatedAt!),
      );
    }
    // The generic quota wait stores unknown and keeps next_eligible_at separate.
    const waitDisplay = taskEtaDisplay({
      status: 'waiting',
      waitReason: 'quota',
      events: byTask('golden-wait'),
      nextEligibleAt: 1_767_227_800,
    });
    expect(waitDisplay.kind).toBe('suppressed');
    expect(waitDisplay.value).toBeNull();
    expect(waitDisplay.quotaResetAt).toBeNull();
  });
});
