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

export const LIVE_SETUP_STEP_NAMES: Record<LiveSetupStep, string> = {
  deployment_mode: 'Deployment mode',
  owner_authentication: 'Owner authentication',
  vault: 'Vault',
  agent_profiles: 'Agent profiles',
  projects: 'Projects',
};

/** Manifest version 1 as the setup write routes take it. It names files, never secrets. */
export interface LiveSetupManifest {
  version: 1;
  deployment_mode: string;
  activate: true;
  owner_authentication: { enrollment_token_file: string };
  vault: { file: string; passphrase_file: string; unlock_mode: 'manual' };
  agent_profiles: Record<string, unknown>[];
  projects: Record<string, unknown>[];
}

/** The registry's id rule for a name, so a new project can name its new profile. */
export function liveSetupSlug(name: string): string {
  return name
    .replace(/[A-Z]/g, (letter) => letter.toLowerCase())
    .split(/[^a-z0-9]+/)
    .filter(Boolean)
    .join('-');
}

export interface LiveSetupReview {
  revision: number;
  steps: { step: LiveSetupStep; detail: Record<string, unknown> }[];
  issueEnrollmentToken: boolean;
  initVault: boolean;
  createProfiles: string[];
  createProjects: string[];
  noProviderRoute: boolean;
}

export interface LiveSetupWritten {
  revision: number;
  progress: LiveSetupProgress;
  auditIncomplete: boolean;
}

/** `unknown`: no usable answer, so a write may or may not have taken effect. */
export type LiveSetupAnswer<T> =
  { ok: true; value: T } | { ok: false; label: string; unknown: boolean };

interface SetupRequest {
  apiBase: string;
  csrfToken: string;
  manifest: LiveSetupManifest;
  fetchImpl?: typeof fetch;
}

const unusable = <T>(label: string): LiveSetupAnswer<T> => ({ ok: false, label, unknown: true });

function object(value: unknown): Record<string, unknown> | null {
  return typeof value === 'object' && value !== null && !Array.isArray(value)
    ? (value as Record<string, unknown>)
    : null;
}

/** One request; never retried. */
async function post(
  input: SetupRequest,
  path: string,
  body: object,
  keys: string[],
): Promise<LiveSetupAnswer<Record<string, unknown>>> {
  const base = validateLiveApiBase(input.apiBase);
  if (!base.ok) {
    return { ok: false, label: base.label, unknown: false };
  }
  let status: number;
  let value: Record<string, unknown> | null;
  try {
    const response = await (input.fetchImpl ?? fetch)(`${base.value}/api/v1/setup/${path}`, {
      method: 'POST',
      credentials: 'same-origin',
      cache: 'no-store',
      headers: {
        Accept: 'application/json',
        'Content-Type': 'application/json',
        'X-CSRF-Token': input.csrfToken,
      },
      body: JSON.stringify(body),
    });
    status = response.status;
    value = object(JSON.parse(await response.text()));
  } catch {
    return unusable('network_error');
  }
  if (status !== 200) {
    const error = value?.error;
    return typeof error === 'string'
      ? { ok: false, label: error, unknown: status >= 500 }
      : unusable('payload_invalid');
  }
  return value !== null &&
    Object.keys(value).length === keys.length &&
    keys.every((key) => key in value) &&
    value.contract_version === LIVE_PRODUCT_API_CONTRACT_VERSION &&
    Number.isSafeInteger(value.revision)
    ? { ok: true, value }
    : unusable('payload_invalid');
}

