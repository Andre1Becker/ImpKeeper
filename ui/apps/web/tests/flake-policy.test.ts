import { execFileSync } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { describe, expect, it } from 'vitest';
import {
  FLAKE_POLICY_LABEL,
  collectPlaywrightTestTitles,
  loadFlakePolicy,
  quarantineGrepInvert,
  validateFlakePolicy,
  type FlakePolicy,
} from '../../../scripts/flake-policy.mjs';

const here = path.dirname(fileURLToPath(import.meta.url));
const uiRoot = path.resolve(here, '../../..');
const e2eDir = path.resolve(uiRoot, 'apps/web/e2e');
const policyPath = path.resolve(uiRoot, 'flake-policy.json');
const scriptPath = path.resolve(uiRoot, 'scripts/flake-policy.mjs');

const KNOWN = ['critical test', 'non-critical flaky test', 'other test'];

function policy(overrides: Partial<FlakePolicy> = {}): FlakePolicy {
  return { version: 1, critical: [...KNOWN], quarantined: [], ...overrides };
}

describe('flake policy', () => {
  it('accepts the repository policy against the current e2e specs', () => {
    const result = loadFlakePolicy(policyPath, e2eDir);
    expect(result.ok, result.ok ? '' : result.errors.join('; ')).toBe(true);
    const titles = collectPlaywrightTestTitles(e2eDir);
    expect(titles.length).toBeGreaterThanOrEqual(16);
    expect(new Set(titles).size).toBe(titles.length);
    if (result.ok) {
      expect(result.policy.quarantined.length).toBeLessThanOrEqual(1);
      expect(result.policy.critical.length).toBe(titles.length);
    }
  });

  it('accepts an empty quarantine list with every test listed as critical', () => {
    expect(validateFlakePolicy(policy(), KNOWN).ok).toBe(true);
    expect(quarantineGrepInvert(policy())).toBeNull();
  });

  it('accepts one quarantined non-critical test with a named owner and skips only that title', () => {
    const withQuarantine = policy({
      critical: ['critical test', 'other test'],
      quarantined: [
        { test: 'non-critical flaky test', owner: 'owner-name', reason: 'tracked in issue' },
      ],
    });
    const result = validateFlakePolicy(withQuarantine, KNOWN);
    expect(result.ok, result.ok ? '' : result.errors.join('; ')).toBe(true);
    const invert = quarantineGrepInvert(withQuarantine);
    expect(invert).not.toBeNull();
    expect(invert!.test('non-critical flaky test')).toBe(true);
    expect(invert!.test('non-critical flaky test extended')).toBe(false);
    expect(invert!.test('non-critical flaky test (2)')).toBe(false);
  });

  it('escapes regex characters in quarantined titles', () => {
    const withQuarantine = policy({
      critical: [...KNOWN],
      quarantined: [{ test: 'flaky (a+b) [c]', owner: 'o', reason: 'r' }],
    });
    const known = [...KNOWN, 'flaky (a+b) [c]'];
    expect(validateFlakePolicy(withQuarantine, known).ok).toBe(true);
    const invert = quarantineGrepInvert(withQuarantine);
    expect(invert!.test('flaky (a+b) [c]')).toBe(true);
    expect(invert!.test('flaky aaab c')).toBe(false);
  });

  it('rejects more than one quarantined test', () => {
    const result = validateFlakePolicy(
      policy({
        critical: ['critical test'],
        quarantined: [
          { test: 'non-critical flaky test', owner: 'o', reason: 'r' },
          { test: 'other test', owner: 'o', reason: 'r' },
        ],
      }),
      KNOWN,
    );
    expect(result.ok).toBe(false);
    if (!result.ok) {
      expect(result.errors.join('\n')).toContain(`${FLAKE_POLICY_LABEL}`);
      expect(result.errors.join('\n')).toContain('at most 1');
    }
  });

  it('rejects quarantining a critical test', () => {
    const result = validateFlakePolicy(
      policy({
        critical: ['critical test', 'other test'],
        quarantined: [{ test: 'critical test', owner: 'o', reason: 'r' }],
      }),
      ['critical test', 'other test'],
    );
    expect(result.ok).toBe(false);
    if (!result.ok) {
      expect(result.errors.join('\n')).toContain('critical test cannot be quarantined');
    }
  });

  it('rejects a quarantine entry without a named owner or reason', () => {
    for (const [entry, needle] of [
      [{ test: 'non-critical flaky test', reason: 'r' }, 'keys must be exactly'],
      [{ test: 'non-critical flaky test', owner: '   ', reason: 'r' }, 'named owner'],
      [{ test: 'non-critical flaky test', owner: 'o' }, 'keys must be exactly'],
      [{ test: 'non-critical flaky test', owner: 'o', reason: '' }, 'needs a reason'],
    ] as const) {
      const result = validateFlakePolicy(
        policy({
          critical: ['critical test', 'other test'],
          quarantined: [entry as FlakePolicy['quarantined'][number]],
        }),
        KNOWN,
      );
      expect(result.ok, needle).toBe(false);
      if (!result.ok) {
        expect(result.errors.join('\n'), needle).toContain(needle);
      }
    }
  });

  it('rejects an empty critical list and silently uncovered tests', () => {
    const emptyCritical = validateFlakePolicy(policy({ critical: [] }), KNOWN);
    expect(emptyCritical.ok).toBe(false);
    expect(emptyCritical.ok ? '' : emptyCritical.errors.join('\n')).toContain(
      'critical must list at least one',
    );
    const uncovered = validateFlakePolicy(policy({ critical: ['critical test'] }), KNOWN);
    expect(uncovered.ok).toBe(false);
    if (!uncovered.ok) {
      expect(uncovered.errors.join('\n')).toContain(
        'every e2e spec test title must be critical or quarantined: non-critical flaky test',
      );
    }
  });

  it('rejects unknown, renamed, duplicate or duplicated known test titles', () => {
    expect(validateFlakePolicy(policy({ critical: ['missing test'] }), KNOWN).ok).toBe(false);
    expect(
      validateFlakePolicy(
        policy({
          critical: ['critical test', 'other test'],
          quarantined: [{ test: 'missing test', owner: 'o', reason: 'r' }],
        }),
        KNOWN,
      ).ok,
    ).toBe(false);
    expect(validateFlakePolicy(policy({ critical: [...KNOWN, 'critical test'] }), KNOWN).ok).toBe(
      false,
    );
    const duplicatedKnown = validateFlakePolicy(policy(), [...KNOWN, 'other test']);
    expect(duplicatedKnown.ok).toBe(false);
    expect(duplicatedKnown.ok ? '' : duplicatedKnown.errors.join('\n')).toContain(
      'duplicate e2e spec test titles',
    );
  });

  it('rejects unsupported versions, unknown keys and non-objects', () => {
    expect(validateFlakePolicy({ ...policy(), version: 2 }, KNOWN).ok).toBe(false);
    expect(validateFlakePolicy({ ...policy(), extra: true }, KNOWN).ok).toBe(false);
    expect(validateFlakePolicy([], KNOWN).ok).toBe(false);
    expect(validateFlakePolicy(null, KNOWN).ok).toBe(false);
  });

  it('cli exits zero for the repository policy and non-zero for a critical quarantine', () => {
    const okOutput = execFileSync(process.execPath, [scriptPath], {
      cwd: uiRoot,
      encoding: 'utf8',
    });
    expect(okOutput).toContain('flake policy ok');

    const real = JSON.parse(fs.readFileSync(policyPath, 'utf8')) as FlakePolicy;
    const broken: FlakePolicy = {
      ...real,
      quarantined: [{ test: real.critical[0]!, owner: 'owner', reason: 'should fail' }],
    };
    const tempDir = fs.mkdtempSync(path.join(os.tmpdir(), 'synapbench-flake-'));
    try {
      const tempPath = path.join(tempDir, 'flake-policy.json');
      fs.writeFileSync(tempPath, JSON.stringify(broken));
      let status = 0;
      let stderr = '';
      try {
        execFileSync(process.execPath, [scriptPath, '--policy', tempPath], {
          cwd: uiRoot,
          encoding: 'utf8',
          stdio: ['ignore', 'pipe', 'pipe'],
        });
      } catch (error) {
        const failure = error as { status?: number; stderr?: string };
        status = failure.status ?? -1;
        stderr = failure.stderr ?? '';
      }
      expect(status).toBe(1);
      expect(stderr).toContain('critical test cannot be quarantined');
    } finally {
      fs.rmSync(tempDir, { recursive: true, force: true });
    }
  });
});
