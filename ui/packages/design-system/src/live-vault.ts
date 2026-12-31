/**
 * Live vault controls of the workbench (beta U3, ADR 0213): strict parser and
 * requests for the owner-only vault status read and the lock/unlock writes.
 * The passphrase travels in the request body only and is never parsed back.
 */
import { LIVE_PRODUCT_API_CONTRACT_VERSION, validateLiveApiBase } from './live';

export interface LiveVaultStatus {
  contract_version: number;
  locked: boolean;
}

export type LiveVaultResult<T> = { ok: true; value: T } | { ok: false; label: string };

interface Request {
  apiBase: string;
  csrfToken: string;
  fetchImpl?: typeof fetch;
}

/** Exact two-key body: `contract_version` at the mirrored version and a boolean
 * `locked`. Anything else fails closed. */
export function parseLiveVaultStatus(value: unknown): LiveVaultStatus | null {
  if (typeof value !== 'object' || value === null || Array.isArray(value)) {
    return null;
  }
  const record = value as Record<string, unknown>;
  if (Object.keys(record).length !== 2) {
    return null;
  }
  if (!Object.hasOwn(record, 'contract_version') || !Object.hasOwn(record, 'locked')) {
    return null;
  }
  if (record.contract_version !== LIVE_PRODUCT_API_CONTRACT_VERSION) {
    return null;
  }
  if (typeof record.locked !== 'boolean') {
    return null;
  }
  return { contract_version: LIVE_PRODUCT_API_CONTRACT_VERSION, locked: record.locked };
}

/** One request; an error answers with the service's label. Never retried. */
async function call(
  input: Request,
  path: string,
  body?: Record<string, string>,
): Promise<LiveVaultResult<unknown>> {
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

function parsed(result: LiveVaultResult<unknown>): LiveVaultResult<LiveVaultStatus> {
  if (!result.ok) {
    return result;
  }
  const status = parseLiveVaultStatus(result.value);
  return status === null ? { ok: false, label: 'payload_invalid' } : { ok: true, value: status };
}

export async function fetchLiveVault(input: Request): Promise<LiveVaultResult<LiveVaultStatus>> {
  return parsed(await call(input, '/api/v1/vault'));
}

export async function lockLiveVault(input: Request): Promise<LiveVaultResult<LiveVaultStatus>> {
  return parsed(await call(input, '/api/v1/vault/lock', {}));
}

export async function unlockLiveVault(
  input: Request & { passphrase: string },
): Promise<LiveVaultResult<LiveVaultStatus>> {
  return parsed(await call(input, '/api/v1/vault/unlock', { passphrase: input.passphrase }));
}
