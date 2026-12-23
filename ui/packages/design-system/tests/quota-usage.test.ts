import { readFileSync } from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { describe, expect, it } from 'vitest';
import {
  MODEL_DISPLAY_INVALID,
  QUOTA_USAGE_IMPRECISE_NOTE,
  QUOTA_USAGE_LABELS,
  QUOTA_USAGE_LIMIT,
  QUOTA_USAGE_MAX_TIMESTAMP_SECONDS,
  QUOTA_USAGE_PAYLOAD_INVALID,
  QUOTA_USAGE_PERCENT_LIMIT,
  QUOTA_USAGE_PRODUCT_API_CONTRACT_VERSION,
  QUOTA_USAGE_RESPONSE_KEYS,
  QUOTA_USAGE_SCOPE_REF_MAX_CHARS,
  QUOTA_USAGE_SCOPES,
  QUOTA_USAGE_SNAPSHOT_KEYS,
  QUOTA_USAGE_SOURCE_DESCRIPTIONS,
  QUOTA_USAGE_SOURCE_LABELS,
  QUOTA_USAGE_STALE_AFTER_SECONDS,
  QUOTA_USAGE_STALE_TEXT,
  QUOTA_USAGE_THRESHOLD_ALTERNATIVES_PERCENT,
  QUOTA_USAGE_THRESHOLD_CHECKPOINT_PERCENT,
  QUOTA_USAGE_THRESHOLD_EXHAUSTED_PERCENT,
  QUOTA_USAGE_THRESHOLD_MOVE_NEW_WORK_PERCENT,
  QUOTA_USAGE_THRESHOLDS,
  QUOTA_USAGE_TONES,
  QUOTA_USAGE_TONE_LABELS,
  QUOTA_USAGE_UNKNOWN_TEXT,
  QUOTA_USAGE_WINDOWS,
  QUOTA_USAGE_WINDOW_LABEL_MAX_CHARS,
  QUOTA_USAGE_WINDOW_LABEL_PATTERN,
  formatQuotaPercent,
  formatQuotaTimestamp,
  parseModelDisplay,
  parseQuotaUsageResponse,
  parseQuotaUsageSnapshot,
  quotaSnapshotsForAccount,
  quotaUsagePercentTenths,
  quotaUsageSummary,
  quotaUsageTone,
  quotaWindowText,
  type QuotaUsageSnapshot,
} from '../src/index';

const here = path.dirname(fileURLToPath(import.meta.url));
const repoRoot = path.resolve(here, '../../../..');
const coreQuota = readFileSync(path.join(repoRoot, 'crates/synapbench-core/src/quota.rs'), 'utf8');
const storageQuota = readFileSync(
  path.join(repoRoot, 'crates/synapbench-storage/src/quota.rs'),
  'utf8',
);
const productApi = readFileSync(
  path.join(repoRoot, 'crates/synapbench-security/src/product_api.rs'),
  'utf8',
);
const remoteSource = readFileSync(
  path.join(repoRoot, 'crates/synapbench-security/src/remote.rs'),
  'utf8',
);
const providerQuotaUsage = readFileSync(
  path.join(repoRoot, 'crates/synapbench-providers/src/quota_usage.rs'),
  'utf8',
);

function rustConst(source: string, name: string): string {
  const match = new RegExp(`pub const ${name}: [A-Za-z0-9_&]+ = ([0-9_]+);`).exec(source);
  if (!match) {
    throw new Error(`missing Rust constant ${name}`);
  }
  return match[1]!.replace(/_/g, '');
}

function rustStringConst(source: string, name: string): string {
  const match = new RegExp(`pub const ${name}: &str = "([^"]+)";`).exec(source);
  if (!match) {
    throw new Error(`missing Rust string constant ${name}`);
  }
  return match[1]!;
}

