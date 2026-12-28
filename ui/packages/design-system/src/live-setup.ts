/**
 * First-run setup progress of the live view (product API version 24): strict
 * parser and the one read request. The route names steps, never their details.
 */
import { LIVE_PRODUCT_API_CONTRACT_VERSION, validateLiveApiBase } from './live';

/** Mirrors `SETUP_STEPS` of the storage setup record, in setup order. */
export const LIVE_SETUP_STEPS = [
  'deployment_mode',
  'owner_authentication',
  'vault',
  'agent_profiles',
  'projects',
] as const;
export const LIVE_SETUP_PHASES = [
  'not_started',
  'partial',
  'awaiting_activation',
  'activated',
] as const;

export type LiveSetupStep = (typeof LIVE_SETUP_STEPS)[number];
export type LiveSetupPhase = (typeof LIVE_SETUP_PHASES)[number];

export interface LiveSetupProgress {
  phase: LiveSetupPhase;
  doneSteps: LiveSetupStep[];
  missingSteps: LiveSetupStep[];
}

export type LiveSetupResult = { ok: true; value: LiveSetupProgress } | { ok: false; label: string };

const INVALID: LiveSetupResult = { ok: false, label: 'payload_invalid' };

/** A step list must be a subset of the known steps, in setup order. */
function steps(value: unknown): value is LiveSetupStep[] {
  if (!Array.isArray(value)) {
    return false;
  }
  const known: readonly unknown[] = LIVE_SETUP_STEPS;
  let last = -1;
  return value.every((entry) => {
    const index = known.indexOf(entry);
    const ordered = index > last;
    last = index;
    return ordered;
  });
}

export function parseLiveSetup(input: unknown): LiveSetupResult {
  if (typeof input !== 'object' || input === null || Array.isArray(input)) {
    return INVALID;
  }
  const body = input as Record<string, unknown>;
  const { phase, done_steps: done, missing_steps: missing } = body;
  const known: readonly unknown[] = LIVE_SETUP_PHASES;
  if (
    Object.keys(body).length !== 4 ||
    body.contract_version !== LIVE_PRODUCT_API_CONTRACT_VERSION ||
    !known.includes(phase) ||
    !steps(done) ||
    !steps(missing) ||
    done.length + missing.length !== LIVE_SETUP_STEPS.length ||
    done.some((step) => missing.includes(step))
  ) {
    return INVALID;
  }
  const consistent =
    phase === 'not_started'
      ? done.length === 0
      : phase === 'partial'
        ? missing.length > 0
        : missing.length === 0;
  return consistent
    ? {
        ok: true,
        value: { phase: phase as LiveSetupPhase, doneSteps: done, missingSteps: missing },
      }
    : INVALID;
}

export async function fetchLiveSetup(input: {
  apiBase: string;
  fetchImpl?: typeof fetch;
}): Promise<LiveSetupResult> {
  const base = validateLiveApiBase(input.apiBase);
  if (!base.ok) {
    return base;
  }
  let status: number;
  let value: unknown;
  let text: string;
  try {
    const response = await (input.fetchImpl ?? fetch)(`${base.value}/api/v1/setup`, {
      method: 'GET',
      credentials: 'same-origin',
      cache: 'no-store',
      headers: { Accept: 'application/json' },
    });
    status = response.status;
    text = await response.text();
  } catch {
    return { ok: false, label: 'network_error' };
  }
  try {
    value = JSON.parse(text);
  } catch {
    return INVALID;
  }
  if (status === 200) {
    return parseLiveSetup(value);
  }
  const error = (value as { error?: unknown } | null)?.error;
  return { ok: false, label: typeof error === 'string' ? error : 'payload_invalid' };
}
