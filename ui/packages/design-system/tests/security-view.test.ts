import { readFileSync } from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { describe, expect, it } from 'vitest';
import {
  SECURITY_ACTION_LABELS,
  SECURITY_ACTION_ORDER,
  SECURITY_CATEGORY_ACTIONS,
  SECURITY_CATEGORY_LABELS,
  SECURITY_CATEGORY_ORDER,
  SECURITY_MAX_CATEGORY_ENTRIES,
  SECURITY_MAX_ENTRIES,
  SECURITY_OUTCOME_ICONS,
  SECURITY_OUTCOME_LABELS,
  SECURITY_OUTCOME_ORDER,
  SECURITY_PAYLOAD_INVALID,
  SECURITY_TOKEN_MAX_CHARS,
  SECURITY_UNIX_SECONDS_MAX,
  SECURITY_VIEW_CONTRACT_VERSION,
  buildSecurityView,
  parseSecurityReadModel,
  type SecurityReadModel,
} from '../src/index';

const here = path.dirname(fileURLToPath(import.meta.url));
const repoRoot = path.resolve(here, '../../../..');
const auditSource = readFileSync(
  path.join(repoRoot, 'crates/synapbench-security/src/audit.rs'),
  'utf8',
);
const securitySource = [
  'audit.rs',
  'broker.rs',
  'paths.rs',
  'remote.rs',
  'product_api.rs',
  'vault.rs',
  'policy.rs',
  'approvals.rs',
]
  .map((file) => readFileSync(path.join(repoRoot, 'crates/synapbench-security/src', file), 'utf8'))
  .join('\n');

function rustConst(source: string, name: string): string {
  const match = new RegExp(`(?:pub )?const ${name}: [a-z0-9]+ = ([\\d_]+);`).exec(source);
  if (!match) {
    throw new Error(`missing Rust constant ${name}`);
  }
  return match[1]!.replace(/_/g, '');
}

function rustAsStrMap(source: string, enumName: string): Record<string, string> {
  const implMatch = new RegExp(
    `impl ${enumName} \\{[\\s\\S]*?pub fn as_str\\(self\\) -> &'static str \\{([\\s\\S]*?)\\n    \\}`,
  ).exec(source);
  if (!implMatch) {
    throw new Error(`missing Rust as_str for ${enumName}`);
  }
  const map: Record<string, string> = {};
  for (const entry of implMatch[1]!.matchAll(/Self::([A-Za-z0-9]+) => "([a-z0-9_]+)"/g)) {
    map[entry[1]!] = entry[2]!;
  }
  return map;
}

function rustEnumLabels(source: string, enumName: string): string[] {
  const match = new RegExp(`pub enum ${enumName} \\{([\\s\\S]*?)\\}`).exec(source);
  if (!match) {
    throw new Error(`missing Rust enum ${enumName}`);
  }
  const map = rustAsStrMap(source, enumName);
  return [...match[1]!.matchAll(/\b([A-Z][A-Za-z0-9]*),/g)].map((entry) => {
    const label = map[entry[1]!];
    if (label === undefined) {
      throw new Error(`missing as_str arm for ${enumName}::${entry[1]}`);
    }
    return label;
  });
}

const CANARY = 'canary-security-detail-secret-9f2a';

function validModel(): SecurityReadModel {
  return {
    schema_version: 1,
    project_id: 'project-test',
    captured_at: 1_768_001_000,
    truncated: false,
    entries: [
      {
        seq: 1,
        action: 'auth_success',
        outcome: 'allowed',
        actor: 'owner',
        target: '/api/v1/auth/reauth',
        created_at: 1_768_000_100,
      },
      {
        seq: 2,
        action: 'grant_created',
        outcome: 'created',
        actor: 'runtime',
        target: 'grant-provider-one',
        created_at: 1_768_000_200,
      },
      {
        seq: 3,
        action: 'grant_revoked',
        outcome: 'revoked',
        actor: 'owner',
        target: 'grant-provider-one',
        created_at: 1_768_000_300,
      },
      {
        seq: 4,
        action: 'credential_denied',
        outcome: 'denied',
        actor: 'runtime',
        target: 'provider:anthropic-console',
        created_at: 1_768_000_400,
      },
      {
        seq: 5,
        action: 'policy_change',
        outcome: 'intent',
        actor: 'owner',
        target: 'route-scope',
        created_at: 1_768_000_500,
      },
    ],
  };
}

