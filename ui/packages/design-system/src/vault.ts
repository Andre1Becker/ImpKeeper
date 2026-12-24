/**
 * WP02/WP12 Vault and credential metadata read-only view model.
 *
 * The model reads only the strict, fail-closed read-model payload defined by
 * `docs/contracts/vault-view-contracts.md` (contract 1, ADR 0134) and the
 * WP02 vault vocabulary. It never calls a WP02 vault or broker API, never
 * unlocks, locks, rotates, revokes, edits or deletes anything, never holds a
 * secret value and never reads hidden reasoning. A malformed read model fails
 * closed with a fixed reason label before any state or list renders.
 */

import type { ParseResult } from './events';

export const VAULT_VIEW_CONTRACT_VERSION = 1;
export const VAULT_PAYLOAD_INVALID = 'interface_vault_payload';

/** Fixed vault lock state order derived from the WP02 vault. */
export const VAULT_STATE_ORDER = ['uninitialized', 'locked', 'unlocked'] as const;
export type VaultStateId = (typeof VAULT_STATE_ORDER)[number];
export const VAULT_STATE_LABELS: Record<VaultStateId, string> = {
  uninitialized: 'Uninitialized',
  locked: 'Locked',
  unlocked: 'Unlocked',
};

/** Fixed WP02 `UnlockMode` order (`crates/synapbench-security/src/vault.rs`). */
export const VAULT_UNLOCK_MODE_ORDER = [
  'manual',
  'desktop_session',
  'timed',
  'unattended',
  'strict',
] as const;
export type VaultUnlockModeId = (typeof VAULT_UNLOCK_MODE_ORDER)[number];
export const VAULT_UNLOCK_MODE_LABELS: Record<VaultUnlockModeId, string> = {
  manual: 'Manual',
  desktop_session: 'Desktop session',
  timed: 'Timed',
  unattended: 'Unattended',
  strict: 'Strict',
};

/**
 * UI-defined fixture vocabulary for credential kinds. The WP02 vault stores a
 * free-form `StoredSecret.kind: String`, so no fixed Rust list exists to bind.
 */
export const CREDENTIAL_KIND_ORDER = ['api_key', 'oauth_token', 'provider_key'] as const;
export type CredentialKindId = (typeof CREDENTIAL_KIND_ORDER)[number];
export const CREDENTIAL_KIND_LABELS: Record<CredentialKindId, string> = {
  api_key: 'API key',
  oauth_token: 'OAuth token',
  provider_key: 'Provider key',
};

export const CREDENTIAL_STATUS_ORDER = ['present', 'missing', 'expired'] as const;
export type CredentialStatusId = (typeof CREDENTIAL_STATUS_ORDER)[number];
export const CREDENTIAL_STATUS_LABELS: Record<CredentialStatusId, string> = {
  present: 'Present',
  missing: 'Missing',
  expired: 'Expired',
};
export const CREDENTIAL_STATUS_ICONS: Record<CredentialStatusId, string> = {
  present: 'ph-check-circle',
  missing: 'ph-question',
  expired: 'ph-clock',
};

export const CREDENTIAL_POLICY_ORDER = ['allowed', 'approval_required', 'denied'] as const;
export type CredentialPolicyId = (typeof CREDENTIAL_POLICY_ORDER)[number];
export const CREDENTIAL_POLICY_LABELS: Record<CredentialPolicyId, string> = {
  allowed: 'Allowed',
  approval_required: 'Approval required',
  denied: 'Denied',
};

export const CONSENT_STATE_ORDER = ['not_required', 'granted', 'pending', 'denied'] as const;
export type ConsentStateId = (typeof CONSENT_STATE_ORDER)[number];
export const CONSENT_STATE_LABELS: Record<ConsentStateId, string> = {
  not_required: 'Consent not required',
  granted: 'Consent granted',
  pending: 'Consent pending',
  denied: 'Consent denied',
};

export const VAULT_TOKEN_MAX_CHARS = 128;
export const VAULT_PROVIDER_MAX_CHARS = 64;
export const VAULT_SLOT_MAX_CHARS = 128;
export const VAULT_MAX_CREDENTIALS = 64;
export const VAULT_KEY_EPOCH_MAX = 1_000_000;
/** Mirrors the WP02 `VAULT_FORMAT_VERSION` source constant. */
export const VAULT_FILE_FORMAT_VERSION = 1;
/** Mirrors `Vault::create` in the WP02 vault source. */
export const VAULT_INITIAL_KEY_EPOCH = 1;
/** JavaScript Date displayable range in unix seconds (checked_at, expires_at, created_at, updated_at). */
export const VAULT_UNIX_SECONDS_MAX = 8_640_000_000_000;

export interface VaultMetadata {
  state: VaultStateId;
  unlock_mode: VaultUnlockModeId | null;
  format_version: number | null;
  key_epoch: number;
  checked_at: number;
}

