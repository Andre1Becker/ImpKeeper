import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { expect, test } from 'playwright/test';

const here = path.dirname(fileURLToPath(import.meta.url));
const uiRoot = path.resolve(here, '../../..');
const driverSource = fs.readFileSync(path.join(uiRoot, 'apps/desktop/smoke/driver.js'), 'utf8');
const axeSource = fs.readFileSync(path.join(uiRoot, 'node_modules/axe-core/axe.min.js'), 'utf8');

interface SmokeReport {
  host: string;
  ok: boolean;
  fatal: string | null;
  checks: { id: string; ok: boolean; detail?: string }[];
  axe: { themes: unknown[]; totalViolations: number };
  privacy: { externalRequests: string[] };
  errors: { errors: string[]; consoleErrors: string[] };
  timings: Record<string, number>;
}

declare global {
  interface Window {
    __synapbenchSmokeTransport?: (report: SmokeReport) => void;
    __SYNAPBENCH_SMOKE_REPORT__?: SmokeReport;
    __SYNAPBENCH_SMOKE_HOST__?: string;
  }
}

test('the shared desktop parity smoke driver passes the same checks in Chromium', async ({
  page,
}) => {
  test.setTimeout(180_000);
  const nonLocalRequests: string[] = [];
  page.on('request', (request) => {
    const url = request.url();
    if (!url.startsWith('http://127.0.0.1:4173') && !url.startsWith('data:')) {
      nonLocalRequests.push(url);
    }
  });
  await page.addInitScript(axeSource);
  await page.addInitScript(`
    window.__SYNAPBENCH_SMOKE_HOST__ = 'chromium';
    window.__synapbenchSmokeTransport = function (report) {
      window.__SYNAPBENCH_SMOKE_REPORT__ = report;
    };
  `);
  await page.addInitScript(driverSource);
  await page.goto('/');
  await page.waitForFunction(() => Boolean(window.__SYNAPBENCH_SMOKE_REPORT__), null, {
    timeout: 150_000,
  });
  const report = await page.evaluate(() => window.__SYNAPBENCH_SMOKE_REPORT__);
  if (!report) {
    throw new Error('smoke driver produced no report');
  }
  expect(report.fatal).toBeNull();
  expect(report.checks.filter((entry) => !entry.ok)).toEqual([]);
  expect(report.checks.length).toBe(115);
  expect(report.axe.themes).toHaveLength(8);
  expect(report.axe.totalViolations).toBe(0);
  expect(report.privacy.externalRequests).toEqual([]);
  expect(nonLocalRequests).toEqual([]);
  expect(report.errors.errors).toEqual([]);
  expect(report.errors.consoleErrors).toEqual([]);
  expect(report.host).toBe('chromium');
  expect(report.ok).toBe(true);
});
