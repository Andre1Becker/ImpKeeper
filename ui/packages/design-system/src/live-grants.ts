/**
 * Live interactive grants state of the workbench (beta U3, ADR 0221): strict
 * client over the product API contract-version-35
 * `GET /api/v1/projects/{project}/interactive-grants` read route and the
 * accepted audited revoke route `POST /api/v1/admin/interactive-grants/revoke`.
 * The parser validates the exact four-key wrapper and exact three-key grant
 * rows `{session_id, scope, revoked}` fail-closed, requires the project echo to
 * equal the request, and never echoes a session cookie, session token or CSRF
 * token; nothing is retried automatically.
 */
import { LIVE_PRODUCT_API_CONTRACT_VERSION, isLiveProjectToken, validateLiveApiBase } from './live';

export const LIVE_GRANTS_PAYLOAD_INVALID = 'payload_invalid';
export const LIVE_GRANT_SCOPES = ['terminal', 'browser'] as const;
export type LiveGrantScope = (typeof LIVE_GRANT_SCOPES)[number];
export const LIVE_GRANT_SCOPE_LABELS: Record<LiveGrantScope, string> = {
  terminal: 'Terminal',
  browser: 'Browser',
};
export const LIVE_GRANTS_RESPONSE_KEYS = [
  'contract_version',
  'project_id',
  'grants',
  'truncated',
] as const;
export const LIVE_GRANT_KEYS = ['session_id', 'scope', 'revoked'] as const;
export const LIVE_GRANTS_LIMIT = 256;
const LIVE_GRANT_SESSION_ID = /^[A-Za-z0-9_.:-]{1,128}$/;

export interface LiveGrant {
  session_id: string;
  scope: LiveGrantScope;
  revoked: boolean;
}

export interface LiveGrantsResponse {
  contract_version: number;
  project_id: string;
  grants: LiveGrant[];
  truncated: boolean;
}

export type LiveGrantsResult<T> = { ok: true; value: T } | { ok: false; label: string };

function isRecord(input: unknown): input is Record<string, unknown> {
  return typeof input === 'object' && input !== null && !Array.isArray(input);
}

function exactKeys(input: Record<string, unknown>, keys: readonly string[]): boolean {
  const own = Object.keys(input);
  return own.length === keys.length && keys.every((key) => Object.hasOwn(input, key));
}

function isScope(value: unknown): value is LiveGrantScope {
  return typeof value === 'string' && (LIVE_GRANT_SCOPES as readonly string[]).includes(value);
}

/**
 * Validates one three-key grant row `{session_id, scope, revoked}` fail-closed:
 * `session_id` is a bounded token of 1..=128 ASCII alphanumeric or `_ - . :`
 * characters, `scope` is one of the two fixed scope labels and `revoked` is a
 * boolean. Any missing or extra key, wrong type or unknown scope returns
 * `null`.
 */
export function parseLiveGrant(input: unknown): LiveGrant | null {
  if (!isRecord(input) || !exactKeys(input, LIVE_GRANT_KEYS)) {
    return null;
  }
  if (typeof input.session_id !== 'string' || !LIVE_GRANT_SESSION_ID.test(input.session_id)) {
    return null;
  }
  if (!isScope(input.scope) || typeof input.revoked !== 'boolean') {
    return null;
  }
  return {
    session_id: input.session_id,
    scope: input.scope,
    revoked: input.revoked,
  };
}

/**
 * Validates the contract-version-35 interactive grants read wrapper
 * `{contract_version, project_id, grants, truncated}`: exact keys, the current
 * wrapper `contract_version`, the requested `project_id` echo, at most
 * `LIVE_GRANTS_LIMIT` valid rows with unique `session_id` in strictly ascending
 * order, and `truncated` true only when a further grant exists (so it requires
 * the 256-row bound; exactly 256 rows with `truncated: false` is valid). Any
 * drift fails closed as `payload_invalid`.
 */