function rustStringArray(source: string, name: string): string[] {
  const match = new RegExp(
    `(?:pub )?const ${name}: \\[&str; \\d+\\]\\s*=\\s*\\[([\\s\\S]*?)\\];`,
  ).exec(source);
  if (!match) {
    throw new Error(`missing Rust array ${name}`);
  }
  return [...match[1]!.matchAll(/"([^"]+)"/g)].map((entry) => entry[1]!);
}

function quotaEnumArms(source: string, name: string): string[] {
  const marker = `quota_enum!(${name} {`;
  const start = source.indexOf(marker);
  if (start === -1) {
    throw new Error(`missing Rust enum ${name}`);
  }
  const end = source.indexOf('})', start);
  const section = source.slice(start, end === -1 ? undefined : end);
  return [...section.matchAll(/[A-Za-z0-9]+ => "([a-z_]+)"/g)].map((entry) => entry[1]!);
}

const REFERENCE = 1_768_003_600;

function snapshot(overrides: Partial<QuotaUsageSnapshot> = {}): QuotaUsageSnapshot {
  return {
    scope: 'account',
    scope_ref: 'openai-work',
    window: 'session',
    window_label: '5h',
    label: 'reported',
    limit_value: 10_000,
    used_value: 300,
    reset_at: REFERENCE + 3_600,
    recorded_at: REFERENCE - 60,
    ...overrides,
  };
}

function summaryOf(snapshots: QuotaUsageSnapshot[], reference = REFERENCE) {
  const parsed = quotaUsageSummary(snapshots, reference);
  if (!parsed.ok) {
    throw new Error(`summary failed: ${parsed.label}`);
  }
  return parsed.value;
}

