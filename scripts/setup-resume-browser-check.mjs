#!/usr/bin/env node
// Drives the built live web UI in a real Chromium against a real loopback
// `impkeeper serve --api-write --api-ui-dir` on a partial installation created
// through the CLI. It exercises the documented first-connect resume pairing:
// the service uses its own enrollment-token file (issued by
// `impkeeper enrollment issue`) while the setup draft names the setup-issued
// `owner.token`, so the service-owned-file refusal stays intact. No provider
// call is made; every secret is generated per run, kept in a private temporary
// directory and never printed.
//
// Prerequisite (from the repository root): (cd ui && npm ci)
// Run: node scripts/setup-resume-browser-check.mjs
// The script builds the binary and the bundle itself, so a stale build cannot
// pass, and prints their SHA-256 hashes.
// Override: CHROMIUM_PATH.

import { spawn, execFileSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import {
  chmodSync,
  existsSync,
  mkdirSync,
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

const run = mkdtempSync(path.join(tmpdir(), 'impkeeper-setup-resume-'));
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

function secretFile(file, data) {
  writeFileSync(file, data, { mode: 0o600 });
  chmodSync(file, 0o600);
}

/** Runs statements on one SQLite file with the Python standard library. */
function sqlite(file, statements) {
  execFileSync(
    'python3',
    [
      '-c',
      'import sqlite3, sys\nconn = sqlite3.connect(sys.argv[1])\nconn.executescript(sys.argv[2])\nconn.commit()\nconn.close()\n',
      file,
      statements,
    ],
    { stdio: 'ignore' },
  );
}

/** Rows of one read-only SQLite query as JSON with the Python standard library. */
function query(file, statement) {
  return JSON.parse(
    execFileSync(
      'python3',
      [
        '-c',
        'import json, sqlite3, sys\nconn = sqlite3.connect(sys.argv[1])\nprint(json.dumps(conn.execute(sys.argv[2]).fetchall()))\n',
        file,
        statement,
      ],
      { stdio: ['ignore', 'pipe', 'ignore'] },
    ).toString(),
  );
}

function manifest(mode) {
  return `version = 1
deployment_mode = "${mode}"
activate = true

[owner_authentication]
enrollment_token_file = "owner.token"

[vault]
file = "vault.bin"
passphrase_file = "vault.pass"
unlock_mode = "manual"

[[agent_profiles]]
name = "Helper"
slug = "helper"

[[projects]]
name = "App"
slug = "app"
root = "app"
policy_preset = "standard"
agent_profile = "helper"
`;
}

function setupStatus(db) {
  return JSON.parse(
    execFileSync(bin, ['setup', 'status', '--db', db], { stdio: ['ignore', 'pipe', 'ignore'] }),
  );
}

const STEPS = ['deployment_mode', 'owner_authentication', 'vault', 'agent_profiles', 'projects'];

async function main() {
  const passphrase = `resume-passphrase-${sha256(String(Math.random())).slice(0, 24)}`;
  const stateDb = path.join(run, 'service.sqlite');
  const auditDb = path.join(run, 'audit.db');
  const projectRoot = path.join(run, 'app');
  const ownerTokenFile = path.join(run, 'owner.token');
  const browserTokenFile = path.join(run, 'browser.token');
  mkdirSync(projectRoot, { recursive: true });
  writeFileSync(path.join(projectRoot, 'report.json'), '{}\n');

  // A throwaway complete setup creates the audit database schema; its audit
  // rows are cleared so the run starts from a fresh chain and the migration
  // triggers stay intact.
  const bootstrap = path.join(run, 'bootstrap');
  mkdirSync(path.join(bootstrap, 'app'), { recursive: true });
  secretFile(path.join(bootstrap, 'vault.pass'), `${passphrase}-bootstrap\n`);
  writeFileSync(path.join(bootstrap, 'setup.toml'), manifest('local'));
  execFileSync(
    bin,
    ['setup', '--manifest', 'setup.toml', '--db', 'state.sqlite', '--audit-db', auditDb],
    { cwd: bootstrap, stdio: 'ignore' },
  );
  rmSync(bootstrap, { recursive: true, force: true });
  sqlite(
    auditDb,
    `DROP TRIGGER audit_log_no_update;
     DROP TRIGGER audit_log_no_delete;
     DELETE FROM audit_log;
     CREATE TRIGGER audit_log_no_update BEFORE UPDATE ON audit_log
     BEGIN SELECT RAISE(ABORT, 'audit log is append-only'); END;
     CREATE TRIGGER audit_log_no_delete BEFORE DELETE ON audit_log
     BEGIN SELECT RAISE(ABORT, 'audit log is append-only'); END;`,
  );
  ok(
    query(auditDb, 'SELECT count(*) FROM audit_log')[0][0] === 0,
    'the run starts with an empty audit log',
  );

  // The partial installation: the CLI stops at the `vault` step (the audit
  // insert is blocked), leaving deployment_mode and owner_authentication
  // recorded and an issued `owner.token`.
  secretFile(path.join(run, 'vault.pass'), `${passphrase}\n`);
  writeFileSync(path.join(run, 'setup.toml'), manifest('local'));
  sqlite(
    auditDb,
    "CREATE TRIGGER block_vault BEFORE INSERT ON audit_log WHEN NEW.target = 'setup vault' BEGIN SELECT RAISE(ABORT, 'blocked'); END;",
  );
  let partialFailed = false;
  try {
    execFileSync(
      bin,
      [
        'setup',
        '--manifest',
        'setup.toml',
        '--db',
        path.basename(stateDb),
        '--audit-db',
        path.basename(auditDb),
      ],
      { cwd: run, stdio: 'ignore' },
    );
  } catch {
    partialFailed = true;
  }
  ok(partialFailed, 'the CLI setup stopped at the blocked vault step');
  sqlite(auditDb, 'DROP TRIGGER block_vault;');
  const ownerToken = readFileSync(ownerTokenFile, 'utf8');
  const issued = setupStatus(stateDb);
  ok(issued.state === 'partial', `CLI setup status before resume is partial (${issued.state})`);
  ok(
    JSON.stringify(issued.missing_steps) === JSON.stringify(STEPS.slice(2)),
    'CLI setup status lists vault, agent_profiles and projects as missing',
  );
  ok(!existsSync(path.join(run, 'vault.bin')), 'the partial installation has no vault file yet');

  // The supported pairing: the service's own enrollment token file is separate
  // from the setup-issued `owner.token` the resume draft names.
  execFileSync(bin, ['enrollment', 'issue', '--token-file', browserTokenFile], { stdio: 'ignore' });
  const browserToken = JSON.parse(
    execFileSync(bin, ['enrollment', 'show', '--token-file', browserTokenFile]).toString(),
  ).enrollment_token;
  const secrets = [browserToken, ownerToken.trim(), passphrase];

  const port = await freePort();
  const origin = `http://127.0.0.1:${port}`;
  const serviceLog = [];
  const serveArgs = [
    'serve',
    '--db',
    stateDb,
    '--project',
    'app',
    '--project-root',
    projectRoot,
    '--report',
    'report.json',
    '--base-url',
    'http://127.0.0.1:1',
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
    auditDb,
    '--api-enrollment-token-file',
    browserTokenFile,
    '--api-write',
    '--api-ui-dir',
    bundle,
  ];
  const ready = await start(bin, serveArgs, serviceLog);
  ok(ready.kind === 'product_api_ready', 'service ready with the web UI bundle');

  browser = await chromium.launch(
    process.env.CHROMIUM_PATH ? { executablePath: process.env.CHROMIUM_PATH } : {},
  );
  const context = await browser.newContext();
  const page = await context.newPage();
  page.setDefaultTimeout(TIMEOUT);
  const problems = [];
  const writes = [];
  page.on('pageerror', (error) => problems.push(`page error: ${error.message}`));
  page.on('request', (request) => {
    const url = new URL(request.url());
    if (request.method() === 'POST' && url.pathname.startsWith('/api/v1/setup/')) {
      if (url.pathname !== '/api/v1/setup/review') {
        writes.push(url.pathname);
      }
    }
    if (!request.url().startsWith(`${origin}/`) && !request.url().startsWith('data:')) {
      problems.push(`cross-origin request: ${request.url()}`);
    }
  });
  const byId = (id) => page.getByTestId(id);
  const api = (pathname) =>
    page.evaluate(async (url) => {
      const response = await fetch(url, { credentials: 'same-origin', cache: 'no-store' });
      return { status: response.status, body: await response.json() };
    }, pathname);

  const response = await page.goto(`${origin}/?live=1&project=app`);
  ok(response.status() === 200, 'live page served');
  await byId('live-connect-form').waitFor();
  await byId('live-token-input').fill(browserToken);
  await byId('live-connect').click();

  const notice = byId('live-setup-notice');
  await notice.waitFor();
  ok('Setup is not finished' === (await notice.locator('h2').innerText()).trim(), 'notice names unfinished setup');
  const missing = await notice.locator('li').allInnerTexts();
  ok(
    JSON.stringify(missing) === JSON.stringify(['Vault', 'Agent profiles', 'Projects']),
    `browser lists the missing steps (${missing.join(', ')})`,
  );
  const progressPartial = await api('/api/v1/setup');
  ok(progressPartial.status === 200 && progressPartial.body.phase === 'partial', 'API progress is partial');
  ok(
    JSON.stringify(progressPartial.body.missing_steps) === JSON.stringify(STEPS.slice(2)),
    'API missing steps match the CLI',
  );
  ok(
    JSON.stringify(progressPartial.body.done_steps) ===
      JSON.stringify(STEPS.filter((step) => !issued.missing_steps.includes(step))),
    'API done steps match the CLI record',
  );
  ok(await notice.getByText('impkeeper setup --db').count() >= 1, 'terminal command stays shown');

  await notice.getByRole('button', { name: 'Resume setup' }).click();
  const wizard = byId('live-setup-wizard');
  await wizard.waitFor();
  ok((await wizard.innerText()).includes('Next: Vault'), 'resume starts at the first missing step');
  await wizard.getByLabel('Agent profile name').fill('Helper');
  await wizard.getByLabel('Project name').fill('App');
  await wizard.getByLabel('Project root directory').fill('app');
  ok(writes.length === 0, 'no setup write before review');
  ok(!existsSync(path.join(run, 'vault.bin')), 'no vault file before review');

  await wizard.getByRole('button', { name: 'Review setup' }).click();
  await wizard.getByRole('heading', { name: 'Review' }).waitFor();
  const reviewText = await wizard.innerText();
  ok(reviewText.includes('Takes over the existing token file'), 'review keeps the existing token file');
  ok(reviewText.includes('Creates a new vault'), 'review plans the vault creation');
  ok(reviewText.includes('New projects: App'), 'review plans the new project');
  ok(writes.length === 0, 'review writes nothing');
  const progressAfterReview = await api('/api/v1/setup');
  ok(progressAfterReview.body.phase === 'partial', 'review leaves the record partial');

  for (const [step, name, button] of [
    ['vault', 'Vault', 'Write step: Vault'],
    ['agent_profiles', 'Agent profiles', 'Write step: Agent profiles'],
    ['projects', 'Projects', 'Write step: Projects'],
  ]) {
    const before = writes.length;
    await wizard.getByRole('button', { name: button }).click();
    await wizard.getByRole('button', { name: 'Confirm' }).waitFor();
    ok(writes.length === before, `no request before confirming ${step}`);
    await wizard.getByRole('button', { name: 'Confirm' }).click();
    await page.waitForFunction(
      (kind) => document.querySelector('[data-testid="live-setup-wizard"]')?.innerHTML.includes(kind),
      `${name} recorded.`,
    );
    ok(writes.length === before + 1 && writes.at(-1) === `/api/v1/setup/steps/${step}`, `${step} written once`);
    const progress = await api('/api/v1/setup');
    ok(progress.body.done_steps.includes(step), `${step} recorded in the API`);
  }
  ok(existsSync(path.join(run, 'vault.bin')), 'the vault file exists after its step');

  const progressBeforeActivation = await api('/api/v1/setup');
  ok(
    progressBeforeActivation.body.phase === 'awaiting_activation' &&
      progressBeforeActivation.body.missing_steps.length === 0,
    'API phase is awaiting_activation before activation',
  );
  const cliBefore = setupStatus(stateDb);
  ok(
    cliBefore.state === 'partial' && cliBefore.missing_steps.length === 0,
    'CLI status documents awaiting_activation as partial with no missing steps',
  );

  const activationRequests = writes.length;
  await wizard.getByRole('button', { name: 'Activate setup' }).click();
  await wizard.getByRole('button', { name: 'Confirm' }).waitFor();
  ok(writes.length === activationRequests, 'no request before confirming activation');
  await wizard.getByRole('button', { name: 'Confirm' }).click();
  await byId('live-setup-done').waitFor();
  ok(
    writes.length === activationRequests + 1 &&
      writes.at(-1) === '/api/v1/setup/activate',
    'activation sent once',
  );
  ok(
    (await byId('live-setup-done').innerText()).includes('Setup is activated'),
    'view shows the activation',
  );
  await byId('live-doctor-report').waitFor();
  ok(true, 'doctor report renders after activation');
  const progressActivated = await api('/api/v1/setup');
  ok(
    progressActivated.body.phase === 'activated' &&
      progressActivated.body.done_steps.length === STEPS.length &&
      progressActivated.body.missing_steps.length === 0,
    'API progress is activated with all steps done',
  );
  const cliAfter = setupStatus(stateDb);
  ok(
    cliAfter.state === 'activated' && cliAfter.missing_steps.length === 0,
    'CLI status is activated with no missing step',
  );
  ok(readFileSync(ownerTokenFile, 'utf8') === ownerToken, 'the issued owner token was not reissued');
  const vaultStep = await api('/api/v1/agent-profiles');
  ok(vaultStep.status === 200, 'registry is readable after activation');
  const projects = await api('/api/v1/projects');
  ok(
    projects.status === 200 &&
      projects.body.projects.some((project) => project.slug === 'app'),
    'activated project is in the registry',
  );

  // Completed install parity: a reload shows activated and no wizard.
  await page.reload();
  await byId('live-setup-status').waitFor();
  ok((await byId('live-setup-status').innerText()) === 'Setup is activated.', 'reload shows activated');
  ok((await page.getByTestId('live-setup-wizard').count()) === 0, 'no wizard on a completed install');
  await byId('live-doctor-report').waitFor();
  ok(true, 'doctor report renders on the completed install');

  const pageText = await page.locator('body').innerText();
  ok(
    !secrets.some((secret) => secret.length > 0 && pageText.includes(secret)),
    'no credential or token text is shown',
  );
  ok(problems.length === 0, `no page errors or cross-origin requests ${problems.join('; ')}`);
  const output = serviceLog.join('');
  ok(output.includes('"tick"'), 'service output captured');
  ok(!secrets.some((secret) => output.includes(secret)), 'no secret in service output');
  // Stop the service so the audit WAL is flushed and verify the clean chain.
  const service = children.at(-1);
  await new Promise((resolve) => {
    service.once('exit', resolve);
    service.kill();
  });
  const verified = JSON.parse(
    execFileSync(bin, ['audit-verify', '--db', auditDb], { stdio: ['ignore', 'pipe', 'inherit'] }).toString(),
  );
  ok(verified.valid === true, 'audit database chain verifies');
  const activationRows = query(
    auditDb,
    "SELECT outcome FROM audit_log WHERE action = 'policy_change' AND target = '/api/v1/setup/activate' ORDER BY seq",
  );
  ok(
    JSON.stringify(activationRows) === JSON.stringify([['started'], ['allowed']]),
    'audit database holds the activation rows',
  );
  const audit = readFileSync(auditDb);
  ok(!secrets.some((secret) => audit.includes(secret)), 'no secret in the audit database');
}

try {
  await main();
  console.log(`passed ${passed} checks (loopback real-process browser evidence, no provider call)`);
} catch (error) {
  const message = String(error.message).replace(/(enroll|owner)-[0-9a-f]{16,}/g, '[secret]');
  console.error(`FAIL after ${passed} checks: ${message}`);
  process.exitCode = 1;
} finally {
  await browser?.close();
  for (const child of children) {
    child.kill();
  }
  rmSync(run, { recursive: true, force: true });
}
