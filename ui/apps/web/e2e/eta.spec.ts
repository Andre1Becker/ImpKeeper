import { expect, test } from 'playwright/test';
import AxeBuilder from '@axe-core/playwright';
import { clickSetting } from './settings';

const BASE_URL = 'http://127.0.0.1:4173';
const HIDDEN_MARKER = 'hidden-reasoning-marker-must-not-render';

// All ETA clock times in this spec are computed independently of the
// implementation from the fixture epoch values (UTC+05:30 has no hour offset).
test.use({ timezoneId: 'Asia/Kolkata', locale: 'en-GB' });

let externalRequests: string[] = [];
let pageErrors: string[] = [];
let consoleErrors: string[] = [];

test.beforeEach(async ({ page }) => {
  externalRequests = [];
  pageErrors = [];
  consoleErrors = [];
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
  await page.goto('/');
  await expect(page.getByTestId('shell-root')).toBeVisible();
});

test.afterEach(() => {
  expect(externalRequests, 'external network requests').toEqual([]);
  expect(pageErrors, 'page errors').toEqual([]);
  expect(consoleErrors, 'console errors').toEqual([]);
});

async function settle(page: import('playwright/test').Page): Promise<void> {
  await page.evaluate(async () => {
    const animations = document.getAnimations?.() ?? [];
    await Promise.all(
      animations.map((animation) =>
        Promise.race([
          animation.finished.catch(() => undefined),
          new Promise<void>((resolve) => {
            setTimeout(resolve, 500);
          }),
        ]),
      ),
    );
    await new Promise<void>((resolve) => {
      requestAnimationFrame(() => {
        requestAnimationFrame(() => resolve());
      });
    });
  });
}

async function tabToTestId(page: import('playwright/test').Page, testid: string): Promise<boolean> {
  for (let index = 0; index < 250; index += 1) {
    await page.keyboard.press('Tab');
    const found = await page.evaluate(
      (id) => document.activeElement?.getAttribute('data-testid') === id,
      testid,
    );
    if (found) {
      return true;
    }
  }
  return false;
}

const EXPECTED_LINES: Record<string, string> = {
  'task-eta-deadline': 'ETA ca. 06:10 · Under 4 hours',
  'task-eta-unknown': 'ETA unknown',
  'task-eta-quota': 'No ETA while waiting for quota',
  'task-eta-resumed': 'ETA ca. 06:20 · Under 4 hours',
  'task-eta-paused': 'No ETA while paused',
};

test('ETA values render identically across list, board, timeline and inspector in local time', async ({
  page,
}) => {
  test.setTimeout(90_000);
  await page.getByTestId('scenario-eta').click();
  const containers = {
    list: 'list-task',
    board: 'board-task',
    timeline: 'timeline-task',
  } as const;
  for (const view of ['list', 'board', 'timeline'] as const) {
    await page.getByTestId(`view-${view}`).click();
    await expect(page.getByTestId(`task-view-${view}`)).toBeVisible();
    for (const [taskId, expected] of Object.entries(EXPECTED_LINES)) {
      const row = page.getByTestId(`${containers[view]}-${taskId}`);
      await expect(row.getByTestId(`eta-${taskId}`), `${view} ${taskId}`).toContainText(expected);
    }
  }

  // Keyboard-only: Tab to a list row, activate it and read the inspector detail.
  await page.getByTestId('view-list').click();
  expect(await tabToTestId(page, 'list-task-task-eta-resumed')).toBe(true);
  await page.keyboard.press('Enter');
  await expect(page.getByTestId('task-task-eta-resumed')).toHaveAttribute('aria-current', 'true');
  await expect(page.getByTestId('eta-primary')).toHaveText('ca. 06:20');

  await page.getByTestId('list-task-task-eta-deadline').click();
  await expect(page.getByTestId('eta-detail')).toHaveAttribute('data-eta', 'estimate');
  await expect(page.getByTestId('eta-primary')).toHaveText('ca. 06:10');
  await expect(page.getByTestId('eta-source')).toHaveText('Deadline');
  await expect(page.getByTestId('eta-stage')).toHaveText('Under 4 hours');
  await expect(page.getByTestId('eta-window')).toHaveText(
    'Latest bound 06:08 · no lower bound recorded',
  );
  // Chromium reports the canonical alias of the IANA zone (Asia/Calcutta).
  await expect(page.getByTestId('eta-zone')).toHaveText(/^Asia\/(Kolkata|Calcutta)$/);
  // The grid minute is a multiple of five, in local time.
  const primary = (await page.getByTestId('eta-primary').textContent()) ?? '';
  expect(primary).toMatch(/^ca\. \d{2}:\d{2}$/);
  expect(Number(primary.slice(-2)) % 5).toBe(0);

  // Switching views, presets and scenario keeps the selection and the same value.
  for (const preset of ['focus', 'control-center', 'workbench'] as const) {
    await page.getByTestId(`layout-preset-${preset}`).click();
    await expect(page.getByTestId('eta-primary')).toHaveText('ca. 06:10');
  }
  await page.getByTestId('view-board').click();
  await expect(page.getByTestId('eta-primary')).toHaveText('ca. 06:10');

  // The search filter applies to the same rows without changing the values.
  await page.getByTestId('search-input').fill('Rebuild');
  await expect(page.getByTestId('board-task-task-eta-resumed')).toContainText('ca. 06:20');
  await expect(page.getByTestId('board-task-task-eta-deadline')).toHaveCount(0);
  await page.getByTestId('search-input').fill('');

  expect(await page.evaluate(() => document.body.innerText)).not.toContain(HIDDEN_MARKER);
  expect(await page.content()).not.toContain(HIDDEN_MARKER);
});