describe('WP06/WP13 plan-quota binding', () => {
  it('matches the Rust threshold, percent-scale and window-label constants', () => {
    expect(rustConst(coreQuota, 'QUOTA_THRESHOLD_ALTERNATIVES_PERCENT')).toBe(
      String(QUOTA_USAGE_THRESHOLD_ALTERNATIVES_PERCENT),
    );
    expect(rustConst(coreQuota, 'QUOTA_THRESHOLD_CHECKPOINT_PERCENT')).toBe(
      String(QUOTA_USAGE_THRESHOLD_CHECKPOINT_PERCENT),
    );
    expect(rustConst(coreQuota, 'QUOTA_THRESHOLD_MOVE_NEW_WORK_PERCENT')).toBe(
      String(QUOTA_USAGE_THRESHOLD_MOVE_NEW_WORK_PERCENT),
    );
    expect(rustConst(coreQuota, 'QUOTA_THRESHOLD_EXHAUSTED_PERCENT')).toBe(
      String(QUOTA_USAGE_THRESHOLD_EXHAUSTED_PERCENT),
    );
    expect(rustConst(coreQuota, 'PLAN_QUOTA_PERCENT_LIMIT')).toBe(
      String(QUOTA_USAGE_PERCENT_LIMIT),
    );
    expect(rustConst(coreQuota, 'MAX_QUOTA_WINDOW_LABEL_CHARS')).toBe(
      String(QUOTA_USAGE_WINDOW_LABEL_MAX_CHARS),
    );
    expect([...QUOTA_USAGE_THRESHOLDS]).toEqual([65, 80, 90, 100]);
    expect([...QUOTA_USAGE_TONES]).toEqual(quotaEnumArms(coreQuota, 'ThresholdStage'));
  });

  it('matches the Rust window-label charset and storage validation', () => {
    const validator =
      /pub fn valid_quota_window_label\(label: &str\) -> bool \{([\s\S]*?)\n\}/.exec(coreQuota);
    expect(validator, 'missing valid_quota_window_label').not.toBeNull();
    const body = validator![1]!;
    expect(body).toContain('label.len() <= MAX_QUOTA_WINDOW_LABEL_CHARS');
    expect(body).toContain('b.is_ascii_alphanumeric()');
    expect(body).toMatch(/matches!\(b, b'_' \| b'-'\)/);
    expect(QUOTA_USAGE_WINDOW_LABEL_PATTERN.source).toBe('^[A-Za-z0-9_-]{1,16}$');
    for (const valid of ['5h', 'Weekly', 'a_b-9', 'A'.repeat(16)]) {
      expect(QUOTA_USAGE_WINDOW_LABEL_PATTERN.test(valid), valid).toBe(true);
    }
    for (const invalid of ['', '5 h', 'Weekly!', 'é', 'A'.repeat(17)]) {
      expect(QUOTA_USAGE_WINDOW_LABEL_PATTERN.test(invalid), invalid).toBe(false);
    }
    expect(storageQuota).toContain('valid_quota_window_label(label)');
    expect(storageQuota).toContain('StorageError::Quota("quota_window_label")');
  });

  it('matches the Rust snapshot key set, wrapper key set, enums and labels', () => {
    expect(rustConst(productApi, 'PRODUCT_API_CONTRACT_VERSION')).toBe(
      String(QUOTA_USAGE_PRODUCT_API_CONTRACT_VERSION),
    );
    expect(rustConst(productApi, 'PRODUCT_QUOTA_USAGE_LIMIT')).toBe(String(QUOTA_USAGE_LIMIT));
    expect(rustStringArray(productApi, 'PRODUCT_QUOTA_USAGE_RESPONSE_KEYS')).toEqual([
      ...QUOTA_USAGE_RESPONSE_KEYS,
    ]);
    expect(rustStringArray(productApi, 'PRODUCT_QUOTA_USAGE_SNAPSHOT_KEYS')).toEqual([
      ...QUOTA_USAGE_SNAPSHOT_KEYS,
    ]);
    expect(rustStringArray(remoteSource, 'PRODUCT_QUOTA_SCOPES')).toEqual([...QUOTA_USAGE_SCOPES]);
    expect(rustStringArray(remoteSource, 'PRODUCT_QUOTA_WINDOWS')).toEqual([
      ...QUOTA_USAGE_WINDOWS,
    ]);
    expect(rustStringArray(remoteSource, 'PRODUCT_QUOTA_LABELS')).toEqual([...QUOTA_USAGE_LABELS]);
    expect([...QUOTA_USAGE_LABELS]).toEqual(quotaEnumArms(coreQuota, 'QuotaLabel'));
    expect([...QUOTA_USAGE_WINDOWS]).toEqual(quotaEnumArms(coreQuota, 'QuotaWindow'));
    expect(rustStringConst(providerQuotaUsage, 'WINDOW_LABEL_FIVE_HOUR')).toBe('5h');
    expect(rustStringConst(providerQuotaUsage, 'WINDOW_LABEL_WEEKLY')).toBe('Weekly');
  });
});

