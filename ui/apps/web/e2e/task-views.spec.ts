import { expect, test } from 'playwright/test';
import AxeBuilder from '@axe-core/playwright';
import { clickSetting } from './settings';

const BASE_URL = 'http://127.0.0.1:4173';
const HIDDEN_MARKER = 'hidden-reasoning-marker-must-not-render';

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

async function tabToTestId(page: import('playwright/test').Page, testid: string): Promise<boolean> {
  for (let index = 0; index < 200; index += 1) {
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

test('shared task views render the same tasks across list, board, timeline and inspector', async ({
  page,
}) => {
  test.setTimeout(90_000);
  await expect(page.getByTestId('view-conversation')).toHaveAttribute('aria-pressed', 'true');
  await expect(page.getByTestId('thread')).toBeVisible();

  await page.getByTestId('scenario-goal').click();
  await page.getByTestId('view-list').click();
  await expect(page.getByTestId('view-list')).toHaveAttribute('aria-pressed', 'true');
  const list = page.getByTestId('task-view-list');
  await expect(list).toContainText('Tasks (2)');
  await expect(page.getByTestId('list-task-task-goal-build')).toContainText(
    'Prepare patch snapshot',
  );
  await expect(page.getByTestId('list-task-task-goal-verify')).toContainText(
    'Independent verification',
  );
  await expect(page.getByTestId('list-task-task-goal-verify')).toContainText(
    'Blocked by task-goal-build',
  );
  await expect(page.getByTestId('list-task-task-goal-verify')).toContainText(
    'Wait reason: Dependency',
  );
  await expect(page.getByTestId('thread')).toHaveCount(0);

  expect(await tabToTestId(page, 'list-task-task-goal-verify')).toBe(true);
  await page.keyboard.press('Enter');
  await expect(page.getByTestId('task-detail')).toContainText('Independent verification');
  await expect(page.getByTestId('task-task-goal-verify')).toHaveAttribute('aria-current', 'true');

  await page.getByTestId('view-board').click();
  await expect(page.getByTestId('task-view-board')).toBeVisible();
  await expect(page.getByTestId('board-col-finished')).toContainText('Prepare patch snapshot');
  await expect(page.getByTestId('board-col-blocked')).toContainText('Independent verification');
  await expect(page.getByTestId('board-col-blocked')).toContainText('Wait reason: Dependency');
  await expect(page.getByTestId('board-col-blocked')).toContainText('Blocked by task-goal-build');
  await expect(page.getByTestId('board-col-unknown')).toBeVisible();
  await page.getByTestId('board-task-task-goal-verify').click();
  await expect(page.getByTestId('task-detail')).toContainText('Independent verification');
  await expect(page.getByTestId('task-dependencies')).toContainText('task-goal-build');
  await expect(page.getByTestId('task-detail').locator('.sb-dep-state')).toContainText('Blocked');
  await expect(page.getByTestId('task-task-goal-verify')).toHaveAttribute('aria-current', 'true');

  await page.getByTestId('view-timeline').click();
  const timeline = page.getByTestId('task-view-timeline');
  await expect(timeline).toContainText('seq 9–12');
  await expect(timeline).toContainText('seq 13–14');
  await expect(timeline).toContainText('Latest recorded activity');
  await expect(timeline).toContainText('Wait reason: Dependency');
  await expect(timeline).toContainText('Blocked by task-goal-build');
  const timelineOrder = await timeline
    .locator('[data-testid^="timeline-task-"]')
    .evaluateAll((nodes) => nodes.map((node) => node.getAttribute('data-testid')));
  expect(timelineOrder).toEqual([
    'timeline-task-task-goal-build',
    'timeline-task-task-goal-verify',
  ]);
  await page.getByTestId('timeline-task-task-goal-verify').focus();
  await page.keyboard.press('Enter');
  await expect(page.getByTestId('task-detail')).toContainText('Independent verification');

  await page.getByTestId('view-board').focus();
  await page.keyboard.press('Enter');
  await expect(page.getByTestId('view-board')).toHaveAttribute('aria-pressed', 'true');

  for (const preset of ['focus', 'control-center', 'workbench'] as const) {
    await page.getByTestId(`layout-preset-${preset}`).click();
    await expect(page.getByTestId('view-board')).toHaveAttribute('aria-pressed', 'true');
    await expect(page.getByTestId('task-view-board')).toBeVisible();
    await expect(page.getByTestId('task-detail')).toContainText('Independent verification');
    await expect(page.getByTestId('scenario-goal')).toHaveAttribute('aria-current', 'true');
  }

  await page.getByTestId('scenario-coding').click();
  await expect(page.getByTestId('view-board')).toHaveAttribute('aria-pressed', 'true');
  await page.getByTestId('view-list').click();
  await page.getByTestId('search-input').fill('Shorten');
  await expect(page.getByTestId('task-view-list')).toContainText('Tasks (1)');
  await page.getByTestId('search-input').fill('no-such-task');
  await expect(page.getByTestId('task-view-list')).toContainText('No matching tasks.');
  await page.getByTestId('search-input').fill('');

  await expect(
    page.getByRole('button', {
      name: /^(approve|deny|pause|stop|cancel|steer|retry|reorder|reassign)/i,
    }),
  ).toHaveCount(0);
  expect(await page.evaluate(() => document.body.innerText)).not.toContain(HIDDEN_MARKER);
  expect(await page.content()).not.toContain(HIDDEN_MARKER);

  await page.getByText('Reset scenario').click();
  await expect(page.getByTestId('view-conversation')).toHaveAttribute('aria-pressed', 'true');
  await expect(page.getByTestId('thread')).toBeVisible();
});

test('shared task views pass automated accessibility in every palette and appearance', async ({
  page,
}) => {
  test.setTimeout(300_000);
  await page.getByTestId('scenario-goal').click();
  for (const family of ['relay', 'ion', 'pulsar', 'phosphor'] as const) {
    for (const appearance of ['dark', 'light'] as const) {
      await clickSetting(page, `family-${family}`);
      await clickSetting(page, `appearance-${appearance}`);
      await expect(page.getByTestId('shell-root')).toHaveAttribute('data-family', family);
      await expect(page.getByTestId('shell-root')).toHaveAttribute('data-resolved', appearance);
      for (const view of ['list', 'board', 'timeline'] as const) {
        await page.getByTestId(`view-${view}`).click();
        await settle(page);
        await expect(page.getByTestId(`view-${view}`)).toHaveAttribute('aria-pressed', 'true');
        const axe = await new AxeBuilder({ page })
          .withTags(['wcag2a', 'wcag2aa', 'wcag21a', 'wcag21aa', 'wcag22aa'])
          .analyze();
        expect(axe.violations, `${family}/${appearance} ${view} view`).toEqual([]);
      }
    }
  }
});
