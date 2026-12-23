import { readFileSync } from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { expect, test, type Page, type Route } from 'playwright/test';
import AxeBuilder from '@axe-core/playwright';

const here = path.dirname(fileURLToPath(import.meta.url));
const BASE_URL = 'http://127.0.0.1:4173';
const ENROLL_TOKEN = 'enrollment-token-0123456789';
const RENEWED_TOKEN = 'enrollment-token-renewed-9876543210';
const CSRF = 'csrf-2-abcdef0123456789';
const HIDDEN = 'hidden-reasoning-marker-must-not-render';

const golden = JSON.parse(
  readFileSync(
    path.resolve(here, '../../../packages/design-system/tests/fixtures/live-api-rust-golden.json'),
    'utf8',
  ),
) as {
  project_id: string;
  task_id: string;
  task_list: unknown;
  event_stream: { body: string };
  write: Record<string, { status: number; body: unknown }>;
};

let externalRequests: string[] = [];
let pageErrors: string[] = [];
let consoleErrors: string[] = [];
let expectedConsoleErrors: string[] = [];

test.beforeEach(async ({ page }) => {
  externalRequests = [];
  pageErrors = [];
  consoleErrors = [];
  expectedConsoleErrors = [];
  page.on('request', (request) => {
    const url = request.url();
    if (!url.startsWith(BASE_URL) && !url.startsWith('data:')) {
      externalRequests.push(url);
    }
  });
  page.on('pageerror', (error) => pageErrors.push(error.message));
  page.on('console', (message) => {
    if (message.type() === 'error') {
      consoleErrors.push(message.text());
    }
  });
});

test.afterEach(() => {
  expect(externalRequests, 'external network requests').toEqual([]);
  expect(pageErrors, 'page errors').toEqual([]);
  const unexpectedConsoleErrors = consoleErrors.filter(
    (message) => !expectedConsoleErrors.includes(message),
  );
  expect(unexpectedConsoleErrors, 'console errors').toEqual([]);
  if (expectedConsoleErrors.length > 0) {
    expect([...consoleErrors].sort()).toEqual([...expectedConsoleErrors].sort());
  }
});

function withHiddenPayload(block: string): string {
  return block
    .split('\n')
    .map((line) => {
      if (!line.startsWith('data: ')) {
        return line;
      }
      const parsed = JSON.parse(line.slice('data: '.length)) as {
        event: { payload: Record<string, unknown> };
      };
      parsed.event.payload.reasoning = HIDDEN;
      parsed.event.payload.hidden_reasoning = HIDDEN;
      parsed.event.payload.content = HIDDEN;
      parsed.event.payload.summary = `${HIDDEN} free text`;
      return `data: ${JSON.stringify(parsed)}`;
    })
    .join('\n');
}

function goldenBlocks(): { first: string; second: string; third: string } {
  const body = golden.event_stream.body;
  const split = body.indexOf('\n\n') + 2;
  const first = withHiddenPayload(body.slice(0, split));
  const second = withHiddenPayload(body.slice(split));
  const payload = JSON.parse(
    second
      .split('\n')
      .find((line) => line.startsWith('data: '))!
      .slice('data: '.length),
  ) as { event: { payload: Record<string, unknown> } };
  const third = `id: 3\nevent: task_event\ndata: ${JSON.stringify({
    contract_version: 11,
    cursor: 'v1.browser-cursor-frame-3',
    event: { ...payload.event, seq: 3, state_version: 3 },
  })}\n\n`;
  return { first, second, third };
}

interface LiveRequests {
  paths: string[];
  streamUrls: string[];
  streamHeaders: Array<Record<string, string>>;
  enrollHeaders: Array<Record<string, string>>;
}

function createdTaskFrame(): string {
  return `id: 1\nevent: task_event\ndata: ${JSON.stringify({
    contract_version: 11,
    cursor: 'v1.browser-cursor-task-gamma-1',
    event: {
      seq: 1,
      project_id: golden.project_id,
      task_id: 'task-gamma',
      type: 'task_created',
      payload: { project_id: golden.project_id, task_id: 'task-gamma' },
      state_version: 1,
      created_at: 1767225600,
      schema_version: 1,
    },
  })}\n\n`;
}

