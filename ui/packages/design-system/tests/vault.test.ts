import { readFileSync } from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { describe, expect, it } from 'vitest';
import {
  CONSENT_STATE_LABELS,
  CONSENT_STATE_ORDER,
  CREDENTIAL_KIND_LABELS,
  CREDENTIAL_KIND_ORDER,
  CREDENTIAL_POLICY_LABELS,
  CREDENTIAL_POLICY_ORDER,
  CREDENTIAL_STATUS_ICONS,
  CREDENTIAL_STATUS_LABELS,
  CREDENTIAL_STATUS_ORDER,
  VAULT_FILE_FORMAT_VERSION,
  VAULT_INITIAL_KEY_EPOCH,
  VAULT_KEY_EPOCH_MAX,
  VAULT_MAX_CREDENTIALS,
  VAULT_PAYLOAD_INVALID,
  VAULT_PROVIDER_MAX_CHARS,
  VAULT_SLOT_MAX_CHARS,
  VAULT_STATE_LABELS,
  VAULT_STATE_ORDER,
  VAULT_TOKEN_MAX_CHARS,
  VAULT_UNIX_SECONDS_MAX,
  VAULT_UNLOCK_MODE_LABELS,
  VAULT_UNLOCK_MODE_ORDER,
  VAULT_VIEW_CONTRACT_VERSION,
  buildVaultView,
  formatRecordedUtc,
  parseVaultReadModel,
  type VaultReadModel,
} from '../src/index';

const here = path.dirname(fileURLToPath(import.meta.url));
const repoRoot = path.resolve(here, '../../../..');
const vaultSource = readFileSync(
  path.join(repoRoot, 'crates/synapbench-security/src/vault.rs'),
  'utf8',
);

function rustConst(source: string, name: string): string {
  const match = new RegExp(`pub const ${name}: [a-z0-9]+ = ([\\d_]+);`).exec(source);
  if (!match) {
    throw new Error(`missing Rust constant ${name}`);
  }
  return match[1]!.replace(/_/g, '');
}

function rustUnlockModes(source: string): string[] {
  const match = /pub enum UnlockMode \{([\s\S]*?)\}/.exec(source);
  if (!match) {
    throw new Error('missing Rust enum UnlockMode');
  }
  return [...match[1]!.matchAll(/\b([A-Z][A-Za-z0-9]*),/g)].map((entry) =>
    entry[1]!.replace(/([a-z0-9])([A-Z])/g, '$1_$2').toLowerCase(),
  );
}

function rustFnBody(source: string, signature: string): string {
  const start = source.indexOf(signature);
  if (start < 0) {
    throw new Error(`missing Rust function ${signature}`);
  }
  const rest = source.slice(start + signature.length);
  const next = /\n {4}(?:pub )?fn /.exec(rest);
  return next === null ? rest : rest.slice(0, next.index);
}

const CANARY = 'canary-vault-secret-value-7d3f1a';

function validModel(): VaultReadModel {
  return {
    schema_version: 1,
    project_id: 'project-test',
    vault: {
      state: 'locked',
      unlock_mode: 'manual',
      format_version: 1,
      key_epoch: 1,
      checked_at: 1_768_000_660,
    },
    credentials: [
      {
        credential_id: 'cred-a',
        provider: 'anthropic',
        route_id: 'anthropic-console',
        credential_kind: 'api_key',
        vault_slot: 'project-test/anthropic-console',
        status: 'expired',
        expires_at: 1_768_000_300,
        created_at: 1_768_000_010,
        updated_at: 1_768_000_120,
        policy_state: 'allowed',
        consent_required: false,
        consent_state: 'not_required',
      },
      {
        credential_id: 'cred-b',
        provider: 'openai',
        route_id: 'openai-codex',
        credential_kind: 'oauth_token',
        vault_slot: 'project-test/openai-codex',
        status: 'present',
        expires_at: 1_769_000_000,
        created_at: 1_768_000_030,
        updated_at: 1_768_000_200,
        policy_state: 'approval_required',
        consent_required: true,
        consent_state: 'granted',
      },
      {
        credential_id: 'cred-c',
        provider: 'deepseek',
        route_id: 'deepseek-api',
        credential_kind: 'provider_key',
        vault_slot: 'project-test/deepseek-api',
        status: 'missing',
        expires_at: null,
        created_at: 1_768_000_020,
        updated_at: 1_768_000_060,
        policy_state: 'denied',
        consent_required: true,
        consent_state: 'pending',
      },
    ],
  };
}

