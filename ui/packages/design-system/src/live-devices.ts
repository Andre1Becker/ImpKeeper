/**
 * Device management of the live view (ADR 0176): strict parsers and requests
 * for the owner's device list, worker confirmation and phone pairing link.
 */
import { validateLiveApiBase } from './live';

export interface LiveDevice {
  session_id: string;
  name: string;
  role: string;
  created_at: number;
  expires_at: number;
  current: boolean;
}

export interface LiveWorker {
  worker_id: string;
  name: string;
  type: string;
  source_address: string;
  created_at: number;
  state: 'pending' | 'confirmed';
  last_status: string | null;
  last_seen_at: number | null;
}

export interface LiveDeviceList {
  devices: LiveDevice[];
  workers: LiveWorker[];
  devices_truncated: boolean;
  workers_truncated: boolean;
  can_pair_phone: boolean;
  can_confirm_workers: boolean;
}

export interface LivePairingLink {
  origin: string;
  expires_at: number;
  expires_in_seconds: number;
  /** QR modules, one string of `0` and `1` per row. */
  modules: string[];
}

export type LiveDeviceResult<T> = { ok: true; value: T } | { ok: false; label: string };

type Check = (value: unknown) => boolean;

const text: Check = (value) => typeof value === 'string';
const count: Check = (value) => Number.isSafeInteger(value) && (value as number) >= 0;
const flag: Check = (value) => typeof value === 'boolean';
const orNull =
  (check: Check): Check =>
  (value) =>
    value === null || check(value);

/** True when `value` has exactly the checked keys. */
function shaped(value: unknown, checks: Record<string, Check>): boolean {
  if (typeof value !== 'object' || value === null || Array.isArray(value)) {
    return false;
  }
  const record = value as Record<string, unknown>;
  return (
    Object.keys(record).length === Object.keys(checks).length &&
    Object.entries(checks).every(([key, check]) => Object.hasOwn(record, key) && check(record[key]))
  );
}

const rows =
  (checks: Record<string, Check>): Check =>
  (value) =>
    Array.isArray(value) && value.every((row) => shaped(row, checks));

const LIST: Record<string, Check> = {
  devices: rows({
    session_id: text,
    name: text,
    role: text,
    created_at: count,
    expires_at: count,
    current: flag,
  }),
  workers: rows({
    worker_id: text,
    name: text,
    type: text,
    source_address: text,
    created_at: count,
    state: (value) => value === 'pending' || value === 'confirmed',
    last_status: orNull(text),
    last_seen_at: orNull(count),
  }),
  devices_truncated: flag,
  workers_truncated: flag,
  can_pair_phone: flag,
  can_confirm_workers: flag,
};

const LINK: Record<string, Check> = {
  origin: text,
  expires_at: count,
  expires_in_seconds: (value) => count(value) && (value as number) <= 600,
  modules: (value) =>
    Array.isArray(value) &&
    value.length >= 21 &&
    value.length <= 177 &&
    value.every(
      (row) => typeof row === 'string' && row.length === value.length && /^[01]+$/.test(row),
    ),
};

interface Request {
  apiBase: string;
  csrfToken: string;
  fetchImpl?: typeof fetch;
}

/** One request; an error answers with the service's label. Never retried. */
async function call(
  input: Request,
  path: string,
  body?: Record<string, string>,
): Promise<LiveDeviceResult<unknown>> {
  const base = validateLiveApiBase(input.apiBase);
  if (!base.ok) {
    return base;
  }
  let response: Response;
  let value: unknown;
  try {
    response = await (input.fetchImpl ?? fetch)(`${base.value}${path}`, {
      method: body === undefined ? 'GET' : 'POST',
      credentials: 'same-origin',
      cache: 'no-store',
      headers:
        body === undefined
          ? { Accept: 'application/json' }
          : {
              Accept: 'application/json',
              'Content-Type': 'application/json',
              'X-CSRF-Token': input.csrfToken,
            },
      ...(body === undefined ? {} : { body: JSON.stringify(body) }),
    });
    value = JSON.parse(await response.text());
  } catch {
    return { ok: false, label: 'network_error' };
  }
  if (response.status === 200) {
    return { ok: true, value };
  }
  const error = (value as { error?: unknown } | null)?.error;
  return { ok: false, label: typeof error === 'string' ? error : 'payload_invalid' };
}

async function parsed<T>(
  result: Promise<LiveDeviceResult<unknown>>,
  checks: Record<string, Check>,
): Promise<LiveDeviceResult<T>> {
  const answer = await result;
  if (!answer.ok) {
    return answer;
  }
  return shaped(answer.value, checks)
    ? { ok: true, value: answer.value as T }
    : { ok: false, label: 'payload_invalid' };
}

export function fetchLiveDevices(input: Request): Promise<LiveDeviceResult<LiveDeviceList>> {
  return parsed(call(input, '/api/v1/admin/devices'), LIST);
}

export function issueLivePairingLink(
  input: Request & { project: string },
): Promise<LiveDeviceResult<LivePairingLink>> {
  return parsed(call(input, '/api/v1/admin/pairing-link', { project_id: input.project }), LINK);
}

export function changeLiveWorker(
  input: Request & { action: 'confirm' | 'revoke'; workerId: string },
): Promise<LiveDeviceResult<unknown>> {
  return call(input, `/api/v1/admin/workers/${input.action}`, { worker_id: input.workerId });
}