describe('quota usage snapshot parser', () => {
  it('accepts known and unknown snapshots and fails closed on drift', () => {
    const known = snapshot();
    expect(parseQuotaUsageSnapshot(known)).toEqual({ ok: true, value: known });
    const unknown = snapshot({
      label: 'unknown',
      limit_value: null,
      used_value: null,
      reset_at: null,
    });
    expect(parseQuotaUsageSnapshot(unknown)).toEqual({ ok: true, value: unknown });
    const upperBound = snapshot({
      limit_value: Number.MAX_SAFE_INTEGER,
      used_value: 0,
    });
    expect(parseQuotaUsageSnapshot(upperBound)).toEqual({ ok: true, value: upperBound });
    expect(parseQuotaUsageSnapshot({ ...known, extra: true })).toEqual({
      ok: false,
      label: QUOTA_USAGE_PAYLOAD_INVALID,
    });
    const missing = { ...known } as Record<string, unknown>;
    delete missing.reset_at;
    expect(parseQuotaUsageSnapshot(missing)).toEqual({
      ok: false,
      label: QUOTA_USAGE_PAYLOAD_INVALID,
    });
    for (const bad of [
      { ...known, scope: 'future' },
      { ...known, window: 'five_hour' },
      { ...known, label: 'invented' },
      { ...known, scope_ref: '' },
      { ...known, scope_ref: 'bad scope' },
      { ...known, scope_ref: 'a'.repeat(QUOTA_USAGE_SCOPE_REF_MAX_CHARS + 1) },
      { ...known, window_label: '5 h' },
      { ...known, window_label: 'a'.repeat(QUOTA_USAGE_WINDOW_LABEL_MAX_CHARS + 1) },
      { ...known, limit_value: 0 },
      { ...known, limit_value: null },
      { ...known, used_value: null },
      { ...known, used_value: -1 },
      { ...known, reset_at: 0 },
      { ...known, reset_at: -1 },
      { ...known, recorded_at: -1 },
      { ...known, recorded_at: 1.5 },
      { ...unknown, limit_value: 10_000 },
      { ...unknown, used_value: 0 },
      { ...unknown, reset_at: REFERENCE + 10 },
      { ...known, limit_value: Number.MAX_SAFE_INTEGER + 1 },
      { ...known, used_value: Number.MAX_SAFE_INTEGER + 1 },
      { ...known, reset_at: Number.MAX_SAFE_INTEGER + 1 },
      { ...known, recorded_at: Number.MAX_SAFE_INTEGER + 1 },
    ]) {
      expect(parseQuotaUsageSnapshot(bad)).toEqual({
        ok: false,
        label: QUOTA_USAGE_PAYLOAD_INVALID,
      });
    }
  });

  it('parses the exact four-key response wrapper and fails closed on drift', () => {
    const body = {
      contract_version: QUOTA_USAGE_PRODUCT_API_CONTRACT_VERSION,
      project_id: 'project-tidepool',
      snapshots: [snapshot()],
      truncated: false,
    };
    expect(parseQuotaUsageResponse(body)).toEqual({
      ok: true,
      value: {
        contract_version: QUOTA_USAGE_PRODUCT_API_CONTRACT_VERSION,
        project_id: 'project-tidepool',
        snapshots: [snapshot()],
        truncated: false,
      },
    });
    expect(parseQuotaUsageResponse({ ...body, extra: 'no' })).toEqual({
      ok: false,
      label: QUOTA_USAGE_PAYLOAD_INVALID,
    });
    expect(parseQuotaUsageResponse({ ...body, contract_version: 9 })).toEqual({
      ok: false,
      label: QUOTA_USAGE_PAYLOAD_INVALID,
    });
    expect(parseQuotaUsageResponse({ ...body, truncated: true })).toEqual({
      ok: false,
      label: QUOTA_USAGE_PAYLOAD_INVALID,
    });
    expect(
      parseQuotaUsageResponse({
        ...body,
        snapshots: Array.from({ length: QUOTA_USAGE_LIMIT + 1 }, () => snapshot()),
      }),
    ).toEqual({ ok: false, label: QUOTA_USAGE_PAYLOAD_INVALID });
    expect(
      parseQuotaUsageResponse({
        ...body,
        snapshots: [snapshot(), { ...snapshot(), extra: true }],
      }),
    ).toEqual({ ok: false, label: QUOTA_USAGE_PAYLOAD_INVALID });
    const full = Array.from({ length: QUOTA_USAGE_LIMIT }, (_, index) =>
      snapshot({ scope_ref: `account-${index}` }),
    );
    const truncated = parseQuotaUsageResponse({ ...body, snapshots: full, truncated: true });
    expect(truncated.ok).toBe(true);
    expect(parseQuotaUsageResponse({ ...body, snapshots: [snapshot(), snapshot()] })).toEqual({
      ok: false,
      label: QUOTA_USAGE_PAYLOAD_INVALID,
    });
  });
});

