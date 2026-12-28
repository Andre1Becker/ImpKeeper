/**
 * Projects and agent profiles of the live view (registry contracts, product
 * API version 19): strict parsers and requests.
 */
import { LIVE_PRODUCT_API_CONTRACT_VERSION, validateLiveApiBase } from './live';

export const LIVE_POLICY_PRESETS = [
  'local_only',
  'approved_providers',
  'standard',
  'restricted',
] as const;
export const LIVE_AUTONOMY_LEVELS = [
  'observer',
  'assistant',
  'developer',
  'operator',
  'autonomous',
] as const;

export interface LiveAgentProfile {
  slug: string;
  name: string;
  instructions: string;
  preferred_model: string | null;
  autonomy_level: string;
  created_at: number;
}

export interface LiveProject {
  slug: string;
  name: string;
  root: string;
  policy_preset: string;
  data_class: string;
  agent_profile: string;
  /** `null`: not opted in to knowledge indexing. */
  indexing: { include: string[]; exclude: string[] } | null;
  created_at: number;
}

export interface LiveRegistryList {
  projects: LiveProject[];
  profiles: LiveAgentProfile[];
  truncated: boolean;
}

export type LiveRegistryResult<T> = { ok: true; value: T } | { ok: false; label: string };

type Kind = 'string' | 'number' | 'optional' | 'indexing';

const PROJECT: Record<keyof LiveProject, Kind> = {
  slug: 'string',
  name: 'string',
  root: 'string',
  policy_preset: 'string',
  data_class: 'string',
  agent_profile: 'string',
  indexing: 'indexing',
  created_at: 'number',
};
const PROFILE: Record<keyof LiveAgentProfile, Kind> = {
  slug: 'string',
  name: 'string',
  instructions: 'string',
  preferred_model: 'optional',
  autonomy_level: 'string',
  created_at: 'number',
};

function record(value: unknown, keys: string[]): Record<string, unknown> | null {
  if (typeof value !== 'object' || value === null || Array.isArray(value)) {
    return null;
  }
  const own = Object.keys(value);
  return own.length === keys.length && keys.every((key) => own.includes(key))
    ? (value as Record<string, unknown>)
    : null;
}

function indexing(value: unknown): boolean {
  if (value === null) {
    return true;
  }
  const found = record(value, ['include', 'exclude']);
  return (
    found !== null &&
    Object.values(found).every(
      (list) => Array.isArray(list) && list.every((entry) => typeof entry === 'string'),
    )
  );
}

function row(value: unknown, fields: Record<string, Kind>): boolean {
  const found = record(value, Object.keys(fields));
  return (
    found !== null &&
    Object.entries(fields).every(([key, kind]) =>
      kind === 'indexing'
        ? indexing(found[key])
        : kind === 'optional'
          ? found[key] === null || typeof found[key] === 'string'
          : typeof found[key] === kind,
    )
  );
}

interface Request {
  apiBase: string;
  csrfToken: string;
  fetchImpl?: typeof fetch;
}

/** One request; an error answers with the service's label. Never retried. */
async function call(
  input: Request,
  path: string,
  draft?: Record<string, string>,
): Promise<LiveRegistryResult<unknown>> {
  const base = validateLiveApiBase(input.apiBase);
  if (!base.ok) {
    return base;
  }
  let response: Response;
  let value: unknown;
  try {
    response = await (input.fetchImpl ?? fetch)(`${base.value}${path}`, {
      method: draft === undefined ? 'GET' : 'POST',
      credentials: 'same-origin',
      cache: 'no-store',
      headers:
        draft === undefined
          ? { Accept: 'application/json' }
          : {
              Accept: 'application/json',
              'Content-Type': 'application/json',
              'X-CSRF-Token': input.csrfToken,
            },
      ...(draft === undefined ? {} : { body: JSON.stringify(draft) }),
    });
    value = JSON.parse(await response.text());
  } catch {
    return { ok: false, label: 'network_error' };
  }
  if (response.status === (draft === undefined ? 200 : 201)) {
    return { ok: true, value };
  }
  const error = (value as { error?: unknown } | null)?.error;
  return { ok: false, label: typeof error === 'string' ? error : 'payload_invalid' };
}

async function list<T>(
  input: Request,
  path: string,
  key: string,
  fields: Record<string, Kind>,
): Promise<LiveRegistryResult<{ rows: T[]; truncated: boolean }>> {
  const answer = await call(input, path);
  if (!answer.ok) {
    return answer;
  }
  const body = record(answer.value, ['contract_version', key, 'truncated']);
  const rows = body?.[key];
  return body !== null &&
    body.contract_version === LIVE_PRODUCT_API_CONTRACT_VERSION &&
    typeof body.truncated === 'boolean' &&
    Array.isArray(rows) &&
    rows.every((entry) => row(entry, fields))
    ? { ok: true, value: { rows: rows as T[], truncated: body.truncated } }
    : { ok: false, label: 'payload_invalid' };
}

export async function fetchLiveRegistry(
  input: Request,
): Promise<LiveRegistryResult<LiveRegistryList>> {
  const projects = await list<LiveProject>(input, '/api/v1/projects', 'projects', PROJECT);
  if (!projects.ok) {
    return projects;
  }
  const profiles = await list<LiveAgentProfile>(
    input,
    '/api/v1/agent-profiles',
    'agent_profiles',
    PROFILE,
  );
  if (!profiles.ok) {
    return profiles;
  }
  return {
    ok: true,
    value: {
      projects: projects.value.rows,
      profiles: profiles.value.rows,
      truncated: projects.value.truncated || profiles.value.truncated,
    },
  };
}

/** Creates one record; empty optional fields are left to the service defaults. */
export async function createLiveRecord(
  input: Request & { kind: 'projects' | 'agent-profiles'; draft: Record<string, string> },
): Promise<LiveRegistryResult<{ auditRecorded: boolean }>> {
  const draft = Object.fromEntries(Object.entries(input.draft).filter(([, value]) => value !== ''));
  const answer = await call(input, `/api/v1/${input.kind}`, draft);
  if (!answer.ok) {
    return answer;
  }
  const body = answer.value as { audit_recorded?: unknown } | null;
  return { ok: true, value: { auditRecorded: body?.audit_recorded !== false } };
}
