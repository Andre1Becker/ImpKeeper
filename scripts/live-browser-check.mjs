#!/usr/bin/env node
// Drives the built live web UI in a real Chromium against a real
// `impkeeper serve --api-write --api-ui-dir` process and the loopback fixture
// provider. This is local real-process evidence, not live provider evidence.
//
// Prerequisite (from the repository root): (cd ui && npm ci)
// Run: node scripts/live-browser-check.mjs
// The script builds the binary and the bundle itself, so a stale build cannot
// pass, and prints their SHA-256 hashes.
// Override: CHROMIUM_PATH.
//
// Secrets are generated per run, kept in a private temporary directory and
// never printed.

import { spawn, execFileSync } from 'node:child_process';
import { createHash, randomBytes } from 'node:crypto';
import {
  chmodSync,
  cpSync,
  existsSync,
  mkdtempSync,
  readFileSync,
  readdirSync,
  rmSync,
  writeFileSync,
} from 'node:fs';
import { createRequire } from 'node:module';
import { createServer } from 'node:net';
import { tmpdir } from 'node:os';
import path from 'node:path';
import { createInterface } from 'node:readline';
import { fileURLToPath } from 'node:url';

const repo = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const { chromium } = createRequire(path.join(repo, 'ui/package.json'))('playwright');
const bin = path.join(repo, 'target/debug/impkeeper');
const bundle = path.join(repo, 'ui/dist/web');
const PROJECT = 'project-a';
const TASK = 'task-browser';
const GOAL = "Read the current project's report and return a JSON citation (test, file, line).";
const TIMEOUT = 20_000;

// Both builds throw on failure.
execFileSync('cargo', ['build', '--locked', '-p', 'impkeeper-cli'], {
  cwd: repo,
  stdio: 'inherit',
});
execFileSync('npm', ['run', 'build'], { cwd: path.join(repo, 'ui'), stdio: 'ignore' });

const sha256 = (data) => createHash('sha256').update(data).digest('hex');
const bundleHash = sha256(
  readdirSync(bundle, { recursive: true, withFileTypes: true })
    .filter((entry) => entry.isFile())
    .map((entry) => path.join(entry.parentPath, entry.name))
    .sort()
    .map((file) => `${path.relative(bundle, file)} ${sha256(readFileSync(file))}\n`)
    .join(''),
);
console.log(`binary sha256 ${sha256(readFileSync(bin))}`);
console.log(`bundle sha256 ${bundleHash}`);

const run = mkdtempSync(path.join(tmpdir(), 'impkeeper-browser-'));
chmodSync(run, 0o700);
const children = [];
let browser;
let passed = 0;

function ok(condition, label) {
  if (!condition) {
    throw new Error(label);
  }
  passed += 1;
  console.log(`ok ${label}`);
}

function freePort() {
  return new Promise((resolve, reject) => {
    const server = createServer();
    server.on('error', reject);
    server.listen(0, '127.0.0.1', () => {
      const { port } = server.address();
      server.close(() => resolve(port));
    });
  });
}

/** Starts a child and resolves once its first stdout line arrives. */
function start(command, args, output) {
  const child = spawn(command, args, { stdio: ['ignore', 'pipe', 'pipe'] });
  children.push(child);
  child.stderr.on('data', (chunk) => output.push(chunk.toString()));
  return new Promise((resolve, reject) => {
    const lines = createInterface({ input: child.stdout });
    lines.once('line', (line) => resolve(JSON.parse(line)));
    lines.on('line', (line) => output.push(`${line}\n`));
    child.once('exit', (code) => reject(new Error(`${path.basename(command)} exited ${code}`)));
  });
}