export interface VaultCredentialMetadata {
  credential_id: string;
  provider: string;
  route_id: string;
  credential_kind: CredentialKindId;
  vault_slot: string;
  status: CredentialStatusId;
  expires_at: number | null;
  created_at: number;
  updated_at: number;
  policy_state: CredentialPolicyId;
  consent_required: boolean;
  consent_state: ConsentStateId;
}

export interface VaultReadModel {
  schema_version: 1;
  project_id: string;
  vault: VaultMetadata;
  credentials: VaultCredentialMetadata[];
}

const TOKEN_PATTERN = /^[A-Za-z0-9_.:-]+$/;
const REFERENCE_PATTERN = /^[A-Za-z0-9_.:/@-]+$/;

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null && !Array.isArray(value);
}

function exactKeys(value: Record<string, unknown>, keys: readonly string[]): boolean {
  const actual = Object.keys(value);
  return actual.length === keys.length && keys.every((key) => Object.hasOwn(value, key));
}

/** Unicode code-point count, matching Rust `chars().count()`. */
function charCount(value: string): number {
  return Array.from(value).length;
}

function isNonNegativeInt(value: unknown): value is number {
  return typeof value === 'number' && Number.isSafeInteger(value) && value >= 0;
}

function isUnixSeconds(value: unknown): value is number {
  return isNonNegativeInt(value) && value <= VAULT_UNIX_SECONDS_MAX;
}

function isBoundedToken(value: unknown, max: number): value is string {
  return (
    typeof value === 'string' &&
    value.length >= 1 &&
    charCount(value) <= max &&
    TOKEN_PATTERN.test(value)
  );
}

function isToken(value: unknown): value is string {
  return isBoundedToken(value, VAULT_TOKEN_MAX_CHARS);
}

function isReference(value: unknown): value is string {
  return (
    typeof value === 'string' &&
    value.length >= 1 &&
    charCount(value) <= VAULT_SLOT_MAX_CHARS &&
    REFERENCE_PATTERN.test(value)
  );
}

function isLabelList(value: unknown, list: readonly string[]): boolean {
  return typeof value === 'string' && list.includes(value);
}

const TOP_LEVEL_KEYS = ['schema_version', 'project_id', 'vault', 'credentials'] as const;
const VAULT_KEYS = ['state', 'unlock_mode', 'format_version', 'key_epoch', 'checked_at'] as const;
const CREDENTIAL_KEYS = [
  'credential_id',
  'provider',
  'route_id',
  'credential_kind',
  'vault_slot',
  'status',
  'expires_at',
  'created_at',
  'updated_at',
  'policy_state',
  'consent_required',
  'consent_state',
] as const;

function parseVault(input: unknown): VaultMetadata | null {
  if (!isRecord(input) || !exactKeys(input, VAULT_KEYS)) {
    return null;
  }
  if (!isLabelList(input.state, VAULT_STATE_ORDER) || !isUnixSeconds(input.checked_at)) {
    return null;
  }
  if (!isNonNegativeInt(input.key_epoch) || input.key_epoch > VAULT_KEY_EPOCH_MAX) {
    return null;
  }
  const state = input.state as VaultStateId;
  if (state === 'uninitialized') {
    if (input.unlock_mode !== null || input.format_version !== null || input.key_epoch !== 0) {
      return null;
    }
    return {
      state,
      unlock_mode: null,
      format_version: null,
      key_epoch: 0,
      checked_at: input.checked_at,
    };
  }
  if (
    !isLabelList(input.unlock_mode, VAULT_UNLOCK_MODE_ORDER) ||
    input.format_version !== VAULT_FILE_FORMAT_VERSION ||
    input.key_epoch < VAULT_INITIAL_KEY_EPOCH
  ) {
    return null;
  }
  return {
    state,
    unlock_mode: input.unlock_mode as VaultUnlockModeId,
    format_version: VAULT_FILE_FORMAT_VERSION,
    key_epoch: input.key_epoch,
    checked_at: input.checked_at,
  };
}

