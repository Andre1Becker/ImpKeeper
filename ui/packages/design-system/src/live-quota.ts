/**
 * Live quota-usage read of the workbench (beta U4): strict client over the
 * accepted product API `GET /api/v1/projects/{project}/quota-usage` read
 * route. The response shape is parsed by the existing fail-closed
 * `parseQuotaUsageResponse`; this module adds the request boundary and the
 * project-echo check.
 */
import { isLiveProjectToken, validateLiveApiBase } from './live';
import { parseQuotaUsageResponse, type QuotaUsageResponse } from './quota-usage';

export type LiveQuotaResult<T> = { ok: true; value: T } | { ok: false; label: string };

export const LIVE_QUOTA_PAYLOAD_INVALID = 'payload_invalid';

/**
 * Parses the `200` quota-usage response (`{contract_version, project_id,
 * snapshots, truncated}`): exact keys, the project echo must equal the
 * requested project, at most 256 rows with no duplicate snapshot identity and
 * `truncated: true` only at 256 rows. Any drift fails closed as
 * `payload_invalid`.
 */
export function parseLiveQuotaResponse(
  input: unknown,
  expectedProjectId: string,
): LiveQuotaResult<QuotaUsageResponse> {
  if (!isLiveProjectToken(expectedProjectId)) {
    return { ok: false, label: LIVE_QUOTA_PAYLOAD_INVALID };
  }
  const parsed = parseQuotaUsageResponse(input);
  if (!parsed.ok) {
    return { ok: false, label: LIVE_QUOTA_PAYLOAD_INVALID };
  }
  if (parsed.value.project_id !== expectedProjectId) {
    return { ok: false, label: LIVE_QUOTA_PAYLOAD_INVALID };
  }
  return parsed;
}

/**
 * Reads the project's latest recorded quota snapshots (`GET
 * /api/v1/projects/{project}/quota-usage`) with same-origin credentials,
 * `Accept: application/json` and no request parameters, query or body. The
 * project token is validated before any request; the helper performs exactly
 * one request per explicit call and never retries automatically. A non-200
 * answer returns the service's fixed error label.
 */
export async function listLiveQuotaUsage(input: {
  apiBase: string;
  projectId: string;
  fetchImpl?: typeof fetch;
}): Promise<LiveQuotaResult<QuotaUsageResponse>> {
  const base = validateLiveApiBase(input.apiBase);
  if (!base.ok) {
    return base;
  }
  if (!isLiveProjectToken(input.projectId)) {
    return { ok: false, label: LIVE_QUOTA_PAYLOAD_INVALID };
  }
  let response: Response;
  let value: unknown;
  try {
    response = await (input.fetchImpl ?? fetch)(
      `${base.value}/api/v1/projects/${input.projectId}/quota-usage`,
      {
        method: 'GET',
        credentials: 'same-origin',
        cache: 'no-store',
        headers: { Accept: 'application/json' },
      },
    );
    value = JSON.parse(await response.text());
  } catch {
    return { ok: false, label: 'network_error' };
  }
  if (response.status !== 200) {
    const error = (value as { error?: unknown } | null)?.error;
    return { ok: false, label: typeof error === 'string' ? error : LIVE_QUOTA_PAYLOAD_INVALID };
  }
  return parseLiveQuotaResponse(value, input.projectId);
}