async function main() {
  const tokenFile = path.join(run, 'enroll.token');
  const reauthFile = path.join(run, 'owner.reauth');
  const secrets = [];
  execFileSync(bin, ['enrollment', 'issue', '--token-file', tokenFile], { stdio: 'ignore' });
  const token = JSON.parse(
    execFileSync(bin, ['enrollment', 'show', '--token-file', tokenFile]).toString(),
  ).enrollment_token;
  const reauth = `reauth-${randomBytes(24).toString('hex')}`;
  writeFileSync(reauthFile, reauth, { mode: 0o600 });
  secrets.push(token, reauth);
  cpSync(path.join(repo, 'fixtures/mvp', PROJECT), path.join(run, PROJECT), { recursive: true });

  const providerLog = [];
  const provider = await start(
    'python3',
    [
      path.join(repo, 'fixtures/mvp/fixture-provider.py'),
      '--addr',
      `127.0.0.1:${await freePort()}`,
      '--script',
      'approval-then-citation',
    ],
    providerLog,
  );

  const port = await freePort();
  const origin = `http://127.0.0.1:${port}`;
  const serviceLog = [];
  const serveArgs = [
      'serve',
      '--db',
      path.join(run, 'service.sqlite'),
      '--project',
      PROJECT,
      '--project-root',
      path.join(run, PROJECT),
      '--report',
      'reports/test-report.json',
      '--base-url',
      `http://${provider.address}`,
      '--model',
      'fixture-model',
      '--model-version',
      '1',
      '--poll-millis',
      '200',
      '--api-addr',
      `127.0.0.1:${port}`,
      '--api-allowed-origin',
      origin,
      '--api-audit-db',
      path.join(run, 'audit.db'),
      '--api-enrollment-token-file',
      tokenFile,
      '--api-owner-reauth-file',
      reauthFile,
      '--api-write',
      '--ask-read',
      '--api-ui-dir',
      bundle,
  ];
  const ready = await start(bin, serveArgs, serviceLog);
  ok(ready.kind === 'product_api_ready', 'service ready with the web UI bundle');

  browser = await chromium.launch(
    process.env.CHROMIUM_PATH ? { executablePath: process.env.CHROMIUM_PATH } : {},
  );
  const page = await browser.newPage();
  page.setDefaultTimeout(TIMEOUT);
  const problems = [];
  page.on('pageerror', (error) => problems.push(`page error: ${error.message}`));
  page.on('console', (message) => {
    if (/content security policy/i.test(message.text())) {
      problems.push(`console: ${message.text()}`);
    }
  });
  page.on('request', (request) => {
    if (!request.url().startsWith(`${origin}/`) && !request.url().startsWith('data:')) {
      problems.push(`cross-origin request: ${request.url()}`);
    }
  });
  await page.addInitScript(() => {
    window.cspViolations = [];
    document.addEventListener('securitypolicyviolation', (event) => {
      window.cspViolations.push(`${event.violatedDirective} ${event.blockedURI}`);
    });
  });
  const byId = (id) => page.getByTestId(id);
  const violations = () => page.evaluate(() => window.cspViolations);
  const fonts = () =>
    page.evaluate(async () => {
      await document.fonts.ready;
      return [...document.fonts].map((font) => font.status);
    });
  // "No failed font" alone would also pass if no font was ever requested.
  const fontsLoaded = async () => {
    const states = await fonts();
    return states.includes('loaded') && !states.includes('error');
  };

  await page.goto(`${origin}/`);
  await page.locator('#root > *').first().waitFor();
  ok((await violations()).length === 0, 'fixture shell loads without CSP violations');
  ok(await fontsLoaded(), 'fixture shell fonts load');

  const response = await page.goto(`${origin}/?live=1&project=${PROJECT}`);
  ok(response.status() === 200, 'live page served');
  ok(
    response.headers()['content-security-policy'].includes("frame-ancestors 'none'"),
    'live page carries the header policy',
  );
  await byId('live-connect-form').waitFor();
  await byId('live-token-input').fill(token);
  await byId('live-connect').click();
  await byId('live-task-list-empty').waitFor();
  ok(true, 'enrolled and loaded the empty task list');

  await byId('live-reauth-secret-input').fill(reauth);
  await byId('live-reauth-button').click();
  await page.locator('[data-testid="live-reauth-state"][data-reauth="fresh"]').waitFor();
  ok(true, 'fresh owner reauthentication recorded');

  await byId('live-task-id-input').fill(TASK);
  await byId('live-goal-input').fill(GOAL);
  await byId('live-submit-review').click();
  await byId('live-submit-confirm').click();
  const row = byId(`live-task-${TASK}`);
  await row.waitFor();
  ok(true, 'task submitted and listed');
  await row.click();
  const count = byId('live-stream-count');
  await count.waitFor();

  /** Reloads the task list until the task row matches. */
  async function waitForTask(pattern) {
    const deadline = Date.now() + TIMEOUT;
    while (Date.now() < deadline) {
      await byId('live-reload-tasks').click();
      await page.waitForTimeout(300);
      if (pattern.test(await row.innerText())) {
        return;
      }
    }
    throw new Error(`task never matched ${pattern}: ${await row.innerText()}`);
  }
  const events = async () => Number((await count.innerText()).match(/\d+/)?.[0] ?? Number.NaN);

  await waitForTask(/waiting/i);
  await page.waitForTimeout(500);
  const waitingEvents = await events();
  ok(
    waitingEvents > 0,
    `event stream shows progress to the approval wait (${waitingEvents} events)`,
  );

  // Pause the approval wait at the retained checkpoint; resume follows below.
  await byId('live-control-pause').click();
  ok(
    (await byId('live-control-confirm-text').innerText()).includes('last saved checkpoint'),
    'pause confirmation names the retained checkpoint',
  );
  await byId('live-control-confirm').click();
  await byId('live-control-status').filter({ hasText: 'pause accepted' }).waitFor();
  await waitForTask(/paused/i);
  ok(
    (await byId('live-control-pause').count()) === 0,
    'task paused by the service and pause is no longer offered',
  );

  await byId('live-approval-load').click();
  await byId('live-approval-list').waitFor();
  await page.locator('[data-testid^="live-approval-approve-"]').click();
  await byId('live-approval-confirm').click();
  await byId('live-approval-status').waitFor();
  ok(true, 'approval decided');

  await waitForTask(/paused/i);
  await byId('live-control-resume').click();
  await byId('live-control-confirm').click();
  await byId('live-control-status').filter({ hasText: 'resume accepted' }).waitFor();
  ok(true, 'paused task resumed');

  await waitForTask(/completed/i);
  const deadline = Date.now() + TIMEOUT;
  while ((await events()) <= waitingEvents && Date.now() < deadline) {
    await page.waitForTimeout(200);
  }
  ok(
    (await events()) > waitingEvents,
    `event stream advanced to completion (${await events()} events)`,
  );

  ok((await violations()).length === 0, 'live flow ran without CSP violations');
  ok(await fontsLoaded(), 'live page fonts load');
  ok(problems.length === 0, `no page errors or cross-origin requests ${problems.join('; ')}`);
  // Positive control: the violation listener does see a blocked connection.
  await page.evaluate(() => fetch('http://blocked.invalid/').catch(() => {}));
  await page.waitForFunction(() => window.cspViolations.length > 0);
  ok(true, 'violation listener positive control');

  // A second device at phone width loses its session when the service restarts.
  await page.setViewportSize({ width: 390, height: 844 });
  const recorded = await events();
  const service = children.at(-1);
  const exited = new Promise((resolve) => service.once('exit', resolve));
  service.kill();
  await exited;
  // With the service stopped, replace the consumed token as the runbook does.
  execFileSync(bin, ['enrollment', 'reissue', '--token-file', tokenFile], { stdio: 'ignore' });
  const renewed = JSON.parse(
    execFileSync(bin, ['enrollment', 'show', '--token-file', tokenFile]).toString(),
  ).enrollment_token;
  secrets.push(renewed);
  await start(bin, serveArgs, serviceLog);
  await byId('live-session-ended').waitFor();
  ok(
    /new one-time enrollment token/.test(await byId('live-session-ended').innerText()),
    'restart ends the session visibly at phone width',
  );
  ok((await row.count()) === 0, 'ended session leaves no task data on screen');
  await byId('live-token-input').fill(renewed);
  await byId('live-connect').click();
  await row.click();
  await count.waitFor();
  const replayDeadline = Date.now() + TIMEOUT;
  while ((await events()) !== recorded && Date.now() < replayDeadline) {
    await page.waitForTimeout(200);
  }
  ok((await events()) === recorded, `re-enrolled device replays all ${recorded} events`);
  ok(
    await page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth),
    'no horizontal overflow at phone width',
  );

  const output = serviceLog.join('') + providerLog.join('');
  ok(output.includes('"tick"'), 'service output captured');
  ok(
    !secrets.some((secret) => output.includes(secret)),
    'no secret in service or provider output',
  );
  // readFileSync throws when the database is missing; recent rows may be in the WAL.
  const wal = path.join(run, 'audit.db-wal');
  const audit = Buffer.concat([
    readFileSync(path.join(run, 'audit.db')),
    existsSync(wal) ? readFileSync(wal) : Buffer.alloc(0),
  ]);
  ok(audit.includes('/api/v1/auth/enroll'), 'audit database holds the enrollment row');
  ok(!secrets.some((secret) => audit.includes(secret)), 'no secret in audit database');
}

try {
  await main();
  console.log(`passed ${passed} checks (local real-process evidence, fixture provider)`);
} catch (error) {
  // Messages may quote filled values; never echo a generated secret.
  const message = String(error.message).replace(/(enroll|reauth)-[0-9a-f]{16,}/g, '[secret]');
  console.error(`FAIL after ${passed} checks: ${message}`);
  process.exitCode = 1;
} finally {
  await browser?.close();
  for (const child of children) {
    child.kill();
  }
  rmSync(run, { recursive: true, force: true });
}