describe('quota usage formatting and thresholds', () => {
  it('formats one and two current windows in the compact form', () => {
    const one = summaryOf([snapshot()]);
    expect(one.state).toBe('usage');
    expect(one.compactText).toBe('3% 5h used');
    expect(one.accessibleLabel).toContain('3% 5h used');
    expect(one.accessibleLabel).toContain(QUOTA_USAGE_IMPRECISE_NOTE);
    const two = summaryOf([
      snapshot(),
      snapshot({
        window: 'weekly',
        window_label: 'Weekly',
        used_value: 20,
        reset_at: REFERENCE + 86_400,
      }),
    ]);
    expect(two.compactText).toBe('3% 5h used · 0.2% Weekly used');
    expect(two.compactWindows).toHaveLength(2);
    expect(two.windows).toHaveLength(2);
  });

  it('floors one decimal below 1 % and integers otherwise with a 100 % cap', () => {
    expect(formatQuotaPercent(0)).toBe('0.0');
    expect(formatQuotaPercent(2)).toBe('0.2');
    expect(formatQuotaPercent(9)).toBe('0.9');
    expect(formatQuotaPercent(10)).toBe('1');
    expect(formatQuotaPercent(39)).toBe('3');
    expect(formatQuotaPercent(999)).toBe('99');
    expect(formatQuotaPercent(1000)).toBe('100');
    expect(formatQuotaPercent(1200)).toBe('100');
    expect(formatQuotaPercent(-5)).toBe('0.0');
    const tenths = quotaUsagePercentTenths(snapshot({ used_value: 25 }));
    expect(tenths).toBe(2);
    expect(formatQuotaPercent(tenths!)).toBe('0.2');
    expect(quotaUsagePercentTenths(snapshot({ used_value: 12_000 }))).toBe(1000);
    expect(
      quotaUsagePercentTenths(snapshot({ label: 'unknown', limit_value: null, used_value: null })),
    ).toBeNull();
  });

  it('maps the Q30 65/80/90/100 % thresholds to the Rust stage names', () => {
    const cases: [number, string][] = [
      [0, 'normal'],
      [64, 'normal'],
      [65, 'prepare_alternatives'],
      [79, 'prepare_alternatives'],
      [80, 'prepare_checkpoint'],
      [89, 'prepare_checkpoint'],
      [90, 'move_new_work'],
      [99, 'move_new_work'],
      [100, 'exhausted'],
    ];
    for (const [percent, tone] of cases) {
      expect(quotaUsageTone(percent * 10), String(percent)).toBe(tone);
      const summary = summaryOf([snapshot({ used_value: percent * 100 })]);
      expect(summary.compactWindows[0]!.tone).toBe(tone);
      expect(summary.compactWindows[0]!.toneLabel).toBe(
        QUOTA_USAGE_TONE_LABELS[tone as keyof typeof QUOTA_USAGE_TONE_LABELS],
      );
      expect(summary.highestTone).toBe(tone);
    }
  });

  it('renders unknown as quota unknown and never as zero', () => {
    const summary = summaryOf([
      snapshot({ label: 'unknown', limit_value: null, used_value: null, reset_at: null }),
    ]);
    expect(summary.state).toBe('unknown');
    expect(summary.compactText).toBe(QUOTA_USAGE_UNKNOWN_TEXT);
    expect(summary.compactWindows).toEqual([]);
    expect(summary.windows[0]!.percentText).toBeNull();
    expect(summary.windows[0]!.compactText).toBeNull();
    expect(summary.windows[0]!.statusLabel).toBe('Quota unknown');
    expect(summary.compactText).not.toContain('0%');
    expect(summary.accessibleLabel).toContain(QUOTA_USAGE_UNKNOWN_TEXT);
    expect(summary.accessibleLabel).toContain(QUOTA_USAGE_IMPRECISE_NOTE);
    const empty = summaryOf([]);
    expect(empty.state).toBe('unknown');
    expect(empty.compactText).toBe(QUOTA_USAGE_UNKNOWN_TEXT);
  });

  it('does not show stale or expired snapshots as current', () => {
    const boundary = summaryOf([
      snapshot({ recorded_at: REFERENCE - QUOTA_USAGE_STALE_AFTER_SECONDS }),
    ]);
    expect(boundary.state).toBe('usage');
    expect(boundary.compactText).toBe('3% 5h used');
    const stale = summaryOf([
      snapshot({ recorded_at: REFERENCE - QUOTA_USAGE_STALE_AFTER_SECONDS - 1 }),
    ]);
    expect(stale.state).toBe('stale');
    expect(stale.compactText).toBe(QUOTA_USAGE_STALE_TEXT);
    expect(stale.compactWindows).toEqual([]);
    expect(stale.windows[0]!.status).toBe('stale');
    expect(stale.windows[0]!.statusLabel).toBe('Stale snapshot · not current');
    expect(stale.accessibleLabel).toContain(QUOTA_USAGE_IMPRECISE_NOTE);
    const future = summaryOf([snapshot({ recorded_at: REFERENCE + 1 })]);
    expect(future.state).toBe('stale');
    expect(future.windows[0]!.status).toBe('stale');
    expect(future.windows[0]!.statusLabel).toBe('Stale snapshot · not current');
    expect(future.compactText).toBe(QUOTA_USAGE_STALE_TEXT);
    const expired = summaryOf([snapshot({ reset_at: REFERENCE })]);
    expect(expired.state).toBe('expired');
    expect(expired.compactText).toBe('quota reset passed');
    expect(expired.accessibleLabel).toContain(QUOTA_USAGE_IMPRECISE_NOTE);
    expect(expired.windows[0]!.resetState).toBe('passed');
    const mixed = summaryOf([
      snapshot({ reset_at: REFERENCE - 10 }),
      snapshot({
        window: 'weekly',
        window_label: 'Weekly',
        used_value: 20,
        reset_at: REFERENCE + 60,
      }),
    ]);
    expect(mixed.state).toBe('usage');
    expect(mixed.compactText).toBe('0.2% Weekly used');
    expect(mixed.windows.find((window) => window.windowText === '5h')!.status).toBe('expired');
  });

  it('keeps detail fields for source, recorded time, reset and window label fallback', () => {
    const calculated = summaryOf([
      snapshot({
        label: 'calculated',
        window_label: null,
        reset_at: null,
      }),
    ]);
    const window = calculated.windows[0]!;
    expect(calculated.compactText).toBe('3% session used');
    expect(window.windowText).toBe('session');
    expect(window.sourceLabel).toBe(QUOTA_USAGE_SOURCE_LABELS.calculated);
    expect(window.sourceDescription).toBe(QUOTA_USAGE_SOURCE_DESCRIPTIONS.calculated);
    expect(window.recordedAtText).toBe('2026-01-10 00:05 UTC');
    expect(window.resetAtText).toBeNull();
    expect(window.resetState).toBe('none');
    expect(window.toneLabel).toBe('Below thresholds');
    const estimated = summaryOf([snapshot({ label: 'estimated' })]);
    expect(estimated.windows[0]!.sourceLabel).toBe('Estimated');
    const reported = summaryOf([snapshot()]);
    expect(reported.windows[0]!.sourceLabel).toBe('Reported');
    expect(reported.windows[0]!.recordedAtText).toBe(formatQuotaTimestamp(REFERENCE - 60));
    expect(reported.windows[0]!.resetAtText).toBe(formatQuotaTimestamp(REFERENCE + 3_600));
    expect(formatQuotaTimestamp(QUOTA_USAGE_MAX_TIMESTAMP_SECONDS + 1)).toBe('Unknown time');
    expect(quotaWindowText(snapshot({ window_label: 'Weekly', window: 'weekly' }))).toBe('Weekly');
    expect(quotaWindowText(snapshot({ window_label: null, window: 'weekly' }))).toBe('weekly');
  });

  it('filters active-account snapshots and keeps two compact windows in fixed order', () => {
    const snapshots = [
      snapshot({ scope_ref: 'openai-personal', used_value: 9_200 }),
      snapshot(),
      snapshot({
        window: 'weekly',
        window_label: 'Weekly',
        used_value: 20,
        reset_at: REFERENCE + 86_400,
      }),
      snapshot({
        window: 'subscription',
        window_label: 'Monthly',
        used_value: 500,
        reset_at: REFERENCE + 86_400,
      }),
      snapshot({
        window: 'daily',
        window_label: null,
        used_value: 100,
        reset_at: REFERENCE + 86_400,
      }),
      snapshot({ scope: 'task', scope_ref: 'openai-work', window: 'token', used_value: 50 }),
    ];
    const active = quotaSnapshotsForAccount(snapshots, 'openai-work');
    expect(active.map((entry) => entry.window)).toEqual([
      'session',
      'weekly',
      'subscription',
      'daily',
    ]);
    const summary = summaryOf(active);
    expect(summary.compactText).toBe('3% 5h used · 0.2% Weekly used');
    expect(summary.compactWindows.map((window) => window.windowText)).toEqual(['5h', 'Weekly']);
    expect(summary.windows.map((window) => window.windowText)).toEqual([
      '5h',
      'Weekly',
      'Monthly',
      'daily',
    ]);
  });

  it('derives the highest tone from every current window, not only the compact two', () => {
    const summary = summaryOf([
      snapshot(),
      snapshot({
        window: 'weekly',
        window_label: 'Weekly',
        used_value: 20,
        reset_at: REFERENCE + 86_400,
      }),
      snapshot({
        window: 'subscription',
        window_label: 'Monthly',
        used_value: 10_000,
        reset_at: REFERENCE + 86_400,
      }),
    ]);
    expect(summary.compactWindows).toHaveLength(2);
    expect(summary.compactText).toBe('3% 5h used · 0.2% Weekly used');
    expect(summary.highestTone).toBe('exhausted');
    expect(summary.accessibleLabel).toContain('Exhausted');
  });

  it('rejects duplicate snapshot identities and guards percent inputs', () => {
    expect(quotaUsageSummary([snapshot(), snapshot()], REFERENCE)).toEqual({
      ok: false,
      label: QUOTA_USAGE_PAYLOAD_INVALID,
    });
    const distinctWindow = quotaUsageSummary(
      [snapshot(), snapshot({ window: 'weekly', window_label: 'Weekly' })],
      REFERENCE,
    );
    expect(distinctWindow.ok).toBe(true);
    const malformed = (overrides: Partial<QuotaUsageSnapshot>) =>
      snapshot(overrides as Partial<QuotaUsageSnapshot>);
    expect(
      quotaUsagePercentTenths(
        malformed({ limit_value: 0 } as unknown as Partial<QuotaUsageSnapshot>),
      ),
    ).toBeNull();
    expect(
      quotaUsagePercentTenths(
        malformed({ used_value: 1.5 } as unknown as Partial<QuotaUsageSnapshot>),
      ),
    ).toBeNull();
    expect(
      quotaUsagePercentTenths(
        malformed({
          limit_value: Number.MAX_SAFE_INTEGER + 1,
        } as unknown as Partial<QuotaUsageSnapshot>),
      ),
    ).toBeNull();
  });

  it('is deterministic and never mutates its inputs', () => {
    const input = [
      snapshot(),
      snapshot({
        window: 'weekly',
        window_label: 'Weekly',
        used_value: 20,
        reset_at: REFERENCE + 86_400,
      }),
    ];
    const before = structuredClone(input);
    const first = summaryOf(input);
    const second = summaryOf(input);
    expect(first).toEqual(second);
    expect(input).toEqual(before);
    expect(quotaUsageSummary(input, -1)).toEqual({
      ok: false,
      label: QUOTA_USAGE_PAYLOAD_INVALID,
    });
    expect(quotaUsageSummary([snapshot()], Number.MAX_SAFE_INTEGER + 1)).toEqual({
      ok: false,
      label: QUOTA_USAGE_PAYLOAD_INVALID,
    });
    expect(quotaUsageSummary([{ ...snapshot(), extra: true }], REFERENCE)).toEqual({
      ok: false,
      label: QUOTA_USAGE_PAYLOAD_INVALID,
    });
  });
});