async function installLiveRoutes(page: Page): Promise<LiveRequests> {
  const blocks = goldenBlocks();
  const log: LiveRequests = { paths: [], streamUrls: [], streamHeaders: [], enrollHeaders: [] };
  let streamCalls = 0;
  await page.route(/\/api\/v1\//, async (route: Route) => {
    const request = route.request();
    const url = request.url();
    const headers = request.headers();
    log.paths.push(new URL(url).pathname);
    if (url.endsWith('/api/v1/auth/enroll')) {
      log.enrollHeaders.push(headers);
      const token = headers['x-enrollment-token'];
      if (token !== ENROLL_TOKEN && token !== RENEWED_TOKEN) {
        await route.fulfill({
          status: 401,
          contentType: 'application/json',
          body: JSON.stringify({ error: 'invalid or already used enrollment token' }),
        });
        return;
      }
      await route.fulfill({
        status: 200,
        contentType: 'application/json',
        body: JSON.stringify({
          session_id: token === ENROLL_TOKEN ? 'session-2' : 'session-3',
          cookie_value: token === ENROLL_TOKEN ? 'tok-2' : 'tok-3',
          csrf_token: CSRF,
        }),
      });
      return;
    }
    if (url.includes('/events')) {
      streamCalls += 1;
      log.streamUrls.push(url);
      log.streamHeaders.push(headers);
      if (streamCalls === 1) {
        await route.fulfill({
          status: 200,
          headers: { 'content-type': 'text/event-stream' },
          body: blocks.first,
        });
      } else if (streamCalls === 2) {
        await route.fulfill({
          status: 200,
          headers: { 'content-type': 'text/event-stream' },
          body: blocks.second + blocks.third,
        });
      } else {
        await route.fulfill({
          status: 200,
          headers: { 'content-type': 'text/event-stream' },
          body: `event: resync\ndata: ${JSON.stringify({
            contract_version: 11,
            error: 'resync_required',
            min_seq: 6,
          })}\n\n`,
        });
      }
      return;
    }
    if (url.endsWith(`/projects/${golden.project_id}/tasks`)) {
      await route.fulfill({
        status: 200,
        contentType: 'application/json',
        body: JSON.stringify(golden.task_list),
      });
      return;
    }
    await route.fulfill({
      status: 404,
      contentType: 'application/json',
      body: JSON.stringify({ error: 'not_found' }),
    });
  });
  return log;
}

async function connect(page: Page, token = ENROLL_TOKEN): Promise<void> {
  await page.getByTestId('live-project-input').fill(golden.project_id);
  await page.getByTestId('live-token-input').fill(token);
  await page.getByTestId('live-device-input').fill('laptop');
  await page.getByTestId('live-connect').click();
  await expect(page.getByTestId('live-task-list')).toBeVisible();
}

