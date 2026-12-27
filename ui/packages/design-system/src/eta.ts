/**
 * Source-labelled ETA presentation over recorded `eta_updated` events.
 *
 * The model reads only the validated, exact-key-set `eta_updated` payload
 * defined by `docs/contracts/eta-contracts.md` (contract 14, Round 18
 * Q245-Q256). It never estimates, extrapolates, parses free text or reads
 * hidden reasoning, and it never renders an invented number: a task without a
 * basis is `unknown`, a task in a waiting, paused, stopped or blocked state
 * shows the reason instead of an ETA, and an agent estimate is advisory
 * inspector detail that never becomes the primary value.
 */

import { taskStatusPresentation, type EventEnvelope, type ParseResult } from './events';

export const ETA_PAYLOAD_INVALID = 'interface_eta_payload';

export const ETA_SOURCES = ['deadline', 'historical', 'agent estimate', 'unknown'] as const;
export type EtaSource = (typeof ETA_SOURCES)[number];

export const ETA_SOURCE_LABELS: Record<EtaSource, string> = {
  deadline: 'Deadline',
  historical: 'Historical',
  'agent estimate': 'Agent estimate',
  unknown: 'Unknown',
};

export const ETA_SCOPES = ['task', 'attempt', 'slot'] as const;
export type EtaScope = (typeof ETA_SCOPES)[number];

export const ETA_COARSE_STAGES = [
  'unknown',
  'under_15_min',
  'under_1_hour',
  'under_4_hours',
  'under_1_day',
  'later',
] as const;
export type EtaCoarseStage = (typeof ETA_COARSE_STAGES)[number];

export const ETA_COARSE_STAGE_LABELS: Record<EtaCoarseStage, string> = {
  unknown: 'Unknown',
  under_15_min: 'Under 15 min',
  under_1_hour: 'Under 1 hour',
  under_4_hours: 'Under 4 hours',
  under_1_day: 'Under 1 day',
  later: 'Later than 1 day',
};

/** Exact `eta_updated` payload key set emitted by the WP05 read model. */
export const ETA_PAYLOAD_KEYS = [
  'scope',
  'scope_ref',
  'source',
  'computed_at',
  'estimated_at',
  'rounded_estimated_at',
  'remaining_seconds',
  'earliest_at',
  'latest_at',
  'coarse_stage',
  'agent_estimate_seconds',
  'agent_model',
  'agent_attempt',
  'sample_size',
] as const;

export const ETA_ROUNDING_SECONDS = 300;
export const ETA_MAX_AGENT_ESTIMATE_SECONDS = 2_592_000;
export const ETA_MIN_HISTORICAL_SAMPLES = 5;
/**
 * JavaScript `Date` represents instants up to ±8.64e12 seconds. Values above
 * that bound cannot be displayed (Intl throws), so the validators reject them
 * fail closed; a recorded value outside the bound never reaches a formatter.
 */
export const ETA_MAX_DISPLAY_SECONDS = 8_640_000_000_000;
/** Upper bound of the Rust `u32` attempt, hint attempt and sample-size fields. */
export const ETA_MAX_U32 = 4_294_967_295;
const ETA_TOKEN = /^[A-Za-z0-9_.:-]{1,64}$/;
const ETA_U32_DECIMAL = /^(0|[1-9][0-9]{0,9})$/;

export interface EtaAgentHint {
  remainingSeconds: number;
  model: string;
  attempt: number;
}

export interface EtaValue {
  seq: number;
  scope: EtaScope;
  scopeRef: string;
  source: EtaSource;
  computedAt: number;
  estimatedAt: number | null;
  roundedEstimatedAt: number | null;
  remainingSeconds: number | null;
  earliestAt: number | null;
  latestAt: number | null;
  coarseStage: EtaCoarseStage;
  agentHint: EtaAgentHint | null;
  sampleSize: number | null;
}

/** Nearest 5-minute grid value, mirroring `round_eta_to_5_min` in the Rust read model. */
export function roundEtaToFiveMinutes(value: number): number {
  // Integer-only arithmetic: a float division loses exactness near the
  // display bound, while `%` on non-negative integers below 2^53 is exact.
  const shifted = value + ETA_ROUNDING_SECONDS / 2;
  return shifted - (shifted % ETA_ROUNDING_SECONDS);
}

