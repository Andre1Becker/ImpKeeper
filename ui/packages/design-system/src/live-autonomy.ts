/**
 * Live project autonomy override management of the workbench (beta U4): strict
 * client over the product API contract-version-34 `GET`/`POST
 * `/api/v1/projects/{project}/autonomy` management route pair. The parser
 * validates the exact wrappers and the five-key state `{scope, slug, override,
 * effective, source}` fail-closed, requires the project echo to equal the
 * request, and sends the last-read `override` value as the `expected_version`
 * stale-write token; a `409 autonomy_conflict` refusal is surfaced and nothing
 * is retried automatically.
 */
import { LIVE_PRODUCT_API_CONTRACT_VERSION, isLiveProjectToken, validateLiveApiBase } from './live';
import { LIVE_AUTONOMY_LEVELS } from './live-registry';

export const LIVE_AUTONOMY_PAYLOAD_INVALID = 'payload_invalid';
/** The fixed `409` stale-write refusal label of the route pair. */
export const LIVE_AUTONOMY_CONFLICT = 'autonomy_conflict';
export type LiveAutonomyLevel = (typeof LIVE_AUTONOMY_LEVELS)[number];
export const LIVE_AUTONOMY_LEVEL_LABELS: Record<LiveAutonomyLevel, string> = {
  observer: 'Observer',
  assistant: 'Assistant',
  developer: 'Developer',
  operator: 'Operator',
  autonomous: 'Autonomous',
};
export const LIVE_AUTONOMY_SOURCES = [
  'project_override',
  'profile_override',
  'profile',
  'default',
] as const;
export type LiveAutonomySource = (typeof LIVE_AUTONOMY_SOURCES)[number];
export const LIVE_AUTONOMY_SOURCE_LABELS: Record<LiveAutonomySource, string> = {
  project_override: 'Project override',
  profile_override: 'Profile override',
  profile: 'Profile creation level',
  default: 'Default',
};
export const LIVE_AUTONOMY_ACTIONS = ['set', 'clear'] as const;
export type LiveAutonomyAction = (typeof LIVE_AUTONOMY_ACTIONS)[number];
export const LIVE_AUTONOMY_STATE_KEYS = [
  'scope',
  'slug',
  'override',
  'effective',
  'source',
] as const;
export const LIVE_AUTONOMY_RESPONSE_KEYS = ['contract_version', 'project_id', 'autonomy'] as const;
export const LIVE_AUTONOMY_WRITE_RESPONSE_KEYS = [
  'contract_version',
  'project_id',
  'action',
  'autonomy',
  'audit_recorded',
] as const;
export const LIVE_AUTONOMY_SET_BODY_KEYS = ['action', 'level', 'expected_version'] as const;
export const LIVE_AUTONOMY_CLEAR_BODY_KEYS = ['action', 'expected_version'] as const;
const LIVE_AUTONOMY_SLUG = /^[A-Za-z0-9_-]{1,64}$/;

export interface LiveAutonomyState {
  scope: 'project';
  slug: string;
  override: LiveAutonomyLevel | null;
  effective: LiveAutonomyLevel;
  source: LiveAutonomySource;
}

export interface LiveAutonomyResponse {
  contract_version: number;
  project_id: string;
  autonomy: LiveAutonomyState;
}

export interface LiveAutonomyWriteResponse {
  contract_version: number;
  project_id: string;
  action: LiveAutonomyAction;
  autonomy: LiveAutonomyState;
  audit_recorded: boolean;
}

export type LiveAutonomyResult<T> = { ok: true; value: T } | { ok: false; label: string };

function isRecord(input: unknown): input is Record<string, unknown> {
  return typeof input === 'object' && input !== null && !Array.isArray(input);
}

function exactKeys(input: Record<string, unknown>, keys: readonly string[]): boolean {
  const own = Object.keys(input);
  return own.length === keys.length && keys.every((key) => Object.hasOwn(input, key));
}

function isLevel(value: unknown): value is LiveAutonomyLevel {
  return typeof value === 'string' && (LIVE_AUTONOMY_LEVELS as readonly string[]).includes(value);
}

function isSource(value: unknown): value is LiveAutonomySource {
  return typeof value === 'string' && (LIVE_AUTONOMY_SOURCES as readonly string[]).includes(value);
}

/**
 * The state `slug` must equal the requested project id, ASCII
 * case-insensitive, matching the server's `COLLATE NOCASE` project slug echo
 * check.
 */
