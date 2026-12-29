/**
 * Doctor report of the served installation (product API version 28): strict
 * bounded parser and the one read request. The route publishes no check detail.
 */
import { LIVE_PRODUCT_API_CONTRACT_VERSION, validateLiveApiBase } from './live';

export const LIVE_DOCTOR_SEVERITIES = ['ok', 'info', 'warn', 'fail'] as const;
export type LiveDoctorSeverity = (typeof LIVE_DOCTOR_SEVERITIES)[number];
const MAX_CHECKS = 32;
const MAX_TEXT_CHARS = 2048;

export interface LiveDoctorCheck {
  id: string;
  severity: LiveDoctorSeverity;
  message: string;
  remediation: string | null;
}

export interface LiveDoctorReportValue {
  passed: boolean;
  summary: Record<LiveDoctorSeverity, number>;
  checks: LiveDoctorCheck[];
}

export type LiveDoctorResult =
  { ok: true; value: LiveDoctorReportValue } | { ok: false; label: string };

const INVALID: LiveDoctorResult = { ok: false, label: 'payload_invalid' };

function exact(value: unknown, keys: readonly string[]): value is Record<string, unknown> {
  return (
    typeof value === 'object' &&
    value !== null &&
    !Array.isArray(value) &&
    Object.keys(value).length === keys.length &&
    keys.every((key) => Object.hasOwn(value, key))
  );
}

const text = (value: unknown): value is string =>
  typeof value === 'string' && [...value].length <= MAX_TEXT_CHARS;

function isCheck(value: unknown): value is LiveDoctorCheck {
  return (
    exact(value, ['id', 'severity', 'message', 'remediation']) &&
    text(value.id) &&
    (LIVE_DOCTOR_SEVERITIES as readonly unknown[]).includes(value.severity) &&
    text(value.message) &&
    (value.remediation === null || text(value.remediation))
  );
}

export function parseLiveDoctor(input: unknown): LiveDoctorResult {
  const keys = [
    'contract_version',
    'doctor_contract_version',
    'strict',
    'passed',
    'summary',
    'checks',
  ];
  if (!exact(input, keys)) {
    return INVALID;
  }
  const { summary, checks, passed } = input;
  if (
    input.contract_version !== LIVE_PRODUCT_API_CONTRACT_VERSION ||
    input.doctor_contract_version !== 1 ||
    input.strict !== false ||
    !exact(summary, LIVE_DOCTOR_SEVERITIES) ||
    !Array.isArray(checks) ||
    checks.length === 0 ||
    checks.length > MAX_CHECKS ||
    !checks.every(isCheck) ||
    !LIVE_DOCTOR_SEVERITIES.every(
      (severity) =>
        summary[severity] === checks.filter((check) => check.severity === severity).length,
    ) ||
    passed !== (summary.fail === 0)
  ) {
    return INVALID;
  }
  return {
    ok: true,
    value: {
      passed: passed as boolean,
      summary: summary as LiveDoctorReportValue['summary'],
      checks,
    },
  };
}

export async function fetchLiveDoctor(input: {
  apiBase: string;
  fetchImpl?: typeof fetch;
}): Promise<LiveDoctorResult> {
  const base = validateLiveApiBase(input.apiBase);
  if (!base.ok) {
    return base;
  }
  let status: number;
  let body: string;
  try {
    const response = await (input.fetchImpl ?? fetch)(`${base.value}/api/v1/doctor`, {
      method: 'GET',
      credentials: 'same-origin',
      cache: 'no-store',
      headers: { Accept: 'application/json' },
    });
    status = response.status;
    body = await response.text();
  } catch {
    return { ok: false, label: 'network_error' };
  }
  let value: unknown;
  try {
    value = JSON.parse(body);
  } catch {
    return INVALID;
  }
  if (status === 200) {
    return parseLiveDoctor(value);
  }
  const error = (value as { error?: unknown } | null)?.error;
  return { ok: false, label: typeof error === 'string' ? error : 'payload_invalid' };
}