/** Coarse list stage for a remaining time, mirroring `EtaStage::from_remaining`. */
export function etaCoarseStage(remainingSeconds: number | null): EtaCoarseStage {
  if (remainingSeconds === null) {
    return 'unknown';
  }
  if (remainingSeconds <= 15 * 60) {
    return 'under_15_min';
  }
  if (remainingSeconds <= 60 * 60) {
    return 'under_1_hour';
  }
  if (remainingSeconds <= 4 * 60 * 60) {
    return 'under_4_hours';
  }
  if (remainingSeconds <= 24 * 60 * 60) {
    return 'under_1_day';
  }
  return 'later';
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null && !Array.isArray(value);
}

function isSafeNonNegativeInteger(value: unknown): value is number {
  return typeof value === 'number' && Number.isSafeInteger(value) && value >= 0;
}

function isDisplayableSeconds(value: unknown): value is number {
  return isSafeNonNegativeInteger(value) && value <= ETA_MAX_DISPLAY_SECONDS;
}

function isNullOrDisplayableSeconds(value: unknown): value is number | null {
  return value === null || isDisplayableSeconds(value);
}

function isU32(value: unknown): value is number {
  return isSafeNonNegativeInteger(value) && value <= ETA_MAX_U32;
}

function invalid<T>(): ParseResult<T> {
  return { ok: false, label: ETA_PAYLOAD_INVALID };
}

/**
 * Validates one recorded `eta_updated` event. The check is fail closed: an
 * unexpected or missing key, a non-grid rounded value, an inconsistent
 * remaining time or coarse stage, an agent estimate used as the primary
 * value or a partial agent hint rejects the whole payload, so a malformed
 * recorded value can never render as a number.
 */
export function parseEtaEvent(event: EventEnvelope): ParseResult<EtaValue> {
  if (event.type !== 'eta_updated') {
    return invalid();
  }
  const payload = event.payload;
  if (!isRecord(payload)) {
    return invalid();
  }
  const keys = Object.keys(payload);
  if (
    keys.length !== ETA_PAYLOAD_KEYS.length ||
    !ETA_PAYLOAD_KEYS.every((key) => Object.prototype.hasOwnProperty.call(payload, key))
  ) {
    return invalid();
  }
  const scope = payload.scope;
  const scopeRef = payload.scope_ref;
  const source = payload.source;
  if (
    typeof scope !== 'string' ||
    !(ETA_SCOPES as readonly string[]).includes(scope) ||
    typeof scopeRef !== 'string' ||
    typeof source !== 'string' ||
    !(ETA_SOURCES as readonly string[]).includes(source)
  ) {
    return invalid();
  }
  if (scope === 'task' && scopeRef !== '') {
    return invalid();
  }
  if (scope === 'attempt' && (!ETA_U32_DECIMAL.test(scopeRef) || Number(scopeRef) > ETA_MAX_U32)) {
    return invalid();
  }
  if (scope === 'slot' && !ETA_TOKEN.test(scopeRef)) {
    return invalid();
  }
  const computedAt = payload.computed_at;
  const estimatedAt = payload.estimated_at;
  const rounded = payload.rounded_estimated_at;
  const remaining = payload.remaining_seconds;
  const earliest = payload.earliest_at;
  const latest = payload.latest_at;
  const coarse = payload.coarse_stage;
  if (
    !isDisplayableSeconds(computedAt) ||
    !isNullOrDisplayableSeconds(estimatedAt) ||
    !isNullOrDisplayableSeconds(rounded) ||
    !isNullOrDisplayableSeconds(remaining) ||
    !isNullOrDisplayableSeconds(earliest) ||
    !isNullOrDisplayableSeconds(latest) ||
    typeof coarse !== 'string' ||
    !(ETA_COARSE_STAGES as readonly string[]).includes(coarse)
  ) {
    return invalid();
  }
  const sampleSize = payload.sample_size;
  if (sampleSize !== null && !(isU32(sampleSize) && sampleSize >= 1)) {
    return invalid();
  }
  const hintSeconds = payload.agent_estimate_seconds;
  const hintModel = payload.agent_model;
  const hintAttempt = payload.agent_attempt;
  let agentHint: EtaAgentHint | null = null;
  const hintParts = [hintSeconds, hintModel, hintAttempt].filter((part) => part !== null);
  if (hintParts.length !== 0) {
    if (
      hintParts.length !== 3 ||
      !isSafeNonNegativeInteger(hintSeconds) ||
      hintSeconds < 1 ||
      hintSeconds > ETA_MAX_AGENT_ESTIMATE_SECONDS ||
      typeof hintModel !== 'string' ||
      !ETA_TOKEN.test(hintModel) ||
      !isU32(hintAttempt)
    ) {
      return invalid();
    }
    agentHint = { remainingSeconds: hintSeconds, model: hintModel, attempt: hintAttempt };
  }
  if (source === 'unknown' || source === 'agent estimate') {
    // The agent estimate is never the primary number (Q255): both labels carry
    // no clock time, window, remaining time or stage.
    if (
      estimatedAt !== null ||
      rounded !== null ||
      remaining !== null ||
      earliest !== null ||
      latest !== null ||
      coarse !== 'unknown'
    ) {
      return invalid();
    }
    if (source === 'agent estimate' && agentHint === null) {
      return invalid();
    }
  } else {
    if (estimatedAt === null || rounded === null || remaining === null) {
      return invalid();
    }
    if (rounded !== roundEtaToFiveMinutes(estimatedAt)) {
      return invalid();
    }
    if (remaining !== Math.max(0, estimatedAt - computedAt)) {
      return invalid();
    }
    if (coarse !== etaCoarseStage(remaining)) {
      return invalid();
    }
    if (
      (earliest !== null && earliest > estimatedAt) ||
      (latest !== null && latest < estimatedAt)
    ) {
      return invalid();
    }
    if (
      source === 'historical' &&
      (sampleSize === null || sampleSize < ETA_MIN_HISTORICAL_SAMPLES)
    ) {
      return invalid();
    }
  }
  return {
    ok: true,
    value: {
      seq: event.seq,
      scope: scope as EtaScope,
      scopeRef,
      source: source as EtaSource,
      computedAt,
      estimatedAt,
      roundedEstimatedAt: rounded,
      remainingSeconds: remaining,
      earliestAt: earliest,
      latestAt: latest,
      coarseStage: coarse as EtaCoarseStage,
      agentHint,
      sampleSize: sampleSize as number | null,
    },
  };
}

