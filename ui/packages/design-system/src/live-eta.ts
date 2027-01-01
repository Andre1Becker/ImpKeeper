/**
 * Live ETA read of the workbench (beta U5): strict client over the accepted
 * product API `GET /api/v1/projects/{project}/tasks/{task}/eta` read route
 * (route contract version 33; responses report the current wrapper
 * `contract_version` 33), which serves the accepted ETA contract version 2
 * read model (`EtaValue`) verbatim as the task-scope value plus at most the 64
 * most recent recorded history rows. The parser validates the exact wrapper
 * and every fourteen-key row fail-closed, requires the project and task echoes
 * to equal the request, and never renders an unknown value as 0.
 */
import {
  LIVE_PRODUCT_API_CONTRACT_VERSION,
  isLiveProjectToken,
  isLiveTaskToken,
  validateLiveApiBase,
} from './live';
import {
  ETA_SCOPES,
  ETA_SOURCES,
  ETA_MAX_AGENT_ESTIMATE_SECONDS,
  ETA_MAX_DISPLAY_SECONDS,
  ETA_MAX_U32,
  etaCoarseStage,
  formatEtaClock,
  roundEtaToFiveMinutes,
  type EtaCoarseStage,
  type EtaScope,
  type EtaSource,
} from './eta';

export const LIVE_ETA_PAYLOAD_INVALID = 'payload_invalid';
/** Maximum history rows the route serves (`PRODUCT_TASK_ETA_HISTORY_LIMIT`). */
export const LIVE_ETA_HISTORY_LIMIT = 64;
/** Mirrors `PRODUCT_TASK_ETA_UNIX_SECONDS_MAX` and the ETA display bound. */
export const LIVE_ETA_MAX_DISPLAY_SECONDS = ETA_MAX_DISPLAY_SECONDS;
export const LIVE_ETA_MAX_AGENT_ESTIMATE_SECONDS = ETA_MAX_AGENT_ESTIMATE_SECONDS;
export const LIVE_ETA_MIN_HISTORICAL_SAMPLES = 5;
export const LIVE_ETA_MAX_U32 = ETA_MAX_U32;
export const LIVE_ETA_RESPONSE_KEYS = [
  'contract_version',
  'project_id',
  'task_id',
  'eta',
  'history',
] as const;
export const LIVE_ETA_VALUE_KEYS = [
  'project_id',
  'task_id',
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
  'agent_hint',
  'sample_size',
] as const;
export const LIVE_ETA_HINT_KEYS = ['remaining_seconds', 'model', 'attempt'] as const;
/**
 * `coarse_stage` labels as the storage read model serializes them (serde
 * `snake_case` on `EtaStage`): the digits stay attached to their unit, unlike
 * the `under_15_min` wording of the recorded `eta_updated` event payload. The
 * route serves the read model verbatim, so the parser requires these labels.
 */
export const LIVE_ETA_COARSE_STAGES = [
  'unknown',
  'under15_min',
  'under1_hour',
  'under4_hours',
  'under1_day',
  'later',
] as const;
export type LiveEtaCoarseStage = (typeof LIVE_ETA_COARSE_STAGES)[number];
export const LIVE_ETA_COARSE_STAGE_LABELS: Record<LiveEtaCoarseStage, string> = {
  unknown: 'Unknown',
  under15_min: 'Under 15 min',
  under1_hour: 'Under 1 hour',
  under4_hours: 'Under 4 hours',
  under1_day: 'Under 1 day',
  later: 'Later than 1 day',
};
const WIRE_FOR_DISPLAY_STAGE: Record<EtaCoarseStage, LiveEtaCoarseStage> = {
  unknown: 'unknown',
  under_15_min: 'under15_min',
  under_1_hour: 'under1_hour',
  under_4_hours: 'under4_hours',
  under_1_day: 'under1_day',
  later: 'later',
};
const LIVE_ETA_TOKEN = /^[A-Za-z0-9_.:-]{1,64}$/;

export interface LiveEtaAgentHint {
  remaining_seconds: number;
  model: string;
  attempt: number;
}