/** What the service would do with the draft. Writes nothing. */
export async function reviewLiveSetup(
  input: SetupRequest,
): Promise<LiveSetupAnswer<LiveSetupReview>> {
  const answer = await post(input, 'review', { manifest: input.manifest }, [
    'contract_version',
    'revision',
    'review',
  ]);
  if (!answer.ok) {
    return answer;
  }
  const review = object(answer.value.review);
  const create = object(review?.create);
  const known: readonly unknown[] = LIVE_SETUP_STEPS;
  const names = (list: unknown): string[] | null =>
    Array.isArray(list) && list.every((entry) => typeof object(entry)?.name === 'string')
      ? list.map((entry) => (entry as { name: string }).name)
      : null;
  const profiles = names(create?.agent_profiles);
  const projects = names(create?.projects);
  const steps = review?.steps;
  if (
    review === null ||
    profiles === null ||
    projects === null ||
    typeof review.issue_enrollment_token !== 'boolean' ||
    typeof review.init_vault !== 'boolean' ||
    !Array.isArray(steps) ||
    !steps.every(
      (entry) => known.includes(object(entry)?.step) && object(object(entry)?.detail) !== null,
    )
  ) {
    return unusable('payload_invalid');
  }
  return {
    ok: true,
    value: {
      revision: answer.value.revision as number,
      steps: steps as LiveSetupReview['steps'],
      issueEnrollmentToken: review.issue_enrollment_token,
      initVault: review.init_vault,
      createProfiles: profiles,
      createProjects: projects,
      noProviderRoute: review.no_route_reason === 'no_provider_section',
    },
  };
}

/** Writes one missing step, or activates when `step` is `null`. */
export async function writeLiveSetup(
  input: SetupRequest & { step: LiveSetupStep | null; expectedRevision: number },
): Promise<LiveSetupAnswer<LiveSetupWritten>> {
  const answer = await post(
    input,
    input.step === null ? 'activate' : `steps/${input.step}`,
    { expected_revision: input.expectedRevision, manifest: input.manifest },
    ['contract_version', 'revision', 'phase', 'done_steps', 'missing_steps', 'audit_incomplete'],
  );
  if (!answer.ok) {
    return answer;
  }
  const { contract_version, revision, phase, done_steps, missing_steps, audit_incomplete } =
    answer.value;
  const progress = parseLiveSetup({ contract_version, phase, done_steps, missing_steps });
  return progress.ok && typeof audit_incomplete === 'boolean'
    ? {
        ok: true,
        value: {
          revision: revision as number,
          progress: progress.value,
          auditIncomplete: audit_incomplete,
        },
      }
    : unusable('payload_invalid');
}

const REFUSALS: Record<string, string> = {
  already_activated: 'Setup is already activated.',
  version_conflict: 'Setup moved on since the review. Review again.',
  step_out_of_order: 'That is not the next missing step any more. Review again.',
  setup_in_progress: 'Another setup run is writing right now. Try again when it has finished.',
  setup_conflict:
    'The draft differs from a value already recorded or stored. Enter the recorded value, or finish in a terminal with a manifest that has the recorded values.',
  setup_invalid:
    'A file or record of an earlier step is missing or unusable. Repair it on the service host.',
  missing_step: 'A required step is still missing.',
  already_exists: 'That id already exists.',
  unknown_agent_profile: 'That agent profile does not exist.',
  project_has_state: 'That project id already has stored work. Adopt it on the service host.',
  secret_in_manifest: 'The draft contains a secret. Enter file paths only, never their content.',
  secret_in_record: 'That text looks like it contains a credential.',
  invalid_body: 'The service refused the draft.',
  invalid_manifest: 'The service refused the draft.',
  invalid_name: 'Names need 1 to 80 characters.',
  invalid_slug: 'Names need at least one letter or digit, and ids have at most 64 characters.',
  invalid_root: 'Use a directory path apart from home, service files and other projects.',
  invalid_path:
    'The service cannot use that file. The passphrase file must already exist, readable by the service user only, and files must be distinct.',
  route_not_allowed: 'This service is read-only. Finish setup in a terminal.',
  owner_required: 'Only the owner can run setup.',
  network_error: 'The product API did not answer.',
  payload_invalid: 'Unexpected product API response.',
  source_unavailable: 'The service could not complete the request.',
};

export function liveSetupRefusalText(label: string): string {
  const text =
    label === 'invalid_path: enrollment_token_file'
      ? 'The service cannot use that token file. A service that was started with it cannot resume this setup: pair the service with a separate token file, or finish in a terminal.'
      : REFUSALS[label.split(': ')[0]!];
  return text === undefined ? `Request failed: ${label}` : `${text} (${label})`;
}
