#!/usr/bin/env node
/**
 * WP12 shell accessibility and CI hardening: fail-closed flake policy check.
 *
 * Policy contract (`interface_flake_policy`):
 * - at most one non-critical flaky test may be quarantined;
 * - every quarantined test names its owner and reason;
 * - a critical test can never be quarantined (a critical flake keeps the
 *   release gate blocked);
 * - every listed test title must exist in the current Playwright e2e specs,
 *   so renamed/removed tests cannot leave a vacuous policy behind.
 */

import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

export const FLAKE_POLICY_LABEL = 'interface_flake_policy';
export const FLAKE_POLICY_VERSION = 1;
export const MAX_QUARANTINED = 1;

const POLICY_KEYS = ['version', 'critical', 'quarantined'];
const QUARANTINE_KEYS = ['test', 'owner', 'reason'];

function isRecord(value) {
  return typeof value === 'object' && value !== null && !Array.isArray(value);
}

function exactKeys(record, keys) {
  const actual = Object.keys(record).sort();
  const expected = [...keys].sort();
  return actual.length === expected.length && actual.every((key, index) => key === expected[index]);
}

function nonEmptyString(value) {
  return typeof value === 'string' && value.trim().length > 0;
}

function escapeRegExp(value) {
  return value.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
}

/**
 * Matches a validated quarantined Playwright test title as a full title
 * pattern; returns null when nothing is quarantined.
 */
export function quarantineGrepInvert(policy) {
  const quarantined = policy?.quarantined ?? [];
  if (quarantined.length === 0) {
    return null;
  }
  const titles = quarantined.map((entry) => `^${escapeRegExp(entry.test)}$`);
  return new RegExp(titles.join('|'));
}

/**
 * Validates a parsed flake policy against the collected Playwright test titles.
 * Returns `{ ok: true, policy }` or `{ ok: false, errors }`.
 */
export function validateFlakePolicy(input, knownTests) {
  const errors = [];
  const fail = (message) => errors.push(message);
  if (!isRecord(input)) {
    return { ok: false, errors: [`${FLAKE_POLICY_LABEL}: policy must be a JSON object`] };
  }
  if (!exactKeys(input, POLICY_KEYS)) {
    fail(`${FLAKE_POLICY_LABEL}: policy keys must be exactly ${POLICY_KEYS.join(', ')}`);
  }
  if (input.version !== FLAKE_POLICY_VERSION) {
    fail(`${FLAKE_POLICY_LABEL}: version must be ${FLAKE_POLICY_VERSION}`);
  }
  const known = new Set(knownTests);
  if (known.size !== knownTests.length) {
    fail(`${FLAKE_POLICY_LABEL}: duplicate e2e spec test titles are not allowed`);
  }
  const critical = input.critical;
  if (!Array.isArray(critical)) {
    fail(`${FLAKE_POLICY_LABEL}: critical must be an array of test titles`);
  } else {
    if (critical.length === 0) {
      fail(`${FLAKE_POLICY_LABEL}: critical must list at least one test title`);
    }
    const seen = new Set();
    for (const title of critical) {
      if (!nonEmptyString(title)) {
        fail(`${FLAKE_POLICY_LABEL}: critical entries must be non-empty test titles`);
        continue;
      }
      if (seen.has(title)) {
        fail(`${FLAKE_POLICY_LABEL}: duplicate critical test title: ${title}`);
      }
      seen.add(title);
      if (!known.has(title)) {
        fail(`${FLAKE_POLICY_LABEL}: critical test title not found in e2e specs: ${title}`);
      }
    }
  }
  const quarantined = input.quarantined;
  if (!Array.isArray(quarantined)) {
    fail(`${FLAKE_POLICY_LABEL}: quarantined must be an array`);
  } else {
    if (quarantined.length > MAX_QUARANTINED) {
      fail(
        `${FLAKE_POLICY_LABEL}: at most ${MAX_QUARANTINED} non-critical flaky test may be quarantined`,
      );
    }
    const crit = Array.isArray(critical) ? new Set(critical) : new Set();
    for (const entry of quarantined) {
      if (!isRecord(entry)) {
        fail(`${FLAKE_POLICY_LABEL}: quarantined entries must be objects`);
        continue;
      }
      if (!exactKeys(entry, QUARANTINE_KEYS)) {
        fail(
          `${FLAKE_POLICY_LABEL}: quarantined entry keys must be exactly ${QUARANTINE_KEYS.join(', ')}`,
        );
        continue;
      }
      if (!nonEmptyString(entry.test)) {
        fail(`${FLAKE_POLICY_LABEL}: quarantined entry needs a test title`);
      } else {
        if (!known.has(entry.test)) {
          fail(
            `${FLAKE_POLICY_LABEL}: quarantined test title not found in e2e specs: ${entry.test}`,
          );
        }
        if (crit.has(entry.test)) {
          fail(
            `${FLAKE_POLICY_LABEL}: critical test cannot be quarantined; a critical flake keeps the release gate blocked: ${entry.test}`,
          );
        }
      }
      if (!nonEmptyString(entry.owner)) {
        fail(`${FLAKE_POLICY_LABEL}: quarantined test needs a named owner`);
      }
      if (!nonEmptyString(entry.reason)) {
        fail(`${FLAKE_POLICY_LABEL}: quarantined test needs a reason`);
      }
    }
  }
  if (Array.isArray(critical) && Array.isArray(quarantined)) {
    const covered = new Set(critical.filter(nonEmptyString));
    for (const entry of quarantined) {
      if (isRecord(entry) && nonEmptyString(entry.test)) {
        covered.add(entry.test);
      }
    }
    for (const title of knownTests) {
      if (!covered.has(title)) {
        fail(
          `${FLAKE_POLICY_LABEL}: every e2e spec test title must be critical or quarantined: ${title}`,
        );
      }
    }
  }
  if (errors.length > 0) {
    return { ok: false, errors };
  }
  return { ok: true, policy: input };
}

