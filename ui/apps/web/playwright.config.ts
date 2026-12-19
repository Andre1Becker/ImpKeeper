import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { defineConfig, devices } from 'playwright/test';
import { loadFlakePolicy, quarantineGrepInvert } from '../../scripts/flake-policy.mjs';

const here = path.dirname(fileURLToPath(import.meta.url));
const uiRoot = path.resolve(here, '../..');
const e2eDir = path.resolve(here, 'e2e');
const flakePolicy = loadFlakePolicy(path.resolve(uiRoot, 'flake-policy.json'), e2eDir);
if (!flakePolicy.ok) {
  throw new Error(flakePolicy.errors.join('\n'));
}
const quarantined = quarantineGrepInvert(flakePolicy.policy);

export default defineConfig({
  testDir: './e2e',
  fullyParallel: false,
  // A critical test that flakes keeps the release gate blocked: retries stay
  // disabled and only a validated non-critical quarantine title is skipped.
  retries: 0,
  ...(quarantined ? { grepInvert: quarantined } : {}),
  reporter: 'list',
  use: {
    baseURL: 'http://127.0.0.1:4173',
    trace: 'off',
  },
  webServer: {
    command: 'npm run preview',
    cwd: path.resolve(here, '../..'),
    url: 'http://127.0.0.1:4173',
    reuseExistingServer: false,
    timeout: 120_000,
  },
  projects: [
    {
      name: 'chromium',
      use: { ...devices['Desktop Chrome'] },
    },
  ],
});