describe('security view contract binding', () => {
  it('binds the audit action order to the WP02 AuditAction enum', () => {
    const actions = rustEnumLabels(auditSource, 'AuditAction');
    expect(actions).toHaveLength(20);
    expect([...SECURITY_ACTION_ORDER]).toEqual(actions);
    expect(Object.keys(SECURITY_ACTION_LABELS).sort()).toEqual([...actions].sort());
    expect(rustConst(auditSource, 'AUDIT_SCHEMA_VERSION')).toBe('1');
  });

  it('verifies the UI-defined outcome labels against Rust outcome literals', () => {
    expect([...SECURITY_OUTCOME_ORDER]).toEqual([
      'allowed',
      'denied',
      'created',
      'revoked',
      'locked',
      'unlocked',
      'rotated',
      'confirmed',
      'intent',
      'worker_failed',
      'redaction_failed',
    ]);
    for (const outcome of SECURITY_OUTCOME_ORDER) {
      expect(securitySource.includes(`"${outcome}"`), `Rust literal ${outcome}`).toBe(true);
      expect(SECURITY_OUTCOME_LABELS[outcome].length).toBeGreaterThan(0);
      expect(SECURITY_OUTCOME_ICONS[outcome].startsWith('ph-')).toBe(true);
    }
  });

  it('records the fixed Q53 category order and maps every Rust action exactly once', () => {
    expect([...SECURITY_CATEGORY_ORDER]).toEqual([
      'grants',
      'approvals',
      'credential_use',
      'targets',
      'authentication',
      'blocked_actions',
      'sandbox_violations',
      'browser_remote_sessions',
      'plugins_extensions',
      'transfers',
      'policy_changes',
    ]);
    expect(Object.keys(SECURITY_CATEGORY_LABELS).sort()).toEqual(
      [...SECURITY_CATEGORY_ORDER].sort(),
    );
    const mapped = SECURITY_CATEGORY_ORDER.flatMap((category) => [
      ...SECURITY_CATEGORY_ACTIONS[category],
    ]);
    expect(mapped).toHaveLength(SECURITY_ACTION_ORDER.length);
    expect(mapped.sort()).toEqual([...SECURITY_ACTION_ORDER].sort());
    expect(SECURITY_CATEGORY_ACTIONS.plugins_extensions).toEqual([]);
    expect(SECURITY_CATEGORY_ACTIONS.transfers).toEqual([]);
    expect(SECURITY_VIEW_CONTRACT_VERSION).toBe(1);
    expect(SECURITY_MAX_ENTRIES).toBe(128);
    expect(SECURITY_MAX_CATEGORY_ENTRIES).toBe(8);
    expect(SECURITY_TOKEN_MAX_CHARS).toBe(128);
    expect(SECURITY_UNIX_SECONDS_MAX).toBe(8_640_000_000_000);
    expect(rustConst(auditSource, 'AUDIT_SCHEMA_VERSION')).toBe('1');
    expect(SECURITY_ACTION_LABELS.auth_success).toBe('Auth success');
  });
});