function parseCredentials(input: unknown, checkedAt: number): VaultCredentialMetadata[] | null {
  if (!Array.isArray(input) || input.length > VAULT_MAX_CREDENTIALS) {
    return null;
  }
  const rows: VaultCredentialMetadata[] = [];
  const slots = new Set<string>();
  const routes = new Set<string>();
  for (const raw of input) {
    if (!isRecord(raw) || !exactKeys(raw, CREDENTIAL_KEYS)) {
      return null;
    }
    if (
      !isToken(raw.credential_id) ||
      !isBoundedToken(raw.provider, VAULT_PROVIDER_MAX_CHARS) ||
      !isBoundedToken(raw.route_id, VAULT_PROVIDER_MAX_CHARS) ||
      !isLabelList(raw.credential_kind, CREDENTIAL_KIND_ORDER) ||
      !isReference(raw.vault_slot) ||
      !isLabelList(raw.status, CREDENTIAL_STATUS_ORDER) ||
      !isUnixSeconds(raw.created_at) ||
      !isUnixSeconds(raw.updated_at) ||
      !isLabelList(raw.policy_state, CREDENTIAL_POLICY_ORDER) ||
      typeof raw.consent_required !== 'boolean' ||
      !isLabelList(raw.consent_state, CONSENT_STATE_ORDER)
    ) {
      return null;
    }
    if (raw.expires_at !== null && !isUnixSeconds(raw.expires_at)) {
      return null;
    }
    if (raw.created_at > raw.updated_at || raw.updated_at > checkedAt) {
      return null;
    }
    const status = raw.status as CredentialStatusId;
    const expiresAt = raw.expires_at as number | null;
    if (status === 'expired') {
      if (expiresAt === null || expiresAt > checkedAt) {
        return null;
      }
    } else if (status === 'present') {
      if (expiresAt !== null && expiresAt <= checkedAt) {
        return null;
      }
    } else if (expiresAt !== null) {
      return null;
    }
    const consentRequired = raw.consent_required;
    const consentState = raw.consent_state as ConsentStateId;
    if ((consentState === 'not_required') !== !consentRequired) {
      return null;
    }
    const slotKey = raw.vault_slot;
    if (slots.has(slotKey)) {
      return null;
    }
    const routeKey = `${raw.provider}\u0000${raw.route_id}`;
    if (routes.has(routeKey)) {
      return null;
    }
    const previous = rows.at(-1);
    if (previous && previous.credential_id >= raw.credential_id) {
      return null;
    }
    slots.add(slotKey);
    routes.add(routeKey);
    rows.push({
      credential_id: raw.credential_id,
      provider: raw.provider,
      route_id: raw.route_id,
      credential_kind: raw.credential_kind as CredentialKindId,
      vault_slot: raw.vault_slot,
      status,
      expires_at: expiresAt,
      created_at: raw.created_at,
      updated_at: raw.updated_at,
      policy_state: raw.policy_state as CredentialPolicyId,
      consent_required: consentRequired,
      consent_state: consentState,
    });
  }
  return rows;
}

/**
 * Strict fail-closed validation of the WP02/WP12 vault read model. Any missing
 * or extra key (including secret-shaped fields), out-of-range value, duplicate
 * or out-of-order row, duplicate vault slot or route pair, unknown label and
 * violated lifecycle rule fails with `interface_vault_payload` before render.
 */
export function parseVaultReadModel(input: unknown): ParseResult<VaultReadModel> {
  const fail = { ok: false as const, label: VAULT_PAYLOAD_INVALID };
  if (!isRecord(input) || !exactKeys(input, TOP_LEVEL_KEYS)) {
    return fail;
  }
  if (input.schema_version !== VAULT_VIEW_CONTRACT_VERSION) {
    return fail;
  }
  if (!isToken(input.project_id) || input.project_id === 'global') {
    return fail;
  }
  const vault = parseVault(input.vault);
  if (vault === null) {
    return fail;
  }
  const credentials = parseCredentials(input.credentials, vault.checked_at);
  if (credentials === null) {
    return fail;
  }
  if (vault.state === 'uninitialized' && credentials.length > 0) {
    return fail;
  }
  return {
    ok: true,
    value: {
      schema_version: VAULT_VIEW_CONTRACT_VERSION,
      project_id: input.project_id,
      vault,
      credentials,
    },
  };
}

export interface VaultCredentialRow {
  id: string;
  provider: string;
  routeId: string;
  kindLabel: string;
  vaultSlot: string;
  status: CredentialStatusId;
  statusLabel: string;
  statusIcon: string;
  expiresAt: number | null;
  createdAt: number;
  updatedAt: number;
  policyLabel: string;
  consentLabel: string;
}

export interface VaultView {
  state: VaultStateId;
  stateLabel: string;
  checkedAt: number;
  initialized: boolean;
  unlockModeLabel: string | null;
  formatVersion: number | null;
  keyEpoch: number;
  credentialCount: number;
  credentials: VaultCredentialRow[];
}

export function buildVaultView(model: VaultReadModel): VaultView {
  const vault = model.vault;
  return {
    state: vault.state,
    stateLabel: VAULT_STATE_LABELS[vault.state],
    checkedAt: vault.checked_at,
    initialized: vault.state !== 'uninitialized',
    unlockModeLabel:
      vault.unlock_mode === null ? null : VAULT_UNLOCK_MODE_LABELS[vault.unlock_mode],
    formatVersion: vault.format_version,
    keyEpoch: vault.key_epoch,
    credentialCount: model.credentials.length,
    credentials: model.credentials.map((row) => ({
      id: row.credential_id,
      provider: row.provider,
      routeId: row.route_id,
      kindLabel: CREDENTIAL_KIND_LABELS[row.credential_kind],
      vaultSlot: row.vault_slot,
      status: row.status,
      statusLabel: CREDENTIAL_STATUS_LABELS[row.status],
      statusIcon: CREDENTIAL_STATUS_ICONS[row.status],
      expiresAt: row.expires_at,
      createdAt: row.created_at,
      updatedAt: row.updated_at,
      policyLabel: CREDENTIAL_POLICY_LABELS[row.policy_state],
      consentLabel: CONSENT_STATE_LABELS[row.consent_state],
    })),
  };
}