test('live workspace connects, replays with cursor reconnect, keeps drafts and shows resync', async ({
  page,
}) => {
  const log = await installLiveRoutes(page);
  await page.goto(`/?live=1&project=${golden.project_id}`);
  await expect(page.getByTestId('live-tag')).toContainText('Live product API');
  await expect(page.locator('meta[http-equiv="Content-Security-Policy"]')).toHaveAttribute(
    'content',
    /connect-src 'self'/,
  );
  expect(await page.locator('body').innerText()).not.toContain('Local simulation');

  await connect(page);
  await expect(page.getByTestId('live-task-task-alpha')).toContainText('Running');
  await expect(page.getByTestId('live-task-task-beta')).toContainText('Queued');
  await expect(page.getByTestId('live-task-task-alpha')).toContainText('Auto resume');
  await expect(page.getByTestId('live-event-1')).toContainText('Task created');
  await expect(page.getByTestId('live-event-2')).toContainText('Status: Running');
  await expect(page.getByTestId('live-event-3')).toContainText('Status: Running');
  await expect(page.getByTestId('live-resync')).toContainText('sequence 6');
  await expect(page.getByTestId('live-stream-phase')).toHaveAttribute('data-phase', 'resync');

  expect(log.enrollHeaders).toHaveLength(1);
  expect(log.enrollHeaders[0]!['x-enrollment-token']).toBe(ENROLL_TOKEN);
  expect(log.streamUrls.length).toBeGreaterThanOrEqual(3);
  expect(log.streamUrls[0]).not.toContain('cursor=');
  expect(log.streamUrls[1]).toContain('cursor=');
  expect(log.streamUrls[2]).toContain('cursor=');
  for (const headers of log.streamHeaders) {
    expect(headers['x-csrf-token']).toBe(CSRF);
    expect(headers['origin']).toBeUndefined();
  }
  expect(await page.locator('body').innerText()).not.toContain(HIDDEN);
  expect(await page.content()).not.toContain(HIDDEN);

  const authorityButtons = await page
    .getByRole('button')
    .evaluateAll((buttons) =>
      buttons
        .map((button) => (button.textContent ?? '').trim())
        .filter((label) => /^(approve|deny|pause|stop|cancel|steer)/i.test(label)),
    );
  expect(authorityButtons).toEqual([]);

  const html = await page.content();
  expect(html).not.toContain(ENROLL_TOKEN);
  expect(html).not.toContain(CSRF);

  await page.getByTestId('live-draft').fill('draft: investigate failing test');
  await page.reload();
  await expect(page.getByTestId('live-tag')).toBeVisible();
  expect(await page.content()).not.toContain(ENROLL_TOKEN);
  await connect(page, RENEWED_TOKEN);
  await expect(page.getByTestId('live-draft')).toHaveValue('draft: investigate failing test');
  await expect(page.getByTestId('live-draft-note')).toContainText('never sent');
  expect(log.enrollHeaders).toHaveLength(2);
  expect(log.enrollHeaders[1]!['x-enrollment-token']).toBe(RENEWED_TOKEN);
  const expectedEventPath = `/api/v1/projects/${golden.project_id}/tasks/${golden.task_id}/events`;
  expect(
    log.paths.every(
      (url) =>
        url === '/api/v1/auth/enroll' ||
        url === `/api/v1/projects/${golden.project_id}/tasks` ||
        url === expectedEventPath,
    ),
  ).toBe(true);
});

test('live workspace passes accessibility, keyboard selection and reduced-motion checks', async ({
  page,
}) => {
  await page.emulateMedia({ reducedMotion: 'reduce', colorScheme: 'dark' });
  const blocks = goldenBlocks();
  let streamCalls = 0;
  await page.route(/\/api\/v1\//, async (route: Route) => {
    const url = route.request().url();
    if (url.endsWith('/api/v1/auth/enroll')) {
      await route.fulfill({
        status: 200,
        contentType: 'application/json',
        body: JSON.stringify({
          session_id: 'session-2',
          cookie_value: 'tok-2',
          csrf_token: CSRF,
        }),
      });
      return;
    }
    if (url.includes('/events')) {
      streamCalls += 1;
      if (streamCalls === 1) {
        await route.fulfill({
          status: 200,
          headers: { 'content-type': 'text/event-stream' },
          body: blocks.first,
        });
      } else {
        await route.fulfill({
          status: 200,
          headers: { 'content-type': 'text/event-stream' },
          body: `event: resync\ndata: ${JSON.stringify({
            contract_version: 11,
            error: 'resync_required',
            min_seq: 6,
          })}\n\n`,
        });
      }
      return;
    }
    if (url.endsWith(`/projects/${golden.project_id}/tasks`)) {
      await route.fulfill({
        status: 200,
        contentType: 'application/json',
        body: JSON.stringify(golden.task_list),
      });
      return;
    }
    await route.fulfill({ status: 404, contentType: 'application/json', body: '{}' });
  });

  await page.goto(`/?live=1&project=${golden.project_id}`);
  await connect(page);
  await expect(page.getByTestId('live-workspace')).toHaveAttribute('data-reduce-motion', 'true');
  await page.getByTestId('live-task-task-beta').focus();
  await page.keyboard.press('Enter');
  await expect(page.getByTestId('live-task-task-beta')).toHaveAttribute('aria-pressed', 'true');
  await expect(page.getByTestId('live-task-task-beta')).toHaveAttribute('aria-current', 'true');
  await expect(page.getByTestId('live-stream-phase')).toContainText('Resync required');
  const phaseText = await page.getByTestId('live-phase').innerText();
  expect(phaseText.trim().length).toBeGreaterThan(0);
  expect(await page.locator('body').innerText()).not.toContain(HIDDEN);
  expect(await page.content()).not.toContain(HIDDEN);

  const metrics = await page.evaluate(() => ({
    horizontalOverflow: document.documentElement.scrollWidth - document.documentElement.clientWidth,
    verticalOverflow: document.documentElement.scrollHeight - document.documentElement.clientHeight,
  }));
  expect(metrics.horizontalOverflow).toBeLessThanOrEqual(1);
  expect(metrics.verticalOverflow).toBeLessThanOrEqual(1);
  const axe = await new AxeBuilder({ page })
    .withTags(['wcag2a', 'wcag2aa', 'wcag21a', 'wcag21aa', 'wcag22aa'])
    .analyze();
  expect(axe.violations).toEqual([]);

  await page.setViewportSize({ width: 640, height: 450 });
  const zoomMetrics = await page.evaluate(() => ({
    horizontalOverflow: document.documentElement.scrollWidth - document.documentElement.clientWidth,
  }));
  expect(zoomMetrics.horizontalOverflow).toBeLessThanOrEqual(1);
  const zoomAxe = await new AxeBuilder({ page })
    .withTags(['wcag2a', 'wcag2aa', 'wcag21a', 'wcag21aa', 'wcag22aa'])
    .analyze();
  expect(zoomAxe.violations).toEqual([]);
});