/** Reads the Playwright e2e spec titles in deterministic file order. */
export function collectPlaywrightTestTitles(e2eDir) {
  const files = fs
    .readdirSync(e2eDir)
    .filter((name) => name.endsWith('.spec.ts'))
    .sort();
  const titles = [];
  for (const file of files) {
    const source = fs
      .readFileSync(path.join(e2eDir, file), 'utf8')
      .replace(/\/\*[\s\S]*?\*\//g, '')
      .replace(/^\s*\/\/.*$/gm, '');
    for (const match of source.matchAll(/test\(\s*['"]([^'"]+)['"]/g)) {
      titles.push(match[1]);
    }
  }
  return titles;
}

/** Loads and validates a policy file; returns the validator result. */
export function loadFlakePolicy(policyPath, e2eDir) {
  let parsed;
  try {
    parsed = JSON.parse(fs.readFileSync(policyPath, 'utf8'));
  } catch (error) {
    return {
      ok: false,
      errors: [`${FLAKE_POLICY_LABEL}: unreadable or invalid JSON policy: ${error.message}`],
    };
  }
  return validateFlakePolicy(parsed, collectPlaywrightTestTitles(e2eDir));
}

const scriptDir = path.dirname(fileURLToPath(import.meta.url));
const isDirectRun =
  process.argv[1] !== undefined && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url);

if (isDirectRun) {
  const args = process.argv.slice(2);
  let policyPath = path.resolve(scriptDir, '../flake-policy.json');
  for (let index = 0; index < args.length; index += 1) {
    if (args[index] === '--policy') {
      policyPath = path.resolve(args[index + 1] ?? '');
      index += 1;
    } else {
      console.error(`${FLAKE_POLICY_LABEL}: unknown argument ${args[index]}`);
      process.exit(2);
    }
  }
  const e2eDir = path.resolve(scriptDir, '../apps/web/e2e');
  const result = loadFlakePolicy(policyPath, e2eDir);
  if (!result.ok) {
    for (const error of result.errors) {
      console.error(error);
    }
    process.exit(1);
  }
  console.log(
    `flake policy ok: ${result.policy.critical.length} critical tests, ${result.policy.quarantined.length} quarantined`,
  );
}