describe('security read model validation', () => {
  it('accepts a valid payload and returns normalized values', () => {
    const parsed = parseSecurityReadModel(validModel());
    expect(parsed.ok).toBe(true);
    if (parsed.ok) {
      expect(parsed.value.entries).toHaveLength(5);
      expect(parsed.value.truncated).toBe(false);
      expect(parsed.value.captured_at).toBe(1_768_001_000);
    }
  });

  it('fails closed with the fixed label on malformed top-level and row variants', () => {
    const fail = { ok: false, label: SECURITY_PAYLOAD_INVALID };
    expect(parseSecurityReadModel(null)).toEqual(fail);
    expect(parseSecurityReadModel([])).toEqual(fail);
    expect(parseSecurityReadModel({ ...validModel(), schema_version: 2 })).toEqual(fail);
    expect(parseSecurityReadModel({ ...validModel(), project_id: 'global' })).toEqual(fail);
    expect(parseSecurityReadModel({ ...validModel(), project_id: '' })).toEqual(fail);
    expect(parseSecurityReadModel({ ...validModel(), project_id: 'project/a' })).toEqual(fail);
    expect(parseSecurityReadModel({ ...validModel(), project_id: 'project@a' })).toEqual(fail);
    expect(
      parseSecurityReadModel({
        ...validModel(),
        project_id: 'x'.repeat(SECURITY_TOKEN_MAX_CHARS + 1),
      }),
    ).toEqual(fail);
    expect(parseSecurityReadModel({ ...validModel(), captured_at: -1 })).toEqual(fail);
    expect(parseSecurityReadModel({ ...validModel(), captured_at: 1.5 })).toEqual(fail);
    expect(
      parseSecurityReadModel({ ...validModel(), captured_at: SECURITY_UNIX_SECONDS_MAX + 1 }),
    ).toEqual(fail);
    expect(parseSecurityReadModel({ ...validModel(), entries: 'none' })).toEqual(fail);
    expect(parseSecurityReadModel({ ...validModel(), truncated: 'false' })).toEqual(fail);

    const missingKey = validModel() as unknown as Record<string, unknown>;
    delete missingKey.captured_at;
    expect(parseSecurityReadModel(missingKey)).toEqual(fail);

    const extraKey = { ...validModel(), extra: true };
    expect(parseSecurityReadModel(extraKey)).toEqual(fail);

    const badRow = (mutate: (row: Record<string, unknown>) => void) => {
      const model = validModel() as unknown as { entries: Record<string, unknown>[] };
      mutate(model.entries[0]!);
      expect(parseSecurityReadModel(model)).toEqual(fail);
    };
    badRow((row) => {
      delete row.actor;
    });
    badRow((row) => {
      row.extra = true;
    });
    badRow((row) => {
      row.seq = 0;
    });
    badRow((row) => {
      row.seq = 1.5;
    });
    badRow((row) => {
      row.action = 'invented_action';
    });
    badRow((row) => {
      row.outcome = 'invented_outcome';
    });
    badRow((row) => {
      row.actor = '';
    });
    badRow((row) => {
      row.actor = 'bad actor';
    });
    badRow((row) => {
      row.actor = 'Bad\\u0085actor';
    });
    badRow((row) => {
      row.target = 't'.repeat(SECURITY_TOKEN_MAX_CHARS + 1);
    });
    badRow((row) => {
      row.created_at = 1.5;
    });
    badRow((row) => {
      row.created_at = 1_768_001_001;
    });

    const unsorted = validModel();
    unsorted.entries = [unsorted.entries[1]!, unsorted.entries[0]!, ...unsorted.entries.slice(2)];
    expect(parseSecurityReadModel(unsorted)).toEqual(fail);

    const duplicateSeq = validModel();
    duplicateSeq.entries[1]!.seq = 1;
    expect(parseSecurityReadModel(duplicateSeq)).toEqual(fail);
  });

  it('enforces the truncation rule at 128 entries', () => {
    const full: SecurityReadModel = {
      schema_version: 1,
      project_id: 'project-test',
      captured_at: 1_768_001_000,
      truncated: true,
      entries: Array.from({ length: SECURITY_MAX_ENTRIES }, (_, index) => ({
        seq: index + 1,
        action: 'grant_created' as const,
        outcome: 'created' as const,
        actor: 'runtime',
        target: `grant-${index + 1}`,
        created_at: 1_768_000_000 + index,
      })),
    };
    expect(parseSecurityReadModel(full).ok).toBe(true);
    expect(parseSecurityReadModel({ ...full, truncated: false })).toEqual({
      ok: false,
      label: SECURITY_PAYLOAD_INVALID,
    });
    const tooMany = {
      ...full,
      entries: [...full.entries, { ...full.entries[0]!, seq: SECURITY_MAX_ENTRIES + 1 }],
    };
    expect(parseSecurityReadModel(tooMany)).toEqual({
      ok: false,
      label: SECURITY_PAYLOAD_INVALID,
    });
    expect(parseSecurityReadModel({ ...validModel(), truncated: true })).toEqual({
      ok: false,
      label: SECURITY_PAYLOAD_INVALID,
    });
  });

  it('refuses secret- and detail-bearing extra keys without echoing the canary', () => {
    for (const forbiddenKey of [
      'detail',
      'detail_json',
      'secret_value',
      'token',
      'credential_value',
    ]) {
      const malicious = validModel() as unknown as { entries: Record<string, unknown>[] };
      malicious.entries[0]![forbiddenKey] = CANARY;
      const result = parseSecurityReadModel(malicious);
      expect(result).toEqual({ ok: false, label: SECURITY_PAYLOAD_INVALID });
      expect(JSON.stringify(result)).not.toContain(CANARY);
    }
  });
});