function slugMatchesProject(slug: string, projectId: string): boolean {
  return slug.toLowerCase() === projectId.toLowerCase();
}

/**
 * Validates one five-key autonomy state `{scope, slug, override, effective,
 * source}` fail-closed: `scope` is `project`, `slug` is a bounded project
 * slug, `override` is `null` or one of the five levels, `effective` is one of
 * the five levels and `source` is one of the four fixed source labels. Any
 * missing or extra key, wrong type or unknown label returns `null`.
 */
export function parseLiveAutonomyState(input: unknown): LiveAutonomyState | null {
  if (!isRecord(input) || !exactKeys(input, LIVE_AUTONOMY_STATE_KEYS)) {
    return null;
  }
  if (input.scope !== 'project') {
    return null;
  }
  if (typeof input.slug !== 'string' || !LIVE_AUTONOMY_SLUG.test(input.slug)) {
    return null;
  }
  const override = input.override;
  if (override !== null && !isLevel(override)) {
    return null;
  }
  if (!isLevel(input.effective) || !isSource(input.source)) {
    return null;
  }
  return {
    scope: 'project',
    slug: input.slug,
    override,
    effective: input.effective,
    source: input.source,
  };
}

/**
 * Validates the contract-version-34 autonomy read wrapper
 * `{contract_version, project_id, autonomy}`: exact keys, the current wrapper
 * `contract_version`, the requested `project_id` echo, a state `slug` equal to
 * the requested project id (ASCII case-insensitive) and the validated state.
 * Any drift fails closed as `payload_invalid`.
 */
export function parseLiveAutonomyResponse(
  input: unknown,
  expectedProjectId: string,
): LiveAutonomyResult<LiveAutonomyResponse> {
  const fail = { ok: false as const, label: LIVE_AUTONOMY_PAYLOAD_INVALID };
  if (!isLiveProjectToken(expectedProjectId)) {
    return fail;
  }
  if (!isRecord(input) || !exactKeys(input, LIVE_AUTONOMY_RESPONSE_KEYS)) {
    return fail;
  }
  if (input.contract_version !== LIVE_PRODUCT_API_CONTRACT_VERSION) {
    return fail;
  }
  if (input.project_id !== expectedProjectId) {
    return fail;
  }
  const autonomy = parseLiveAutonomyState(input.autonomy);
  if (autonomy === null || !slugMatchesProject(autonomy.slug, expectedProjectId)) {
    return fail;
  }
  return {
    ok: true,
    value: {
      contract_version: LIVE_PRODUCT_API_CONTRACT_VERSION,
      project_id: expectedProjectId,
      autonomy,
    },
  };
}

/**
 * Validates the contract-version-34 autonomy write wrapper
 * `{contract_version, project_id, action, autonomy, audit_recorded}`: exact
 * keys, the current wrapper `contract_version`, the requested `project_id`
 * echo, the requested `action` echo, a boolean `audit_recorded`, a state `slug`
 * equal to the requested project id (ASCII case-insensitive) and the validated
 * state. Any drift fails closed as `payload_invalid`.
 */
export function parseLiveAutonomyWriteResponse(
  input: unknown,
  expectedProjectId: string,
  expectedAction: LiveAutonomyAction,
): LiveAutonomyResult<LiveAutonomyWriteResponse> {
  const fail = { ok: false as const, label: LIVE_AUTONOMY_PAYLOAD_INVALID };
  if (!isLiveProjectToken(expectedProjectId)) {
    return fail;
  }
  if (expectedAction !== 'set' && expectedAction !== 'clear') {
    return fail;
  }
  if (!isRecord(input) || !exactKeys(input, LIVE_AUTONOMY_WRITE_RESPONSE_KEYS)) {
    return fail;
  }
  if (input.contract_version !== LIVE_PRODUCT_API_CONTRACT_VERSION) {
    return fail;
  }
  if (input.project_id !== expectedProjectId) {
    return fail;
  }
  if (input.action !== expectedAction) {
    return fail;
  }
  if (typeof input.audit_recorded !== 'boolean') {
    return fail;
  }
  const autonomy = parseLiveAutonomyState(input.autonomy);
  if (autonomy === null || !slugMatchesProject(autonomy.slug, expectedProjectId)) {
    return fail;
  }
  return {
    ok: true,
    value: {
      contract_version: LIVE_PRODUCT_API_CONTRACT_VERSION,
      project_id: expectedProjectId,
      action: expectedAction,
      autonomy,
      audit_recorded: input.audit_recorded,
    },
  };
}