export interface LiveEtaValue {
  project_id: string;
  task_id: string;
  scope: EtaScope;
  scope_ref: string;
  source: EtaSource;
  computed_at: number;
  estimated_at: number | null;
  rounded_estimated_at: number | null;
  remaining_seconds: number | null;
  earliest_at: number | null;
  latest_at: number | null;
  coarse_stage: LiveEtaCoarseStage;
  agent_hint: LiveEtaAgentHint | null;
  sample_size: number | null;
}

export interface LiveEtaResponse {
  contract_version: number;
  project_id: string;
  task_id: string;
  eta: LiveEtaValue;
  history: LiveEtaValue[];
}

export type LiveEtaResult<T> = { ok: true; value: T } | { ok: false; label: string };

function isRecord(input: unknown): input is Record<string, unknown> {
  return typeof input === 'object' && input !== null && !Array.isArray(input);
}

function exactKeys(input: Record<string, unknown>, keys: readonly string[]): boolean {
  const own = Object.keys(input);
  return own.length === keys.length && keys.every((key) => Object.hasOwn(input, key));
}

function isBoundSeconds(value: unknown): value is number {
  return (
    typeof value === 'number' &&
    Number.isSafeInteger(value) &&
    value >= 0 &&
    value <= LIVE_ETA_MAX_DISPLAY_SECONDS
  );
}

function isNullOrBoundSeconds(value: unknown): value is number | null {
  return value === null || isBoundSeconds(value);
}

function isU32(value: unknown): value is number {
  return (
    typeof value === 'number' &&
    Number.isSafeInteger(value) &&
    value >= 0 &&
    value <= LIVE_ETA_MAX_U32
  );
}

function isToken(value: unknown): value is string {
  return typeof value === 'string' && LIVE_ETA_TOKEN.test(value);
}

function isScopeRefValid(scope: EtaScope, scopeRef: string): boolean {
  if (scope === 'task') {
    return scopeRef === '';
  }
  if (scope === 'attempt') {
    return /^(0|[1-9][0-9]{0,9})$/.test(scopeRef) && Number(scopeRef) <= LIVE_ETA_MAX_U32;
  }
  return LIVE_ETA_TOKEN.test(scopeRef);
}

function parseEtaHint(input: unknown): LiveEtaAgentHint | null | undefined {
  if (input === null) {
    return null;
  }
  if (!isRecord(input) || !exactKeys(input, LIVE_ETA_HINT_KEYS)) {
    return undefined;
  }
  if (
    typeof input.remaining_seconds !== 'number' ||
    !Number.isSafeInteger(input.remaining_seconds) ||
    input.remaining_seconds < 1 ||
    input.remaining_seconds > LIVE_ETA_MAX_AGENT_ESTIMATE_SECONDS ||
    !isToken(input.model) ||
    !isU32(input.attempt)
  ) {
    return undefined;
  }
  return {
    remaining_seconds: input.remaining_seconds,
    model: input.model,
    attempt: input.attempt,
  };
}

/**
 * Validates one fourteen-key `EtaValue` row fail-closed: the project and task
 * echoes, the scope/reference shape, bounded displayable times, the
 * source-specific null and derived-value rules and the bounded advisory hint.
 */