test('ETA shows unknown and the wait or pause reason instead of a value with a separate quota reset', async ({
  page,
}) => {
  await page.getByTestId('scenario-eta').click();
  await page.getByTestId('view-list').click();

  await page.getByTestId('list-task-task-eta-unknown').click();
  await expect(page.getByTestId('eta-detail')).toHaveAttribute('data-eta', 'unknown');
  await expect(page.getByTestId('eta-primary')).toHaveText('ETA unknown');
  const unknownLine = (await page.getByTestId('eta-task-eta-unknown').textContent()) ?? '';
  expect(unknownLine).not.toMatch(/\b0\b|--|n\/a|ca\./i);
  await expect(page.getByTestId('eta-relative')).toHaveCount(0);

  await page.getByTestId('list-task-task-eta-quota').click();
  await expect(page.getByTestId('eta-detail')).toHaveAttribute('data-eta', 'suppressed');
  await expect(page.getByTestId('eta-primary')).toHaveText('No ETA while waiting for quota');
  await expect(page.getByTestId('eta-detail')).toContainText('Wait reason: Quota');
  await expect(page.getByTestId('eta-quota-reset')).toContainText('Known reset at 07:06');
  await expect(page.getByTestId('eta-reset-task-eta-quota')).toHaveText('Known reset at 07:06');
  await expect(page.getByTestId('eta-task-eta-quota')).not.toContainText('ca.');
  await expect(page.getByTestId('eta-relative')).toHaveCount(0);

  await page.getByTestId('list-task-task-eta-paused').click();
  await expect(page.getByTestId('eta-primary')).toHaveText('No ETA while paused');
  await expect(page.getByTestId('eta-quota-reset')).toHaveCount(0);
  await expect(page.getByTestId('eta-relative')).toHaveCount(0);

  // Existing scenarios without ETA events stay unknown or show their reason, never zero.
  await page.getByTestId('scenario-goal').click();
  await page.getByTestId('view-list').click();
  await expect(page.getByTestId('eta-task-goal-verify')).toContainText('No ETA while blocked');
  await expect(page.getByTestId('eta-task-goal-build')).toContainText('No ETA: task is completed');
  await page.getByTestId('scenario-eta').click();

  // A task resumed after a pause shows the newly computed value, not the earlier one.
  await page.getByTestId('list-task-task-eta-resumed').click();
  await expect(page.getByTestId('eta-primary')).toHaveText('ca. 06:20');
  await expect(page.getByTestId('eta-detail')).not.toContainText('06:00');
});