export function parseLiveGrantsResponse(
  input: unknown,
  expectedProjectId: string,
): LiveGrantsResult<LiveGrantsResponse> {
  const fail = { ok: false as const, label: LIVE_GRANTS_PAYLOAD_INVALID };
  if (!isLiveProjectToken(expectedProjectId)) {
    return fail;
  }
  if (!isRecord(input) || !exactKeys(input, LIVE_GRANTS_RESPONSE_KEYS)) {
    return fail;
  }
  if (input.contract_version !== LIVE_PRODUCT_API_CONTRACT_VERSION) {
    return fail;
  }
  if (input.project_id !== expectedProjectId) {
    return fail;
  }
  if (!Array.isArray(input.grants) || input.grants.length > LIVE_GRANTS_LIMIT) {
    return fail;
  }
  const grants: LiveGrant[] = [];
  for (const row of input.grants) {
    const grant = parseLiveGrant(row);
    if (grant === null) {
      return fail;
    }
    const previous = grants[grants.length - 1];
    if (previous !== undefined && !(previous.session_id < grant.session_id)) {
      return fail;
    }
    grants.push(grant);
  }
  if (typeof input.truncated !== 'boolean') {
    return fail;
  }
  if (input.truncated && grants.length !== LIVE_GRANTS_LIMIT) {
    return fail;
  }
  return {
    ok: true,
    value: {
      contract_version: LIVE_PRODUCT_API_CONTRACT_VERSION,
      project_id: expectedProjectId,
      grants,
      truncated: input.truncated,
    },
  };
}

/**
 * Reads the project's live interactive grant state
 * (`GET /api/v1/projects/{project}/interactive-grants`) with same-origin
 * credentials, `Accept: application/json` and one request per explicit call;
 * the project token is validated before any request and it never retries
 * automatically. A non-200 answer returns the service's fixed error label.
 */
export async function fetchLiveGrants(input: {
  apiBase: string;
  projectId: string;
  fetchImpl?: typeof fetch;
}): Promise<LiveGrantsResult<LiveGrantsResponse>> {
  const base = validateLiveApiBase(input.apiBase);
  if (!base.ok) {
    return base;
  }
  if (!isLiveProjectToken(input.projectId)) {
    return { ok: false, label: LIVE_GRANTS_PAYLOAD_INVALID };
  }
  let response: Response;
  let text: string;
  try {
    response = await (input.fetchImpl ?? fetch)(
      `${base.value}/api/v1/projects/${input.projectId}/interactive-grants`,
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
    return { ok: false, label: LIVE_GRANTS_PAYLOAD_INVALID };
  }
  if (response.status !== 200) {
    const error = (value as { error?: unknown } | null)?.error;
    return {
      ok: false,
      label: typeof error === 'string' ? error : LIVE_GRANTS_PAYLOAD_INVALID,
    };
  }
  return parseLiveGrantsResponse(value, input.projectId);
}

/**
 * Revokes one interactive grant through the accepted audited WP02 owner route
 * (`POST /api/v1/admin/interactive-grants/revoke`): validates the session id
 * token and the non-empty CSRF token before any request, sends one same-origin
 * request with the exact-key body `{"session_id":"..."}` and the in-memory
 * `X-CSRF-Token`, requires status `200` and the exact `{"revoked":true}`
 * acknowledgement, fails closed as `payload_invalid` on a drifted answer and
 * never retries automatically.
 */
export async function revokeLiveGrant(input: {
  apiBase: string;
  csrfToken: string;
  sessionId: string;
  fetchImpl?: typeof fetch;
}): Promise<LiveGrantsResult<{ revoked: true }>> {
  const base = validateLiveApiBase(input.apiBase);
  if (!base.ok) {
    return base;
  }
  if (!LIVE_GRANT_SESSION_ID.test(input.sessionId) || input.csrfToken.length === 0) {
    return { ok: false, label: LIVE_GRANTS_PAYLOAD_INVALID };
  }
  let response: Response;
  let text: string;
  try {
    response = await (input.fetchImpl ?? fetch)(
      `${base.value}/api/v1/admin/interactive-grants/revoke`,
      {
        method: 'POST',
        credentials: 'same-origin',
        cache: 'no-store',
        headers: {
          Accept: 'application/json',
          'Content-Type': 'application/json',
          'X-CSRF-Token': input.csrfToken,
        },
        body: JSON.stringify({ session_id: input.sessionId }),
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
    return { ok: false, label: LIVE_GRANTS_PAYLOAD_INVALID };
  }
  if (response.status !== 200) {
    const error = (value as { error?: unknown } | null)?.error;
    return {
      ok: false,
      label: typeof error === 'string' ? error : LIVE_GRANTS_PAYLOAD_INVALID,
    };
  }
  if (!isRecord(value) || !exactKeys(value, ['revoked']) || value.revoked !== true) {
    return { ok: false, label: LIVE_GRANTS_PAYLOAD_INVALID };
  }
  return { ok: true, value: { revoked: true } };
}