/** True when every `eta_updated` event in the list passes `parseEtaEvent`. */
export function etaEventsValid(events: readonly EventEnvelope[]): boolean {
  return events.every((event) => event.type !== 'eta_updated' || parseEtaEvent(event).ok);
}

/**
 * Latest task-scope ETA value by recorded sequence. The lookup fails closed:
 * when any `eta_updated` event in the stream is malformed (of any scope), the
 * result is `null` (unknown) instead of falling back to an older value, so a
 * malformed newer event can never resurface a stale estimate. Replaying the
 * same recorded events always yields the same value; nothing is recomputed.
 */
export function latestTaskEta(events: readonly EventEnvelope[]): EtaValue | null {
  return latestScopedEta(events, 'task', '');
}

/** Same fail-closed lookup for one recorded scope (a task or a delegation slot). */
function latestScopedEta(
  events: readonly EventEnvelope[],
  scope: EtaScope,
  scopeRef: string,
): EtaValue | null {
  if (!etaEventsValid(events)) {
    return null;
  }
  let latest: EtaValue | null = null;
  for (const event of events) {
    if (event.type !== 'eta_updated') {
      continue;
    }
    const parsed = parseEtaEvent(event);
    if (!parsed.ok || parsed.value.scope !== scope || parsed.value.scopeRef !== scopeRef) {
      continue;
    }
    if (latest === null || parsed.value.seq > latest.seq) {
      latest = parsed.value;
    }
  }
  return latest;
}

/** Statuses that never show an ETA; the reason is shown instead (Q249). */
const ETA_ACTIVE_STATUSES: readonly string[] = [
  'queued',
  'planning',
  'running',
  'retrying',
  'verifying',
];
const ETA_TERMINAL_STATUSES: readonly string[] = ['completed', 'failed', 'cancelled'];
/** Statuses whose work resumes, so the ETA is computed anew afterwards. */
const ETA_RESUMABLE_STATUSES: readonly string[] = [
  'waiting',
  'waiting_for_approval',
  'waiting_for_quota',
  'paused',
  'reconciling',
  'stopped',
  'blocked',
];

export type TaskEtaKind = 'estimate' | 'unknown' | 'suppressed';