describe('security view model', () => {
  it('derives the fixed categories, counts and recent entries', () => {
    const parsed = parseSecurityReadModel(validModel());
    expect(parsed.ok).toBe(true);
    if (!parsed.ok) {
      return;
    }
    const view = buildSecurityView(parsed.value);
    expect(view.entryCount).toBe(5);
    expect(view.truncated).toBe(false);
    expect(view.categories.map((category) => category.id)).toEqual([...SECURITY_CATEGORY_ORDER]);
    const byId = Object.fromEntries(view.categories.map((category) => [category.id, category]));
    expect(byId.grants!.count).toBe(2);
    expect(byId.grants!.entries.map((entry) => entry.seq)).toEqual([3, 2]);
    expect(byId.authentication!.count).toBe(1);
    expect(byId.credential_use!.count).toBe(1);
    expect(byId.credential_use!.entries[0]!.outcomeLabel).toBe('Denied');
    expect(byId.policy_changes!.count).toBe(1);
    expect(byId.plugins_extensions!.count).toBe(0);
    expect(byId.transfers!.count).toBe(0);
    expect(byId.plugins_extensions!.entries).toEqual([]);
    expect(byId.plugins_extensions!.truncated).toBe(false);
  });

  it('bounds each category to the eight most recent entries and reports truncation', () => {
    const model: SecurityReadModel = {
      schema_version: 1,
      project_id: 'project-test',
      captured_at: 1_768_001_000,
      truncated: false,
      entries: Array.from({ length: 10 }, (_, index) => ({
        seq: index + 1,
        action: 'grant_created' as const,
        outcome: 'created' as const,
        actor: 'runtime',
        target: `grant-${index + 1}`,
        created_at: 1_768_000_000 + index,
      })),
    };
    const parsed = parseSecurityReadModel(model);
    expect(parsed.ok).toBe(true);
    if (!parsed.ok) {
      return;
    }
    const view = buildSecurityView(parsed.value);
    const grants = view.categories.find((category) => category.id === 'grants')!;
    expect(grants.count).toBe(10);
    expect(grants.truncated).toBe(true);
    expect(grants.entries).toHaveLength(SECURITY_MAX_CATEGORY_ENTRIES);
    expect(grants.entries.map((entry) => entry.seq)).toEqual([10, 9, 8, 7, 6, 5, 4, 3]);
  });

  it('renders an empty model with zero counts in fixed category order', () => {
    const parsed = parseSecurityReadModel({
      schema_version: 1,
      project_id: 'project-test',
      captured_at: 1_768_001_000,
      truncated: false,
      entries: [],
    });
    expect(parsed.ok).toBe(true);
    if (!parsed.ok) {
      return;
    }
    const view = buildSecurityView(parsed.value);
    expect(view.entryCount).toBe(0);
    expect(view.categories).toHaveLength(SECURITY_CATEGORY_ORDER.length);
    expect(view.categories.every((category) => category.count === 0)).toBe(true);
    expect(view.categories.every((category) => category.entries.length === 0)).toBe(true);
  });
});