test('live writer submits a task after owner reauthentication and explicit confirmation', async ({
  page,
}) => {
  const writeLog: {
    reauth: Array<{ headers: Record<string, string>; body: unknown }>;
    submit: Array<{ headers: Record<string, string>; body: unknown }>;
  } = { reauth: [], submit: [] };
  const paths: string[] = [];
  let gammaStreamCalls = 0;
  await page.route(/\/api\/v1\//, async (route: Route) => {
    const request = route.request();
    const url = request.url();
    const pathname = new URL(url).pathname;
    paths.push(pathname);
    if (url.endsWith('/api/v1/auth/enroll')) {
      await route.fulfill({
        status: 200,
        contentType: 'application/json',
        body: JSON.stringify({
          session_id: 'session-2',
          cookie_value: 'tok-2',
          csrf_token: CSRF,
        }),
      });
      return;
    }
    if (url.endsWith('/api/v1/auth/reauth')) {
      writeLog.reauth.push({ headers: request.headers(), body: request.postDataJSON() });
      await route.fulfill({
        status: 200,
        contentType: 'application/json',
        body: JSON.stringify(golden.write.reauth_success!.body),
      });
      return;
    }
    if (url.endsWith(`/tasks/task-gamma/events`)) {
      gammaStreamCalls += 1;
      if (gammaStreamCalls === 1) {
        await route.fulfill({
          status: 200,
          headers: { 'content-type': 'text/event-stream' },
          body: createdTaskFrame(),
        });
      } else {
        await route.fulfill({
          status: 200,
          headers: { 'content-type': 'text/event-stream' },
          body: `event: resync\ndata: ${JSON.stringify({
            contract_version: 11,
            error: 'resync_required',
            min_seq: 2,
          })}\n\n`,
        });
      }
      return;
    }
    if (url.includes('/events')) {
      await route.fulfill({
        status: 200,
        headers: { 'content-type': 'text/event-stream' },
        body: `event: resync\ndata: ${JSON.stringify({
          contract_version: 11,
          error: 'resync_required',
          min_seq: 2,
        })}\n\n`,
      });
      return;
    }
    if (url.endsWith(`/projects/${golden.project_id}/tasks`)) {
      if (request.method() === 'POST') {
        writeLog.submit.push({ headers: request.headers(), body: request.postDataJSON() });
        await route.fulfill({
          status: 201,
          contentType: 'application/json',
          body: JSON.stringify(golden.write.submit_created!.body),
        });
      } else {
        await route.fulfill({
          status: 200,
          contentType: 'application/json',
          body: JSON.stringify(golden.task_list),
        });
      }
      return;
    }
    await route.fulfill({
      status: 404,
      contentType: 'application/json',
      body: JSON.stringify({ error: 'not_found' }),
    });
  });

  await page.addInitScript((projectId: string) => {
    localStorage.setItem(`synapbench.live.goal.v1.${projectId}`, '{broken');
  }, golden.project_id);
  await page.goto(`/?live=1&project=${golden.project_id}`);
  await connect(page);
  await expect(page.getByTestId('live-goal-draft-error')).toContainText(
    'interface_live_goal_draft',
  );
  await expect(page.getByTestId('live-goal-input')).toHaveValue('');
  await expect(page.getByTestId('live-reauth-state')).toHaveAttribute('data-reauth', 'none');
  await expect(page.getByTestId('live-reauth-state')).toContainText('Not reauthenticated');

  const secret = 'owner-reauth-fixture-secret';
  await page.getByTestId('live-reauth-secret-input').fill(secret);
  await page.getByTestId('live-reauth-button').click();
  await expect(page.getByTestId('live-reauth-state')).toHaveAttribute('data-reauth', 'fresh');
  await expect(page.getByTestId('live-reauth-state')).toContainText(
    'Fresh reauthentication recorded',
  );
  expect(writeLog.reauth).toHaveLength(1);
  expect(writeLog.reauth[0]!.body).toEqual({ password: secret });
  expect(writeLog.reauth[0]!.headers['x-csrf-token']).toBe(CSRF);
  expect(writeLog.reauth[0]!.headers['origin']).toBe(BASE_URL);
  expect(writeLog.reauth[0]!.headers['content-type']).toContain('application/json');
  await expect(page.getByTestId('live-reauth-secret-input')).toHaveValue('');
  expect(await page.content()).not.toContain(secret);
  expect(await page.evaluate(() => JSON.stringify(localStorage))).not.toContain(secret);

  await page.getByTestId('live-task-id-input').fill('task-gamma');
  await page.getByTestId('live-goal-input').fill('inspect the failing report');
  await expect(page.getByTestId('live-goal-draft-error')).toHaveCount(0);
  expect(
    await page.evaluate(
      (projectId) => localStorage.getItem(`synapbench.live.goal.v1.${projectId}`),
      golden.project_id,
    ),
  ).toBe(JSON.stringify({ version: 1, goal: 'inspect the failing report' }));
  await page.getByTestId('live-submit-review').click();
  await expect(page.getByTestId('live-submit-confirm-panel')).toContainText('task-gamma');
  await expect(page.getByTestId('live-submit-confirm-panel')).toContainText(golden.project_id);
  await expect(page.getByTestId('live-submit-confirm-panel')).toContainText(
    'inspect the failing report',
  );
  expect(writeLog.submit).toHaveLength(0);
  await page.getByTestId('live-submit-close').click();
  await expect(page.getByTestId('live-submit-confirm-panel')).toHaveCount(0);
  expect(writeLog.submit).toHaveLength(0);

  await page.getByTestId('live-submit-review').click();
  await page.getByTestId('live-submit-confirm').click();
  await expect(page.getByTestId('live-task-task-gamma')).toContainText('Queued');
  await expect(page.getByTestId('live-task-task-gamma')).toHaveAttribute('aria-pressed', 'true');
  await expect(page.getByTestId('live-write-status')).toContainText(
    'Task task-gamma submitted (queued).',
  );
  await expect(page.getByTestId('live-task-id-input')).toHaveValue('');
  await expect(page.getByTestId('live-goal-input')).toHaveValue('');
  expect(
    await page.evaluate(
      (projectId) => localStorage.getItem(`synapbench.live.goal.v1.${projectId}`),
      golden.project_id,
    ),
  ).toBe(JSON.stringify({ version: 1, goal: '' }));
  expect(writeLog.submit).toHaveLength(1);
  expect(writeLog.submit[0]!.body).toEqual({
    task_id: 'task-gamma',
    goal: 'inspect the failing report',
  });
  expect(writeLog.submit[0]!.headers['x-csrf-token']).toBe(CSRF);
  expect(writeLog.submit[0]!.headers['origin']).toBe(BASE_URL);
  expect(writeLog.submit[0]!.headers['content-type']).toContain('application/json');
  await expect(page.getByTestId('live-event-1')).toContainText('Task created');
  expect(
    paths.filter(
      (pathname) =>
        pathname !== '/api/v1/auth/enroll' &&
        pathname !== '/api/v1/auth/reauth' &&
        pathname !== `/api/v1/projects/${golden.project_id}/tasks` &&
        !pathname.startsWith(`/api/v1/projects/${golden.project_id}/tasks/`),
    ),
  ).toEqual([]);
});