export function parseLiveEtaValue(
  input: unknown,
  expectedProjectId: string,
  expectedTaskId: string,
): LiveEtaValue | null {
  if (!isRecord(input) || !exactKeys(input, LIVE_ETA_VALUE_KEYS)) {
    return null;
  }
  if (input.project_id !== expectedProjectId || input.task_id !== expectedTaskId) {
    return null;
  }
  if (typeof input.scope !== 'string' || !(ETA_SCOPES as readonly string[]).includes(input.scope)) {
    return null;
  }
  const scope = input.scope as EtaScope;
  if (typeof input.scope_ref !== 'string' || !isScopeRefValid(scope, input.scope_ref)) {
    return null;
  }
  if (
    typeof input.source !== 'string' ||
    !(ETA_SOURCES as readonly string[]).includes(input.source)
  ) {
    return null;
  }
  const source = input.source as EtaSource;
  if (
    typeof input.coarse_stage !== 'string' ||
    !(LIVE_ETA_COARSE_STAGES as readonly string[]).includes(input.coarse_stage)
  ) {
    return null;
  }
  const coarseStage = input.coarse_stage as LiveEtaCoarseStage;
  if (
    !isBoundSeconds(input.computed_at) ||
    !isNullOrBoundSeconds(input.estimated_at) ||
    !isNullOrBoundSeconds(input.rounded_estimated_at) ||
    !isNullOrBoundSeconds(input.remaining_seconds) ||
    !isNullOrBoundSeconds(input.earliest_at) ||
    !isNullOrBoundSeconds(input.latest_at)
  ) {
    return null;
  }
  const sampleSize = input.sample_size;
  if (sampleSize !== null && !(isU32(sampleSize) && sampleSize >= 1)) {
    return null;
  }
  const agentHint = parseEtaHint(input.agent_hint);
  if (agentHint === undefined) {
    return null;
  }
  const computedAt = input.computed_at;
  const estimatedAt = input.estimated_at;
  const rounded = input.rounded_estimated_at;
  const remaining = input.remaining_seconds;
  const earliest = input.earliest_at;
  const latest = input.latest_at;
  if (source === 'unknown' || source === 'agent estimate') {
    if (
      estimatedAt !== null ||
      rounded !== null ||
      remaining !== null ||
      earliest !== null ||
      latest !== null ||
      coarseStage !== 'unknown' ||
      sampleSize !== null
    ) {
      return null;
    }
    if (source === 'agent estimate' && agentHint === null) {
      return null;
    }
  } else {
    if (estimatedAt === null || rounded === null || remaining === null) {
      return null;
    }
    if (rounded !== roundEtaToFiveMinutes(estimatedAt)) {
      return null;
    }
    if (remaining !== Math.max(0, estimatedAt - computedAt)) {
      return null;
    }
    if (coarseStage !== WIRE_FOR_DISPLAY_STAGE[etaCoarseStage(remaining)]) {
      return null;
    }
    if (source === 'deadline') {
      if (earliest !== null || latest !== estimatedAt || sampleSize !== null) {
        return null;
      }
    } else {
      if (
        earliest === null ||
        latest === null ||
        sampleSize === null ||
        earliest > estimatedAt ||
        latest < estimatedAt ||
        sampleSize < LIVE_ETA_MIN_HISTORICAL_SAMPLES
      ) {
        return null;
      }
    }
  }
  return {
    project_id: expectedProjectId,
    task_id: expectedTaskId,
    scope,
    scope_ref: input.scope_ref,
    source,
    computed_at: computedAt,
    estimated_at: estimatedAt,
    rounded_estimated_at: rounded,
    remaining_seconds: remaining,
    earliest_at: earliest,
    latest_at: latest,
    coarse_stage: coarseStage,
    agent_hint: agentHint,
    sample_size: sampleSize as number | null,
  };
}

/**
 * Parses the `200` task ETA read response (`{contract_version, project_id,
 * task_id, eta, history}`): exact keys, current wrapper `contract_version` 33,
 * project and task echoes equal to the request, a task-scope `eta` row and at
 * most 64 validated `history` rows. Any drift fails closed as `payload_invalid`.
 */