describe('model display fixture parser', () => {
  const valid = {
    referenceUnixSeconds: REFERENCE,
    activeAccountId: 'openai-work',
    accounts: [
      {
        id: 'openai-work',
        label: 'Work',
        provider: 'OpenAI Codex',
        model: 'gpt-5-codex',
        routeClass: 'subscription',
        priceLabel: null,
      },
      {
        id: 'anthropic-key',
        label: 'Console key',
        provider: 'Anthropic API',
        model: 'claude-sonnet-4-5',
        routeClass: 'api_key',
        priceLabel: '$3.00 / 1M input · $15.00 / 1M output',
      },
    ],
    quotaUsage: {
      contract_version: QUOTA_USAGE_PRODUCT_API_CONTRACT_VERSION,
      project_id: 'project-tidepool',
      snapshots: [snapshot()],
      truncated: false,
    },
  };

  it('accepts a valid fixture and a null quota-usage read model', () => {
    const parsed = parseModelDisplay(valid);
    expect(parsed.ok).toBe(true);
    if (parsed.ok) {
      expect(parsed.value.accounts).toHaveLength(2);
      expect(parsed.value.quotaUsage?.snapshots).toHaveLength(1);
    }
    const noUsage = parseModelDisplay({ ...valid, quotaUsage: null });
    expect(noUsage.ok).toBe(true);
  });

  it('fails a subscription price field closed and requires an API-key price', () => {
    const withPrice = structuredClone(valid);
    withPrice.accounts[0]!.priceLabel = '$0.01';
    expect(parseModelDisplay(withPrice)).toEqual({ ok: false, label: MODEL_DISPLAY_INVALID });
    const missingPrice = structuredClone(valid);
    missingPrice.accounts[1]!.priceLabel = null as unknown as string;
    expect(parseModelDisplay(missingPrice)).toEqual({ ok: false, label: MODEL_DISPLAY_INVALID });
  });

  it('fails malformed account, active id and quota payload shapes closed', () => {
    const duplicate = structuredClone(valid);
    duplicate.accounts[1]!.id = 'openai-work';
    expect(parseModelDisplay(duplicate)).toEqual({ ok: false, label: MODEL_DISPLAY_INVALID });
    expect(parseModelDisplay({ ...valid, activeAccountId: 'missing' })).toEqual({
      ok: false,
      label: MODEL_DISPLAY_INVALID,
    });
    expect(parseModelDisplay({ ...valid, extra: true })).toEqual({
      ok: false,
      label: MODEL_DISPLAY_INVALID,
    });
    const badQuota = structuredClone(valid) as unknown as { quotaUsage: Record<string, unknown> };
    badQuota.quotaUsage.snapshots = [{ ...snapshot(), extra: true }];
    expect(parseModelDisplay(badQuota)).toEqual({
      ok: false,
      label: QUOTA_USAGE_PAYLOAD_INVALID,
    });
    const badAccount = structuredClone(valid) as unknown as {
      accounts: Record<string, unknown>[];
    };
    badAccount.accounts[0]!.routeClass = 'free';
    expect(parseModelDisplay(badAccount)).toEqual({ ok: false, label: MODEL_DISPLAY_INVALID });
    const undeclaredAccountRef = structuredClone(valid) as unknown as {
      quotaUsage: { snapshots: Record<string, unknown>[] };
    };
    undeclaredAccountRef.quotaUsage.snapshots[0]!.scope_ref = 'ghost-account';
    expect(parseModelDisplay(undeclaredAccountRef)).toEqual({
      ok: false,
      label: MODEL_DISPLAY_INVALID,
    });
    const projectedScope = structuredClone(valid) as unknown as {
      quotaUsage: { snapshots: Record<string, unknown>[] };
    };
    projectedScope.quotaUsage.snapshots[0]!.scope = 'project';
    projectedScope.quotaUsage.snapshots[0]!.scope_ref = 'project-tidepool';
    expect(parseModelDisplay(projectedScope).ok).toBe(true);
    expect(parseModelDisplay(null)).toEqual({ ok: false, label: MODEL_DISPLAY_INVALID });
  });
});