test('ETA relative time counts down on the client clock without requests and the agent hint stays inspector-only', async ({
  page,
}) => {
  test.setTimeout(90_000);
  await page.clock.install();
  await page.reload();
  await expect(page.getByTestId('shell-root')).toBeVisible();
  await page.getByTestId('scenario-eta').click();
  await page.getByTestId('view-list').click();
  await page.getByTestId('list-task-task-eta-deadline').click();

  await expect(page.getByTestId('eta-relative')).toHaveText('about 51 min left');
  const primaryBefore = await page.getByTestId('eta-primary').textContent();
  const listBefore = await page.getByTestId('eta-task-eta-deadline').textContent();

  const requestsDuringCountdown: string[] = [];
  page.on('request', (request) => requestsDuringCountdown.push(request.url()));
  await page.clock.runFor(5 * 60 * 1000);
  await expect(page.getByTestId('eta-relative')).toHaveText('about 46 min left');
  await expect(page.getByTestId('eta-primary')).toHaveText(primaryBefore ?? '');
  await expect(page.getByTestId('eta-task-eta-deadline')).toHaveText(listBefore ?? '');
  await page.clock.runFor(60 * 60 * 1000);
  await expect(page.getByTestId('eta-relative')).toHaveText(
    'Estimated time reached; waiting for the next recorded update',
  );
  await expect(page.getByTestId('eta-primary')).toHaveText('ca. 06:10');
  expect(requestsDuringCountdown, 'requests during the client-side countdown').toEqual([]);
  // The countdown is not a live region, so it never interrupts assistive technology.
  await expect(page.getByTestId('eta-relative')).not.toHaveAttribute('aria-live', /.+/);
  expect(await page.locator('[aria-live] [data-testid="eta-relative"]').count()).toBe(0);

  const hint = page.getByTestId('eta-agent-hint');
  await expect(hint).toContainText('Agent estimate (advisory): about 25 min when recorded');
  await expect(hint).toContainText('fixture-model:1');
  await expect(hint).toContainText('attempt 1');
  await expect(hint).toContainText('does not replace the value above');
  for (const view of ['list', 'board', 'timeline'] as const) {
    await page.getByTestId(`view-${view}`).click();
    const surface = (await page.getByTestId(`task-view-${view}`).textContent()) ?? '';
    expect(surface, `${view} agent estimate`).not.toContain('Agent estimate');
    expect(surface, `${view} agent model`).not.toContain('fixture-model');
  }
  await page.getByTestId('view-conversation').click();
  await expect(page.getByTestId('status-bar')).not.toContainText('fixture-model');
});

test('ETA has no percent bar, tilde, status-bar field, speech bubble or authority control', async ({
  page,
}) => {
  await page.getByTestId('scenario-eta').click();
  for (const view of ['list', 'board', 'timeline'] as const) {
    await page.getByTestId(`view-${view}`).click();
    await page.getByTestId('task-task-eta-deadline').click();
    expect(
      await page.locator('progress, meter, [role="progressbar"]').count(),
      `${view} progress elements`,
    ).toBe(0);
    const etaTexts = await page
      .locator('[data-eta]')
      .evaluateAll((nodes) => nodes.map((node) => node.textContent ?? ''));
    expect(etaTexts.length, `${view} sampled ETA elements`).toBeGreaterThan(0);
    for (const text of etaTexts) {
      expect(text).not.toMatch(/[~≈%]/);
    }
    await expect(page.getByTestId('status-bar').locator('[data-eta]')).toHaveCount(0);
    expect(await page.getByTestId('status-bar').innerText()).not.toMatch(/ETA|ca\./);
    await expect(page.getByTestId('eta-detail').getByRole('button')).toHaveCount(0);
    expect(await page.locator('[data-testid*="bubble" i], .sb-bubble').count()).toBe(0);
    await expect(
      page.getByRole('button', {
        name: /^(approve|deny|pause|stop|cancel|steer|retry|reorder|reassign|extend|set deadline)/i,
      }),
    ).toHaveCount(0);
  }
  // The grouped activity names the event but never carries the value.
  await page.getByTestId('view-conversation').click();
  const activity = (await page.getByRole('region', { name: 'Grouped activity' }).innerText()) ?? '';
  expect(activity).toContain('ETA updated');
  expect(activity).not.toMatch(/ca\.|06:\d\d|about \d+ min/);
});

test('ETA clock times follow the browser time zone on the same recorded values', async ({
  browser,
}) => {
  const expectations = [
    {
      timezoneId: 'UTC',
      primary: 'ca. 10 Jan 00:40',
      reset: 'Known reset at 10 Jan 01:36',
      zone: 'UTC',
    },
    {
      timezoneId: 'Asia/Kolkata',
      primary: 'ca. 06:10',
      reset: 'Known reset at 07:06',
      zone: /^Asia\/(Kolkata|Calcutta)$/,
    },
    {
      timezoneId: 'America/New_York',
      primary: 'ca. 19:40',
      reset: 'Known reset at 20:36',
      zone: 'America/New_York',
    },
  ];
  for (const expectation of expectations) {
    const context = await browser.newContext({
      timezoneId: expectation.timezoneId,
      locale: 'en-GB',
    });
    try {
      const page = await context.newPage();
      await page.goto(`${BASE_URL}/`);
      await page.getByTestId('scenario-eta').click();
      await page.getByTestId('view-list').click();
      await page.getByTestId('list-task-task-eta-deadline').click();
      await expect(page.getByTestId('eta-primary')).toHaveText(expectation.primary);
      await expect(page.getByTestId('eta-zone')).toHaveText(expectation.zone);
      await page.getByTestId('list-task-task-eta-quota').click();
      await expect(page.getByTestId('eta-reset-task-eta-quota')).toHaveText(expectation.reset);
    } finally {
      await context.close();
    }
  }
});