test('live writer keeps refusals visible, never retries and passes accessibility', async ({
  page,
}) => {
  await page.emulateMedia({ reducedMotion: 'reduce', colorScheme: 'dark' });
  expectedConsoleErrors = [
    'Failed to load resource: the server responded with a status of 403 (Forbidden)',
    'Failed to load resource: the server responded with a status of 409 (Conflict)',
    'Failed to load resource: the server responded with a status of 400 (Bad Request)',
  ];
  const secret = 'owner-reauth-fixture-secret';
  let submitCalls = 0;
  const responses = [
    golden.write.submit_before_reauth!,
    golden.write.submit_duplicate!,
    golden.write.submit_invalid_body!,
    golden.write.submit_invalid_body!,
  ];
  await page.route(/\/api\/v1\//, async (route: Route) => {
    const url = route.request().url();
    if (url.endsWith('/api/v1/auth/enroll')) {
      await route.fulfill({
        status: 200,
        contentType: 'application/json',
        body: JSON.stringify({
          session_id: 'session-2',
          cookie_value: 'tok-2',
          csrf_token: CSRF,
        }),
      });
      return;
    }
    if (url.endsWith('/api/v1/auth/reauth')) {
      await route.fulfill({
        status: 200,
        contentType: 'application/json',
        body: JSON.stringify(golden.write.reauth_success!.body),
      });
      return;
    }
    if (url.includes('/events')) {
      await route.fulfill({
        status: 200,
        headers: { 'content-type': 'text/event-stream' },
        body: `event: resync\ndata: ${JSON.stringify({
          contract_version: 11,
          error: 'resync_required',
          min_seq: 2,
        })}\n\n`,
      });
      return;
    }
    if (url.endsWith(`/projects/${golden.project_id}/tasks`)) {
      if (route.request().method() === 'POST') {
        submitCalls += 1;
        const response = responses[Math.min(submitCalls - 1, responses.length - 1)]!;
        await route.fulfill({
          status: response.status,
          contentType: 'application/json',
          body: JSON.stringify(response.body),
        });
      } else {
        await route.fulfill({
          status: 200,
          contentType: 'application/json',
          body: JSON.stringify(golden.task_list),
        });
      }
      return;
    }
    await route.fulfill({
      status: 404,
      contentType: 'application/json',
      body: JSON.stringify({ error: 'not_found' }),
    });
  });

  await page.goto(`/?live=1&project=${golden.project_id}`);
  await connect(page);
  await page.getByTestId('live-reauth-secret-input').fill(secret);
  await page.getByTestId('live-reauth-button').click();
  await expect(page.getByTestId('live-reauth-state')).toHaveAttribute('data-reauth', 'fresh');

  // Empty, over-long and control-character goals are blocked client-side
  // before any request.
  await page.getByTestId('live-task-id-input').fill('task-gamma');
  await page.getByTestId('live-submit-review').click();
  await expect(page.getByTestId('live-write-error')).toContainText('Enter a goal');
  await page.getByTestId('live-goal-input').fill('   ');
  await page.getByTestId('live-submit-review').click();
  await expect(page.getByTestId('live-write-error')).toContainText('Enter a goal');
  await page.getByTestId('live-goal-input').fill('x'.repeat(513));
  await page.getByTestId('live-submit-review').click();
  await expect(page.getByTestId('live-write-error')).toContainText('Goal must be 1-512 characters');
  await page.getByTestId('live-goal-input').fill('tab\tgoal');
  await page.getByTestId('live-submit-review').click();
  await expect(page.getByTestId('live-write-error')).toContainText(
    'Goal must not contain control characters',
  );
  await page.getByTestId('live-goal-input').fill('line\u2028separator');
  await page.getByTestId('live-submit-review').click();
  await expect(page.getByTestId('live-write-error')).toContainText(
    'Goal must not contain control characters',
  );
  expect(submitCalls).toBe(0);
  await page.getByTestId('live-goal-input').fill('inspect the failing report');
  await page.getByTestId('live-submit-review').click();
  await page.getByTestId('live-submit-confirm').click();
  await expect(page.getByTestId('live-write-error')).toContainText(
    'Fresh reauthentication required',
  );
  await expect(page.getByTestId('live-reauth-state')).toHaveAttribute('data-reauth', 'none');
  await expect(page.getByTestId('live-task-id-input')).toHaveValue('task-gamma');
  await expect(page.getByTestId('live-goal-input')).toHaveValue('inspect the failing report');
  await expect(page.getByTestId('live-submit-confirm-panel')).toHaveCount(0);
  expect(submitCalls).toBe(1);
  await page.waitForTimeout(600);
  expect(submitCalls).toBe(1);
  expect(await page.content()).not.toContain(secret);
  expect(await page.evaluate(() => JSON.stringify(localStorage))).not.toContain(secret);

  await page.getByTestId('live-reauth-secret-input').fill(secret);
  await page.getByTestId('live-reauth-button').click();
  await expect(page.getByTestId('live-reauth-state')).toHaveAttribute('data-reauth', 'fresh');
  await page.getByTestId('live-submit-review').click();
  await page.getByTestId('live-submit-confirm').click();
  await expect(page.getByTestId('live-write-error')).toContainText('Task already exists');
  await expect(page.getByTestId('live-reauth-state')).toHaveAttribute('data-reauth', 'fresh');
  expect(submitCalls).toBe(2);
  await expect(page.getByTestId('live-task-task-gamma')).toHaveCount(0);
  await expect(page.getByTestId('live-task-task-alpha')).toContainText('Running');
  await expect(page.getByTestId('live-task-task-beta')).toContainText('Queued');

  // Keyboard submission: Enter on the review and confirm controls only sends
  // after the explicit confirmation step.
  await page.getByTestId('live-submit-review').focus();
  await page.keyboard.press('Enter');
  await expect(page.getByTestId('live-submit-confirm-panel')).toBeVisible();
  await page.getByTestId('live-submit-confirm').focus();
  await page.keyboard.press('Enter');
  await expect(page.getByTestId('live-write-error')).toContainText('Request body rejected');
  expect(submitCalls).toBe(3);

  const metrics = await page.evaluate(() => ({
    horizontalOverflow: document.documentElement.scrollWidth - document.documentElement.clientWidth,
    verticalOverflow: document.documentElement.scrollHeight - document.documentElement.clientHeight,
  }));
  expect(metrics.horizontalOverflow).toBeLessThanOrEqual(1);
  expect(metrics.verticalOverflow).toBeLessThanOrEqual(1);
  const axe = await new AxeBuilder({ page })
    .withTags(['wcag2a', 'wcag2aa', 'wcag21a', 'wcag21aa', 'wcag22aa'])
    .analyze();
  expect(axe.violations).toEqual([]);

  await page.setViewportSize({ width: 640, height: 450 });
  const zoomMetrics = await page.evaluate(() => ({
    horizontalOverflow: document.documentElement.scrollWidth - document.documentElement.clientWidth,
  }));
  expect(zoomMetrics.horizontalOverflow).toBeLessThanOrEqual(1);
  const zoomAxe = await new AxeBuilder({ page })
    .withTags(['wcag2a', 'wcag2aa', 'wcag21a', 'wcag21aa', 'wcag22aa'])
    .analyze();
  expect(zoomAxe.violations).toEqual([]);
});