/**
 * Reads the stored project autonomy override
 * (`GET /api/v1/projects/{project}/autonomy`) with same-origin credentials,
 * `Accept: application/json` and one request per explicit call; the project
 * token is validated before any request and it never retries automatically. A
 * non-200 answer returns the service's fixed error label.
 */
export async function fetchLiveProjectAutonomy(input: {
  apiBase: string;
  projectId: string;
  fetchImpl?: typeof fetch;
}): Promise<LiveAutonomyResult<LiveAutonomyResponse>> {
  const base = validateLiveApiBase(input.apiBase);
  if (!base.ok) {
    return base;
  }
  if (!isLiveProjectToken(input.projectId)) {
    return { ok: false, label: LIVE_AUTONOMY_PAYLOAD_INVALID };
  }
  let response: Response;
  let text: string;
  try {
    response = await (input.fetchImpl ?? fetch)(
      `${base.value}/api/v1/projects/${input.projectId}/autonomy`,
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
    return { ok: false, label: LIVE_AUTONOMY_PAYLOAD_INVALID };
  }
  if (response.status !== 200) {
    const error = (value as { error?: unknown } | null)?.error;
    return {
      ok: false,
      label: typeof error === 'string' ? error : LIVE_AUTONOMY_PAYLOAD_INVALID,
    };
  }
  return parseLiveAutonomyResponse(value, input.projectId);
}

/**
 * Writes the stored project autonomy override
 * (`POST /api/v1/projects/{project}/autonomy`) with the in-memory
 * `X-CSRF-Token`, the exact-key body `{"action":"set","level",
 * "expected_version"}` or `{"action":"clear","expected_version"}` where
 * `expected_version` is the `override` value last read (a level token or
 * `null`), and one request per explicit call; every input is validated before
 * any request and it never retries automatically. A non-200 answer returns the
 * service's fixed error label (`autonomy_conflict` for a stale write).
 */
export async function writeLiveProjectAutonomy(input: {
  apiBase: string;
  projectId: string;
  csrfToken: string;
  action: LiveAutonomyAction;
  /** The new level for `set`; absent or `null` for `clear`. */
  level?: LiveAutonomyLevel | null;
  /** The stale-write token: the last-read `override` value (a level or `null`). */
  expectedVersion: LiveAutonomyLevel | null;
  fetchImpl?: typeof fetch;
}): Promise<LiveAutonomyResult<LiveAutonomyWriteResponse>> {
  const base = validateLiveApiBase(input.apiBase);
  if (!base.ok) {
    return base;
  }
  if (!isLiveProjectToken(input.projectId) || input.csrfToken.length === 0) {
    return { ok: false, label: LIVE_AUTONOMY_PAYLOAD_INVALID };
  }
  if (input.action !== 'set' && input.action !== 'clear') {
    return { ok: false, label: LIVE_AUTONOMY_PAYLOAD_INVALID };
  }
  if (input.expectedVersion !== null && !isLevel(input.expectedVersion)) {
    return { ok: false, label: LIVE_AUTONOMY_PAYLOAD_INVALID };
  }
  let body: Record<string, unknown>;
  if (input.action === 'set') {
    if (input.level === undefined || input.level === null || !isLevel(input.level)) {
      return { ok: false, label: LIVE_AUTONOMY_PAYLOAD_INVALID };
    }
    body = { action: 'set', level: input.level, expected_version: input.expectedVersion };
  } else {
    if (input.level !== undefined && input.level !== null) {
      return { ok: false, label: LIVE_AUTONOMY_PAYLOAD_INVALID };
    }
    body = { action: 'clear', expected_version: input.expectedVersion };
  }
  let response: Response;
  let text: string;
  try {
    response = await (input.fetchImpl ?? fetch)(
      `${base.value}/api/v1/projects/${input.projectId}/autonomy`,
      {
        method: 'POST',
        credentials: 'same-origin',
        cache: 'no-store',
        headers: {
          Accept: 'application/json',
          'Content-Type': 'application/json',
          'X-CSRF-Token': input.csrfToken,
        },
        body: JSON.stringify(body),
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
    return { ok: false, label: LIVE_AUTONOMY_PAYLOAD_INVALID };
  }
  if (response.status !== 200) {
    const error = (value as { error?: unknown } | null)?.error;
    return {
      ok: false,
      label: typeof error === 'string' ? error : LIVE_AUTONOMY_PAYLOAD_INVALID,
    };
  }
  return parseLiveAutonomyWriteResponse(value, input.projectId, input.action);
}