export interface TaskEtaDisplay {
  kind: TaskEtaKind;
  /** Latest validated task-scope value; used for `estimate` and `unknown`. */
  value: EtaValue | null;
  /** Reason text for a suppressed ETA, for example `No ETA while paused`. */
  suppressedText: string | null;
  /** True only for a status that resumes; terminal and draft states do not. */
  resumes: boolean;
  /**
   * Known quota reset (recorded `next_eligible_at`), separate from the ETA.
   * Only set for a `waiting_for_quota` task whose wait reason is `quota`; a
   * generic wait or retry-later eligibility is not a known reset.
   */
  quotaResetAt: number | null;
  /** Advisory agent hint, shown only in the inspector and only when not suppressed. */
  agentHint: EtaAgentHint | null;
}

export interface EtaTaskInput {
  status: string;
  waitReason: string | null;
  events: readonly EventEnvelope[];
  nextEligibleAt: number | null;
  /** Delegation slot to read instead of the task scope; `events` are its task's. */
  slot?: string;
}

/** True when the task status resumes after the wait, pause or stop. */
export function etaSuppressedResumes(status: string): boolean {
  return ETA_RESUMABLE_STATUSES.includes(status);
}

export function etaSuppressedText(status: string): string | null {
  if (ETA_ACTIVE_STATUSES.includes(status)) {
    return null;
  }
  const presentation = taskStatusPresentation(status);
  if (presentation.unknown) {
    return null;
  }
  if (ETA_TERMINAL_STATUSES.includes(status)) {
    return `No ETA: task is ${presentation.label.toLowerCase()}`;
  }
  return `No ETA while ${presentation.label.toLowerCase()}`;
}

/**
 * One shared ETA display decision per task. The recorded value only counts
 * while the task is in an execution status that carries an ETA; every other
 * status renders its reason, and a task without a recorded basis is unknown.
 */
export function taskEtaDisplay(task: EtaTaskInput): TaskEtaDisplay {
  if (taskStatusPresentation(task.status).unknown) {
    // An unclassifiable status never guesses: the value stays unknown.
    return {
      kind: 'unknown',
      value: null,
      suppressedText: null,
      resumes: false,
      quotaResetAt: null,
      agentHint: null,
    };
  }
  const suppressedText = etaSuppressedText(task.status);
  if (suppressedText !== null) {
    const quotaResetAt =
      task.status === 'waiting_for_quota' && task.waitReason === 'quota'
        ? task.nextEligibleAt
        : null;
    return {
      kind: 'suppressed',
      value: null,
      suppressedText,
      resumes: etaSuppressedResumes(task.status),
      quotaResetAt,
      agentHint: null,
    };
  }
  const value =
    task.slot === undefined
      ? latestTaskEta(task.events)
      : latestScopedEta(task.events, 'slot', task.slot);
  const hasPrimary =
    value !== null &&
    (value.source === 'deadline' || value.source === 'historical') &&
    value.roundedEstimatedAt !== null;
  return {
    kind: hasPrimary ? 'estimate' : 'unknown',
    value,
    suppressedText: null,
    resumes: false,
    quotaResetAt: null,
    agentHint: value?.agentHint ?? null,
  };
}

const formatterCache = new Map<string, Intl.DateTimeFormat>();

function formatterFor(
  options: Intl.DateTimeFormatOptions,
  timeZone: string | undefined,
): Intl.DateTimeFormat {
  const key = `${timeZone ?? ''}|${JSON.stringify(options)}`;
  let formatter = formatterCache.get(key);
  if (formatter === undefined) {
    const base: Intl.DateTimeFormatOptions = timeZone ? { ...options, timeZone } : options;
    formatter = new Intl.DateTimeFormat('en-GB', base);
    formatterCache.set(key, formatter);
  }
  return formatter;
}

/** Local time zone name the display uses, for the inspector label. */
export function etaLocalTimeZone(timeZone?: string): string {
  return timeZone ?? new Intl.DateTimeFormat().resolvedOptions().timeZone;
}

/**
 * Clock time in the user's local time zone; a different local day than the
 * reference instant adds the date (and the year when it differs) so the day
 * never has to be guessed. Returns `null` for an instant that is out of the
 * displayable range, so a formatter can never throw on a recorded value.
 */