export function parseLiveEtaResponse(
  input: unknown,
  expectedProjectId: string,
  expectedTaskId: string,
): LiveEtaResult<LiveEtaResponse> {
  const fail = { ok: false as const, label: LIVE_ETA_PAYLOAD_INVALID };
  if (!isLiveProjectToken(expectedProjectId) || !isLiveTaskToken(expectedTaskId)) {
    return fail;
  }
  if (!isRecord(input) || !exactKeys(input, LIVE_ETA_RESPONSE_KEYS)) {
    return fail;
  }
  if (input.contract_version !== LIVE_PRODUCT_API_CONTRACT_VERSION) {
    return fail;
  }
  if (input.project_id !== expectedProjectId || input.task_id !== expectedTaskId) {
    return fail;
  }
  const eta = parseLiveEtaValue(input.eta, expectedProjectId, expectedTaskId);
  if (eta === null || eta.scope !== 'task' || eta.scope_ref !== '') {
    return fail;
  }
  if (!Array.isArray(input.history) || input.history.length > LIVE_ETA_HISTORY_LIMIT) {
    return fail;
  }
  const history: LiveEtaValue[] = [];
  for (const row of input.history) {
    const parsed = parseLiveEtaValue(row, expectedProjectId, expectedTaskId);
    if (parsed === null) {
      return fail;
    }
    history.push(parsed);
  }
  return {
    ok: true,
    value: {
      contract_version: LIVE_PRODUCT_API_CONTRACT_VERSION,
      project_id: expectedProjectId,
      task_id: expectedTaskId,
      eta,
      history,
    },
  };
}

/**
 * Reads one task ETA read model (`GET /api/v1/projects/{project}/tasks/{task}/eta`)
 * with same-origin credentials, `Accept: application/json` and one request per
 * explicit call; the project and task tokens are validated before any request
 * and it never retries automatically. A non-200 answer returns the service's
 * fixed error label.
 */
export async function fetchLiveEta(input: {
  apiBase: string;
  projectId: string;
  taskId: string;
  fetchImpl?: typeof fetch;
}): Promise<LiveEtaResult<LiveEtaResponse>> {
  const base = validateLiveApiBase(input.apiBase);
  if (!base.ok) {
    return base;
  }
  if (!isLiveProjectToken(input.projectId) || !isLiveTaskToken(input.taskId)) {
    return { ok: false, label: LIVE_ETA_PAYLOAD_INVALID };
  }
  let response: Response;
  let text: string;
  try {
    response = await (input.fetchImpl ?? fetch)(
      `${base.value}/api/v1/projects/${input.projectId}/tasks/${input.taskId}/eta`,
      {
        method: 'GET',
        credentials: 'same-origin',
        cache: 'no-store',
        headers: { Accept: 'application/json' },
      },
    );
    text = await response.text();
  } catch {
    return { ok: false, label: 'network_error' };
  }
  let value: unknown;
  try {
    value = JSON.parse(text);
  } catch {
    return { ok: false, label: LIVE_ETA_PAYLOAD_INVALID };
  }
  if (response.status !== 200) {
    const error = (value as { error?: unknown } | null)?.error;
    return {
      ok: false,
      label: typeof error === 'string' ? error : LIVE_ETA_PAYLOAD_INVALID,
    };
  }
  return parseLiveEtaResponse(value, input.projectId, input.taskId);
}

/** Primary `ca. HH:MM` text on the 5-minute grid; `null` when no value exists. */
export function liveEtaPrimaryText(
  value: LiveEtaValue,
  referenceUnixSeconds: number,
  timeZone?: string,
): string | null {
  if (value.rounded_estimated_at === null) {
    return null;
  }
  const clock = formatEtaClock(value.rounded_estimated_at, referenceUnixSeconds, timeZone);
  return clock === null ? null : `ca. ${clock}`;
}

/** Recorded uncertainty window text; exact bounds, never a second estimate. */
export function liveEtaWindowText(
  value: LiveEtaValue,
  referenceUnixSeconds: number,
  timeZone?: string,
): string {
  const earliest =
    value.earliest_at === null
      ? null
      : formatEtaClock(value.earliest_at, referenceUnixSeconds, timeZone);
  const latest =
    value.latest_at === null
      ? null
      : formatEtaClock(value.latest_at, referenceUnixSeconds, timeZone);
  if (earliest === null && latest === null) {
    return 'No window recorded';
  }
  if (earliest === null) {
    return `Latest bound ${latest} · no lower bound recorded`;
  }
  if (latest === null) {
    return `Earliest bound ${earliest} · no upper bound recorded`;
  }
  return `${earliest} to ${latest}`;
}