test('ETA keeps one clock time, reason or unknown across keyboard navigation and replay resync', async ({
  page,
}) => {
  test.setTimeout(90_000);
  await page.getByTestId('scenario-eta').click();
  await page.getByTestId('view-list').click();

  // Keyboard-only: Tab to the resumed task row and read both the line and inspector.
  expect(await tabToTestId(page, 'list-task-task-eta-resumed')).toBe(true);
  await page.keyboard.press('Enter');
  await expect(page.getByTestId('task-detail')).toContainText('Rebuild search index');
  await expect(page.getByTestId('eta-primary')).toHaveText('ca. 06:20');
  await expect(page.getByTestId('eta-detail')).not.toContainText('06:00');

  // The resumed task's earlier paused value must never reappear as the primary value.
  await page.getByTestId('list-task-task-eta-paused').click();
  await expect(page.getByTestId('eta-primary')).toHaveText('No ETA while paused');
  await expect(page.getByTestId('eta-resume-note')).toContainText(
    'The estimate is computed anew after resume.',
  );
  await expect(page.getByTestId('eta-quota-reset')).toHaveCount(0);

  // A replay-probe resync of the selected task suppresses the inspector value
  // while the recorded scenario stream (and its list lines) stays intact.
  await page.getByTestId('list-task-task-eta-deadline').click();
  await expect(page.getByTestId('eta-primary')).toHaveText('ca. 06:10');
  await page.getByTestId('replay-probe-tampered').click();
  await expect(page.getByTestId('resync-banner')).toHaveAttribute(
    'data-resync-reason',
    'interface_cursor_tampered',
  );
  await expect(page.getByTestId('eta-detail')).toHaveAttribute('data-eta', 'resync');
  await expect(page.getByTestId('eta-primary')).toHaveCount(0);
  await expect(page.getByTestId('eta-relative')).toHaveCount(0);
  await expect(page.getByTestId('eta-agent-hint')).toHaveCount(0);
  await expect(page.getByTestId('eta-task-eta-deadline')).toContainText('ca. 06:10');
  await page.getByTestId('replay-probe-saved').click();
  await expect(page.getByTestId('eta-detail')).toHaveAttribute('data-eta', 'estimate');
  await expect(page.getByTestId('eta-primary')).toHaveText('ca. 06:10');
});

test('ETA surfaces pass automated accessibility in every palette and appearance', async ({
  page,
}) => {
  test.setTimeout(300_000);
  await page.getByTestId('scenario-eta').click();
  for (const family of ['relay', 'ion', 'pulsar', 'phosphor'] as const) {
    for (const appearance of ['dark', 'light'] as const) {
      await clickSetting(page, `family-${family}`);
      await clickSetting(page, `appearance-${appearance}`);
      await expect(page.getByTestId('shell-root')).toHaveAttribute('data-family', family);
      await expect(page.getByTestId('shell-root')).toHaveAttribute('data-resolved', appearance);
      for (const view of ['list', 'board', 'timeline'] as const) {
        await page.getByTestId(`view-${view}`).click();
        await page.getByTestId('task-task-eta-deadline').click();
        await expect(page.getByTestId('eta-detail')).toHaveAttribute('data-eta', 'estimate');
        await settle(page);
        const axe = await new AxeBuilder({ page })
          .withTags(['wcag2a', 'wcag2aa', 'wcag21a', 'wcag21aa', 'wcag22aa'])
          .analyze();
        expect(axe.violations, `${family}/${appearance} ${view} estimate`).toEqual([]);
      }
      for (const taskId of ['task-eta-quota', 'task-eta-unknown'] as const) {
        await page.getByTestId(`task-${taskId}`).click();
        await settle(page);
        const axe = await new AxeBuilder({ page })
          .withTags(['wcag2a', 'wcag2aa', 'wcag21a', 'wcag21aa', 'wcag22aa'])
          .analyze();
        expect(axe.violations, `${family}/${appearance} ${taskId}`).toEqual([]);
      }
    }
  }
});