export function formatEtaClock(
  unixSeconds: number,
  referenceUnixSeconds: number,
  timeZone?: string,
): string | null {
  if (!isDisplayableSeconds(unixSeconds) || !isDisplayableSeconds(referenceUnixSeconds)) {
    return null;
  }
  const instant = new Date(unixSeconds * 1000);
  const reference = new Date(referenceUnixSeconds * 1000);
  const time = formatterFor(
    { hour: '2-digit', minute: '2-digit', hourCycle: 'h23' },
    timeZone,
  ).format(instant);
  const dayKey = (date: Date) =>
    formatterFor({ year: 'numeric', month: '2-digit', day: '2-digit' }, timeZone).format(date);
  if (dayKey(instant) === dayKey(reference)) {
    return time;
  }
  const sameYear = dayKey(instant).slice(-4) === dayKey(reference).slice(-4);
  const dateOptions: Intl.DateTimeFormatOptions = sameYear
    ? { day: 'numeric', month: 'short' }
    : { day: 'numeric', month: 'short', year: 'numeric' };
  const date = formatterFor(dateOptions, timeZone).format(instant);
  return `${date} ${time}`;
}

/**
 * Primary ETA text: `ca. HH:MM` on the 5-minute grid. The wording never uses
 * a tilde or similar approximation symbol (Q251).
 */
export function etaPrimaryText(
  value: EtaValue,
  referenceUnixSeconds: number,
  timeZone?: string,
): string | null {
  if (value.roundedEstimatedAt === null) {
    return null;
  }
  const clock = formatEtaClock(value.roundedEstimatedAt, referenceUnixSeconds, timeZone);
  return clock === null ? null : `ca. ${clock}`;
}

/**
 * One-line recorded ETA for the Activity office inspector (Q248): a lead shows
 * its task's value, a subagent its own slot's value, never the parent's.
 */
export function officeEtaText(
  input: { status: string; slot: string | null; events: readonly EventEnvelope[] },
  referenceUnixSeconds: number,
  timeZone?: string,
): string {
  const display = taskEtaDisplay({
    status: input.status,
    waitReason: null,
    events: input.events,
    nextEligibleAt: null,
    ...(input.slot === null ? {} : { slot: input.slot }),
  });
  if (display.suppressedText !== null) {
    return display.suppressedText;
  }
  const value = display.kind === 'estimate' ? display.value : null;
  const primary = value === null ? null : etaPrimaryText(value, referenceUnixSeconds, timeZone);
  return value === null || primary === null
    ? 'ETA unknown'
    : `${primary} · ${ETA_SOURCE_LABELS[value.source]}`;
}

/** Approximate duration text such as `about 12 min`; never negative. */
export function formatApproxDuration(seconds: number): string {
  const safe = Math.max(0, Math.floor(seconds));
  if (safe < 60) {
    return 'under 1 min';
  }
  const totalMinutes = Math.ceil(safe / 60);
  if (totalMinutes < 60) {
    return `about ${totalMinutes} min`;
  }
  const totalHours = Math.floor(totalMinutes / 60);
  const minutes = totalMinutes % 60;
  if (totalHours < 24) {
    return minutes === 0 ? `about ${totalHours} h` : `about ${totalHours} h ${minutes} min`;
  }
  const days = Math.floor(totalHours / 24);
  const hours = totalHours % 24;
  return hours === 0 ? `about ${days} d` : `about ${days} d ${hours} h`;
}

/** Relative remaining time that counts down client-side; never negative. */
export function formatRemaining(seconds: number): string {
  if (Math.floor(seconds) <= 0) {
    return 'Estimated time reached; waiting for the next recorded update';
  }
  return `${formatApproxDuration(seconds)} left`;
}

/** Known recorded reset: an exact clock time, never `ca.`. */
export function formatKnownReset(
  unixSeconds: number,
  referenceUnixSeconds: number,
  timeZone?: string,
): string | null {
  const clock = formatEtaClock(unixSeconds, referenceUnixSeconds, timeZone);
  return clock === null ? null : `Known reset at ${clock}`;
}

/** Client clock for the countdown: recorded reference plus elapsed client time. */
export interface EtaRenderContext {
  referenceUnixSeconds: number;
  startedAtMs: number;
  timeZone?: string;
}

export function etaNowSeconds(context: EtaRenderContext, nowMs: number = Date.now()): number {
  return context.referenceUnixSeconds + Math.max(0, nowMs - context.startedAtMs) / 1000;
}

/**
 * Reference instant for the fixture-backed countdown: the latest recorded
 * fixture event time. The client adds its own elapsed time to it, so the
 * countdown is deterministic and needs no server event per second (Q254).
 */
export function fixtureEtaReference(taskEventSets: readonly (readonly EventEnvelope[])[]): number {
  let latest = 0;
  for (const events of taskEventSets) {
    for (const event of events) {
      if (event.created_at > latest) {
        latest = event.created_at;
      }
    }
  }
  return latest;
}