function malformed(mutate: (model: Record<string, unknown>) => void): unknown {
  const model = structuredClone(validModel()) as unknown as Record<string, unknown>;
  mutate(model);
  return model;
}

const invalid = { ok: false, label: VAULT_PAYLOAD_INVALID };

describe('WP02/WP12 vault read-model contract binding', () => {
  it('matches the WP02 Rust vault vocabulary and records the UI-defined label vocabulary', () => {
    expect(VAULT_VIEW_CONTRACT_VERSION).toBe(1);
    expect(VAULT_PAYLOAD_INVALID).toBe('interface_vault_payload');

    expect([...VAULT_UNLOCK_MODE_ORDER]).toEqual(rustUnlockModes(vaultSource));
    expect(VAULT_UNLOCK_MODE_ORDER).toHaveLength(5);
    expect(rustConst(vaultSource, 'VAULT_FORMAT_VERSION')).toBe(String(VAULT_FILE_FORMAT_VERSION));
    // The document is constructed in `Vault::build`, which `create` and the
    // CLI creation path share.
    const createBody = rustFnBody(vaultSource, '    fn build(');
    const createEpochs = [...createBody.matchAll(/key_epoch: (\d+),/g)].map((match) =>
      Number(match[1]),
    );
    expect(createEpochs).toEqual([VAULT_INITIAL_KEY_EPOCH]);
    // The WP02 vault stores a free-form kind string; the credential kind labels are UI-defined.
    expect(vaultSource).toContain('kind: String,');
    expect([...CREDENTIAL_KIND_ORDER]).toEqual(['api_key', 'oauth_token', 'provider_key']);
    expect([...CREDENTIAL_STATUS_ORDER]).toEqual(['present', 'missing', 'expired']);
    expect([...CREDENTIAL_POLICY_ORDER]).toEqual(['allowed', 'approval_required', 'denied']);
    expect([...CONSENT_STATE_ORDER]).toEqual(['not_required', 'granted', 'pending', 'denied']);
    expect([...VAULT_STATE_ORDER]).toEqual(['uninitialized', 'locked', 'unlocked']);

    expect(Object.keys(VAULT_STATE_LABELS)).toEqual([...VAULT_STATE_ORDER]);
    expect(Object.keys(VAULT_UNLOCK_MODE_LABELS)).toEqual([...VAULT_UNLOCK_MODE_ORDER]);
    expect(Object.keys(CREDENTIAL_KIND_LABELS)).toEqual([...CREDENTIAL_KIND_ORDER]);
    expect(Object.keys(CREDENTIAL_STATUS_LABELS)).toEqual([...CREDENTIAL_STATUS_ORDER]);
    expect(Object.keys(CREDENTIAL_STATUS_ICONS)).toEqual([...CREDENTIAL_STATUS_ORDER]);
    expect(Object.keys(CREDENTIAL_POLICY_LABELS)).toEqual([...CREDENTIAL_POLICY_ORDER]);
    expect(Object.keys(CONSENT_STATE_LABELS)).toEqual([...CONSENT_STATE_ORDER]);

    expect(VAULT_TOKEN_MAX_CHARS).toBe(128);
    expect(VAULT_PROVIDER_MAX_CHARS).toBe(64);
    expect(VAULT_SLOT_MAX_CHARS).toBe(128);
    expect(VAULT_MAX_CREDENTIALS).toBe(64);
    expect(VAULT_KEY_EPOCH_MAX).toBe(1_000_000);
    expect(VAULT_UNIX_SECONDS_MAX).toBe(8_640_000_000_000);
  });

  it('parses a valid read model and preserves the sorted credential rows', () => {
    const parsed = parseVaultReadModel(validModel());
    expect(parsed.ok).toBe(true);
    if (parsed.ok) {
      expect(parsed.value.schema_version).toBe(1);
      expect(parsed.value.vault.state).toBe('locked');
      expect(parsed.value.vault.unlock_mode).toBe('manual');
      expect(parsed.value.credentials.map((row) => row.credential_id)).toEqual([
        'cred-a',
        'cred-b',
        'cred-c',
      ]);
    }
    const uninitialized = validModel();
    uninitialized.vault = {
      state: 'uninitialized',
      unlock_mode: null,
      format_version: null,
      key_epoch: 0,
      checked_at: 1,
    };
    uninitialized.credentials = [];
    expect(parseVaultReadModel(uninitialized).ok).toBe(true);
    const unlocked = validModel();
    unlocked.vault.state = 'unlocked';
    unlocked.vault.unlock_mode = 'desktop_session';
    expect(parseVaultReadModel(unlocked).ok).toBe(true);
  });

  it('rejects malformed top-level and vault payloads fail-closed', () => {
    expect(parseVaultReadModel(null)).toEqual(invalid);
    expect(parseVaultReadModel([])).toEqual(invalid);
    expect(parseVaultReadModel({})).toEqual(invalid);
    expect(parseVaultReadModel(malformed((m) => (m.extra = true)))).toEqual(invalid);
    expect(parseVaultReadModel(malformed((m) => (m.schema_version = 2)))).toEqual(invalid);
    expect(parseVaultReadModel(malformed((m) => (m.project_id = 'global')))).toEqual(invalid);
    expect(parseVaultReadModel(malformed((m) => (m.project_id = 'bad id')))).toEqual(invalid);
    expect(parseVaultReadModel(malformed((m) => (m.project_id = 'p'.repeat(129))))).toEqual(
      invalid,
    );
    expect(parseVaultReadModel(malformed((m) => (m.credentials = 'none')))).toEqual(invalid);
    expect(parseVaultReadModel(malformed((m) => (m.vault = null)))).toEqual(invalid);
    expect(
      parseVaultReadModel(malformed((m) => ((m.vault as Record<string, unknown>).extra = 1))),
    ).toEqual(invalid);
    expect(
      parseVaultReadModel(
        malformed((m) => ((m.vault as Record<string, unknown>).state = 'sealed')),
      ),
    ).toEqual(invalid);
    expect(
      parseVaultReadModel(malformed((m) => ((m.vault as Record<string, unknown>).checked_at = -1))),
    ).toEqual(invalid);
    expect(
      parseVaultReadModel(
        malformed(
          (m) => ((m.vault as Record<string, unknown>).checked_at = VAULT_UNIX_SECONDS_MAX + 1),
        ),
      ),
    ).toEqual(invalid);
    // Locked/unlocked require an unlock mode, format version 1 and key epoch >= 1.
    expect(
      parseVaultReadModel(
        malformed((m) => ((m.vault as Record<string, unknown>).unlock_mode = null)),
      ),
    ).toEqual(invalid);
    expect(
      parseVaultReadModel(
        malformed((m) => ((m.vault as Record<string, unknown>).unlock_mode = 'auto')),
      ),
    ).toEqual(invalid);
    expect(
      parseVaultReadModel(
        malformed((m) => ((m.vault as Record<string, unknown>).format_version = 2)),
      ),
    ).toEqual(invalid);
    expect(
      parseVaultReadModel(
        malformed((m) => ((m.vault as Record<string, unknown>).format_version = null)),
      ),
    ).toEqual(invalid);
    expect(
      parseVaultReadModel(malformed((m) => ((m.vault as Record<string, unknown>).key_epoch = 0))),
    ).toEqual(invalid);
    expect(
      parseVaultReadModel(
        malformed(
          (m) => ((m.vault as Record<string, unknown>).key_epoch = VAULT_KEY_EPOCH_MAX + 1),
        ),
      ),
    ).toEqual(invalid);
    // Uninitialized requires null mode/format, epoch 0 and no credentials.
    const uninitialized = () => {
      const model = validModel();
      model.vault = {
        state: 'uninitialized',
        unlock_mode: null,
        format_version: null,
        key_epoch: 0,
        checked_at: 1_768_000_660,
      };
      model.credentials = [];
      return model;
    };
    const withMode = uninitialized();
    withMode.vault.unlock_mode = 'manual';
    expect(parseVaultReadModel(withMode)).toEqual(invalid);
    const withFormat = uninitialized();
    withFormat.vault.format_version = 1;
    expect(parseVaultReadModel(withFormat)).toEqual(invalid);
    const withEpoch = uninitialized();
    withEpoch.vault.key_epoch = 1;
    expect(parseVaultReadModel(withEpoch)).toEqual(invalid);
    const withCredentials = uninitialized();
    withCredentials.credentials = validModel().credentials.slice(0, 1);
    expect(parseVaultReadModel(withCredentials)).toEqual(invalid);
  });

  it('rejects malformed credential rows, ordering and lifecycle violations', () => {
    const row = (m: Record<string, unknown>) =>
      (m.credentials as Record<string, unknown>[])[0] as Record<string, unknown>;
    expect(parseVaultReadModel(malformed((m) => (row(m).extra = true)))).toEqual(invalid);
    expect(parseVaultReadModel(malformed((m) => delete row(m).status))).toEqual(invalid);
    expect(parseVaultReadModel(malformed((m) => (row(m).credential_id = 'bad id')))).toEqual(
      invalid,
    );
    expect(parseVaultReadModel(malformed((m) => (row(m).credential_id = 'c'.repeat(129))))).toEqual(
      invalid,
    );
    expect(parseVaultReadModel(malformed((m) => (row(m).provider = 'p'.repeat(65))))).toEqual(
      invalid,
    );
    expect(parseVaultReadModel(malformed((m) => (row(m).route_id = 'r'.repeat(65))))).toEqual(
      invalid,
    );
    expect(parseVaultReadModel(malformed((m) => (row(m).credential_kind = 'cert')))).toEqual(
      invalid,
    );
    expect(parseVaultReadModel(malformed((m) => (row(m).vault_slot = 'bad slot')))).toEqual(
      invalid,
    );
    expect(parseVaultReadModel(malformed((m) => (row(m).vault_slot = 's'.repeat(129))))).toEqual(
      invalid,
    );
    expect(parseVaultReadModel(malformed((m) => (row(m).status = 'unknown')))).toEqual(invalid);
    expect(parseVaultReadModel(malformed((m) => (row(m).policy_state = 'open')))).toEqual(invalid);
    expect(parseVaultReadModel(malformed((m) => (row(m).consent_state = 'asked')))).toEqual(
      invalid,
    );
    expect(parseVaultReadModel(malformed((m) => (row(m).consent_required = 'no')))).toEqual(
      invalid,
    );
    expect(parseVaultReadModel(malformed((m) => (row(m).created_at = -1)))).toEqual(invalid);
    expect(parseVaultReadModel(malformed((m) => (row(m).created_at = 1_768_000_500)))).toEqual(
      invalid,
    );
    expect(parseVaultReadModel(malformed((m) => (row(m).updated_at = 1_768_001_000)))).toEqual(
      invalid,
    );
    // Expiry lifecycle: expired requires expires_at <= checked_at; present requires future or null;
    // missing requires no expires_at.
    expect(parseVaultReadModel(malformed((m) => (row(m).expires_at = null)))).toEqual(invalid);
    expect(parseVaultReadModel(malformed((m) => (row(m).expires_at = 1_768_000_700)))).toEqual(
      invalid,
    );
    expect(parseVaultReadModel(malformed((m) => (row(m).expires_at = -1)))).toEqual(invalid);
    expect(
      parseVaultReadModel(
        malformed((m) => {
          const rows = m.credentials as Record<string, unknown>[];
          rows[1]!.expires_at = 1_768_000_300;
        }),
      ),
    ).toEqual(invalid);
    expect(
      parseVaultReadModel(
        malformed((m) => {
          const rows = m.credentials as Record<string, unknown>[];
          rows[2]!.expires_at = 1_769_000_000;
        }),
      ),
    ).toEqual(invalid);
    // Consent consistency: not_required exactly when consent is not required.
    expect(parseVaultReadModel(malformed((m) => (row(m).consent_required = true)))).toEqual(
      invalid,
    );
    expect(
      parseVaultReadModel(
        malformed((m) => {
          const rows = m.credentials as Record<string, unknown>[];
          rows[1]!.consent_required = false;
        }),
      ),
    ).toEqual(invalid);
    // Sorted ascending by credential id, unique ids, unique vault slots and route pairs.
    expect(
      parseVaultReadModel(
        malformed((m) => {
          const rows = m.credentials as Record<string, unknown>[];
          m.credentials = [rows[1]!, rows[0]!, rows[2]!];
        }),
      ),
    ).toEqual(invalid);
    expect(
      parseVaultReadModel(
        malformed((m) => {
          const rows = m.credentials as Record<string, unknown>[];
          rows[1]!.credential_id = rows[0]!.credential_id;
        }),
      ),
    ).toEqual(invalid);
    expect(
      parseVaultReadModel(
        malformed((m) => {
          const rows = m.credentials as Record<string, unknown>[];
          rows[1]!.vault_slot = rows[0]!.vault_slot;
        }),
      ),
    ).toEqual(invalid);
    expect(
      parseVaultReadModel(
        malformed((m) => {
          const rows = m.credentials as Record<string, unknown>[];
          rows[1]!.provider = rows[0]!.provider;
          rows[1]!.route_id = rows[0]!.route_id;
        }),
      ),
    ).toEqual(invalid);
    expect(
      parseVaultReadModel(
        malformed((m) => {
          m.credentials = Array.from({ length: VAULT_MAX_CREDENTIALS + 1 }, (_, index) => ({
            credential_id: `cred-${String(index).padStart(3, '0')}`,
            provider: 'p',
            route_id: `r-${index}`,
            credential_kind: 'api_key',
            vault_slot: `slot-${index}`,
            status: 'missing',
            expires_at: null,
            created_at: 1,
            updated_at: 1,
            policy_state: 'allowed',
            consent_required: false,
            consent_state: 'not_required',
          }));
        }),
      ),
    ).toEqual(invalid);
    const boundary = validModel();
    const boundaryRow = boundary.credentials[0]!;
    boundaryRow.provider = 'p'.repeat(VAULT_PROVIDER_MAX_CHARS);
    boundaryRow.route_id = 'r'.repeat(VAULT_PROVIDER_MAX_CHARS);
    boundaryRow.credential_id = 'c'.repeat(VAULT_TOKEN_MAX_CHARS);
    boundaryRow.vault_slot = 's'.repeat(VAULT_SLOT_MAX_CHARS);
    expect(parseVaultReadModel(boundary).ok).toBe(true);
  });

  it('refuses secret-bearing extra keys with a canary string without echoing the value', () => {
    const topLevel = malformed((m) => (m.secret_value = CANARY));
    const result = parseVaultReadModel(topLevel);
    expect(result).toEqual(invalid);
    expect(JSON.stringify(result)).not.toContain(CANARY);
    const vaultSecret = malformed((m) => ((m.vault as Record<string, unknown>).secret = CANARY));
    expect(parseVaultReadModel(vaultSecret)).toEqual(invalid);
    const rowSecret = malformed(
      (m) =>
        (((m.credentials as Record<string, unknown>[])[0] as Record<string, unknown>).token =
          CANARY),
    );
    const rowResult = parseVaultReadModel(rowSecret);
    expect(rowResult).toEqual(invalid);
    expect(JSON.stringify(rowResult)).not.toContain(CANARY);
    // A valid payload never carries a secret-shaped key.
    const parsed = parseVaultReadModel(validModel());
    expect(parsed.ok).toBe(true);
    expect(JSON.stringify(parsed)).not.toContain('secret');
  });

  it('renders vault timestamps up to the bound as HH:MM without extended-year drift', () => {
    expect(formatRecordedUtc(VAULT_UNIX_SECONDS_MAX)).toBe('00:00');
    expect(formatRecordedUtc(253_402_300_800)).toBe('00:00');
    expect(formatRecordedUtc(1_768_000_660)).toBe('23:17');
    expect(formatRecordedUtc(null)).toBe('--:--');
  });

  it('builds the read-only vault view model with fixed labels and explicit empty states', () => {
    const parsed = parseVaultReadModel(validModel());
    expect(parsed.ok).toBe(true);
    if (!parsed.ok) {
      return;
    }
    const view = buildVaultView(parsed.value);
    expect(view.state).toBe('locked');
    expect(view.stateLabel).toBe('Locked');
    expect(view.checkedAt).toBe(1_768_000_660);
    expect(view.initialized).toBe(true);
    expect(view.unlockModeLabel).toBe('Manual');
    expect(view.formatVersion).toBe(1);
    expect(view.keyEpoch).toBe(1);
    expect(view.credentialCount).toBe(3);
    expect(view.credentials.map((row) => row.id)).toEqual(['cred-a', 'cred-b', 'cred-c']);
    expect(view.credentials[0]!.statusLabel).toBe('Expired');
    expect(view.credentials[0]!.statusIcon).toBe('ph-clock');
    expect(view.credentials[0]!.kindLabel).toBe('API key');
    expect(view.credentials[0]!.expiresAt).toBe(1_768_000_300);
    expect(view.credentials[0]!.policyLabel).toBe('Allowed');
    expect(view.credentials[0]!.consentLabel).toBe('Consent not required');
    expect(view.credentials[1]!.statusLabel).toBe('Present');
    expect(view.credentials[1]!.kindLabel).toBe('OAuth token');
    expect(view.credentials[1]!.consentLabel).toBe('Consent granted');
    expect(view.credentials[2]!.statusLabel).toBe('Missing');
    expect(view.credentials[2]!.kindLabel).toBe('Provider key');
    expect(view.credentials[2]!.expiresAt).toBeNull();
    expect(view.credentials[2]!.consentLabel).toBe('Consent pending');

    const empty = validModel();
    empty.vault = {
      state: 'uninitialized',
      unlock_mode: null,
      format_version: null,
      key_epoch: 0,
      checked_at: 10,
    };
    empty.credentials = [];
    const emptyParsed = parseVaultReadModel(empty);
    expect(emptyParsed.ok).toBe(true);
    if (emptyParsed.ok) {
      const emptyView = buildVaultView(emptyParsed.value);
      expect(emptyView.stateLabel).toBe('Uninitialized');
      expect(emptyView.initialized).toBe(false);
      expect(emptyView.unlockModeLabel).toBeNull();
      expect(emptyView.formatVersion).toBeNull();
      expect(emptyView.keyEpoch).toBe(0);
      expect(emptyView.credentialCount).toBe(0);
      expect(emptyView.credentials).toEqual([]);
    }
  });
});
