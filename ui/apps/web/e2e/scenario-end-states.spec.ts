import { expect, test } from 'playwright/test';
import AxeBuilder from '@axe-core/playwright';
import { clickSetting } from './settings';

const BASE_URL = 'http://127.0.0.1:4173';
const ANSWER =
  'The fixture configuration sets a 60-second cache lifetime in src/config.js. This answer is recorded fixture text, not a live model response.';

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

test('scenario end states stream the recorded answer and show grouped activity', async ({
  page,
}) => {
  test.setTimeout(120_000);
  const root = page.getByTestId('shell-root');
  await expect(root).toHaveAttribute('data-scenario-sim', 'question-ready');
  await expect(page.getByTestId('simulated-answer')).toContainText('No simulated answer yet.');

  const storedBefore = await page.evaluate(
    () => localStorage.getItem('impkeeper.shell.layout.v1') ?? '',
  );
  await page.getByTestId('ask-sample-question').click();
  await expect(root).toHaveAttribute('data-scenario-sim', 'question-streaming');
  await expect(page.getByTestId('ask-sample-question')).toBeDisabled();
  await expect(page.getByTestId('simulation-status')).toHaveText('Answer started (simulation)');
  await expect(page.getByTestId('simulated-answer')).toHaveAttribute(
    'data-stream-state',
    'streaming',
  );

  // The stream reveals three recorded chunks and finishes answering.
  await expect(page.getByTestId('answer-chunk-2')).toBeVisible({ timeout: 5000 });
  await expect(root).toHaveAttribute('data-scenario-sim', 'question-answered');
  await expect(page.getByTestId('simulation-status')).toHaveText('Answer complete (simulation)');
  const chunks = await page.locator('[data-testid^="answer-chunk-"]').allTextContents();
  expect(chunks).toHaveLength(3);
  expect(chunks.join(' ')).toBe(ANSWER);
  await expect(page.getByTestId('ask-sample-question')).toHaveText('Replay answer');
  await expect(page.getByTestId('ask-sample-question')).toBeEnabled();

  // Grouped activity and the active project stay in place.
  await expect(page.getByRole('region', { name: 'Grouped activity' })).toBeVisible();
  await expect(page.getByTestId('project-nav')).toContainText('Tidepool');
  await expect(page.getByTestId('status-bar')).toContainText('Tidepool');
  expect(await page.evaluate(() => localStorage.getItem('impkeeper.shell.layout.v1') ?? '')).toBe(
    storedBefore,
  );

  // Keyboard activation and reduced motion reveal the answer instantly.
  await clickSetting(page, 'reduce-motion-sim');
  await expect(root).toHaveAttribute('data-reduce-motion', 'true');
  expect(await tabToTestId(page, 'ask-sample-question')).toBe(true);
  const outline = await page.evaluate(() => {
    const style = getComputedStyle(document.activeElement!);
    return { style: style.outlineStyle, width: Number.parseFloat(style.outlineWidth) };
  });
  expect(outline.style).toBe('solid');
  expect(outline.width).toBeGreaterThanOrEqual(2);
  await page.keyboard.press('Enter');
  await expect(root).toHaveAttribute('data-scenario-sim', 'question-answered');
  await expect(page.getByTestId('answer-chunk-2')).toBeVisible();
  await expect(page.getByTestId('simulation-status')).toHaveText('Answer complete (simulation)');
  await clickSetting(page, 'reduce-motion-sim');
  await expect(root).toHaveAttribute('data-reduce-motion', 'false');
});

test('scenario end states keep the request pending and advance only on simulated approval', async ({
  page,
}) => {
  test.setTimeout(240_000);
  const root = page.getByTestId('shell-root');
  await page.getByTestId('scenario-coding').click();
  await expect(root).toHaveAttribute('data-scenario-sim', 'coding-pending');
  const pendingBefore = await page.getByTestId('pending-approval').textContent();
  const filesBefore = await page.getByTestId('changed-files').textContent();

  // Keyboard-only: reach the review control, open the dialog, switch diffs.
  expect(await tabToTestId(page, 'review-request-open')).toBe(true);
  await page.keyboard.press('Enter');
  const dialog = page.getByTestId('approval-review-dialog');
  await expect(dialog).toBeVisible();
  await expect(dialog).toHaveAttribute('role', 'dialog');
  await expect(dialog).toHaveAttribute('aria-modal', 'true');
  await expect(page.getByTestId('review-diff')).toHaveAttribute('data-file', 'src/config.js');
  await expect(page.getByTestId('review-removed')).toHaveText('- export const TTL = 60;');
  await expect(page.getByTestId('review-added')).toHaveText('+ export const TTL = 30;');
  // Keyboard switches the recorded diff: Tab moves into the dialog controls.
  await page.keyboard.press('Tab');
  await expect(page.getByTestId('review-file-0')).toBeFocused();
  await page.keyboard.press('Tab');
  await expect(page.getByTestId('review-file-1')).toBeFocused();
  await page.keyboard.press('Enter');
  await expect(page.getByTestId('review-diff')).toHaveAttribute('data-file', 'test/cache.js');
  await expect(page.getByTestId('review-removed')).toHaveText('- expect(TTL).toBe(60);');
  await expect(page.getByTestId('review-added')).toHaveText('+ expect(TTL).toBe(30);');
  // Pointer switches it back.
  await page.getByTestId('review-file-0').click();
  await expect(page.getByTestId('review-diff')).toHaveAttribute('data-file', 'src/config.js');

  // Esc closes the dialog without deciding and restores focus.
  await page.keyboard.press('Escape');
  await expect(dialog).toHaveCount(0);
  await expect(root).toHaveAttribute('data-scenario-sim', 'coding-pending');
  expect(await page.getByTestId('pending-approval').textContent()).toBe(pendingBefore);
  expect(await page.evaluate(() => document.activeElement?.getAttribute('data-testid'))).toBe(
    'review-request-open',
  );

  // Dismiss leaves the request pending.
  await page.keyboard.press('Enter');
  await expect(dialog).toBeVisible();
  await page.getByTestId('review-dismiss').click();
  await expect(dialog).toHaveCount(0);
  await expect(root).toHaveAttribute('data-scenario-sim', 'coding-pending');
  expect(await page.getByTestId('pending-approval').textContent()).toBe(pendingBefore);

  // Denial marks the request denied and keeps both files unchanged.
  await page.getByTestId('review-request-open').click();
  await page.getByTestId('review-deny').click();
  await expect(root).toHaveAttribute('data-scenario-sim', 'coding-denied');
  await expect(page.getByTestId('coding-simulation-state')).toHaveText(
    'Request denied. Both files are unchanged.',
  );
  expect(await page.getByTestId('changed-files').textContent()).toBe(filesBefore);
  await expect(page.getByTestId('review-request-open')).toHaveCount(0);

  // Separate runs: reset restores pending, and only approval advances the edit.
  await page.getByRole('button', { name: /Reset scenario/ }).click();
  await page.getByTestId('scenario-coding').click();
  await expect(root).toHaveAttribute('data-scenario-sim', 'coding-pending');
  await page.getByTestId('review-request-open').click();
  await page.getByTestId('review-approve').click();
  await expect(root).toHaveAttribute('data-scenario-sim', 'coding-approved');
  await expect(page.getByTestId('coding-simulation-state')).toHaveText(
    'Approved once. Both changes applied in the simulation.',
  );
  await expect(page.getByTestId('simulation-status')).toHaveText(
    'Simulated edit applied: no files written',
  );
  expect(
    await page.evaluate(() => localStorage.getItem('impkeeper.shell.layout.v1') ?? ''),
  ).not.toContain('approved');

  // 200 % zoom keeps the review dialog usable without overflow.
  await page.getByRole('button', { name: /Reset scenario/ }).click();
  await page.getByTestId('scenario-coding').click();
  await page.setViewportSize({ width: 640, height: 450 });
  await page.reload();
  await page.getByTestId('scenario-coding').click();
  await page.getByTestId('review-request-open').click();
  await expect(page.getByTestId('approval-review-dialog')).toBeVisible();
  const zoomMetrics = await page.evaluate(() => ({
    horizontalOverflow: document.documentElement.scrollWidth - document.documentElement.clientWidth,
  }));
  expect(zoomMetrics.horizontalOverflow).toBeLessThanOrEqual(1);
  const zoomAxe = await new AxeBuilder({ page })
    .withTags(['wcag2a', 'wcag2aa', 'wcag21a', 'wcag21aa', 'wcag22aa'])
    .analyze();
  expect(zoomAxe.violations, 'review dialog axe at 200 percent zoom').toEqual([]);

  // Per-theme automated accessibility with the review dialog open. The
  // backdrop covers the topbar, so each theme switch closes the dialog first.
  await page.setViewportSize({ width: 1280, height: 800 });
  for (const family of ['relay', 'ion', 'pulsar', 'phosphor'] as const) {
    for (const appearance of ['dark', 'light'] as const) {
      await page.getByTestId('review-dismiss').click();
      await clickSetting(page, `family-${family}`);
      await clickSetting(page, `appearance-${appearance}`);
      await expect(root).toHaveAttribute('data-family', family);
      await expect(root).toHaveAttribute('data-resolved', appearance);
      await page.waitForTimeout(300);
      await page.getByTestId('review-request-open').click();
      await expect(page.getByTestId('approval-review-dialog')).toBeVisible();
      const axe = await new AxeBuilder({ page })
        .withTags(['wcag2a', 'wcag2aa', 'wcag21a', 'wcag21aa', 'wcag22aa'])
        .analyze();
      expect(axe.violations, `${family}/${appearance} review dialog`).toEqual([]);
    }
  }
});

test('scenario end states keep the goal blocked until the prerequisite and pass accessibility', async ({
  page,
}) => {
  test.setTimeout(240_000);
  const root = page.getByTestId('shell-root');
  await page.getByTestId('scenario-goal').click();
  await expect(root).toHaveAttribute('data-scenario-sim', 'goal-blocked');
  await expect(page.getByTestId('goal-gate')).toHaveText('Blocked by prerequisite');
  await expect(page.getByTestId('goal-gate')).toHaveAttribute('data-gate-state', 'blocked');
  const dependency = page.getByTestId('goal-gate-task-goal-build-task-goal-verify');
  await expect(dependency).toContainText('Blocked by prerequisite');
  await expect(page.getByTestId('complete-prerequisite')).toBeEnabled();
  await expect(page.getByTestId('run-verification')).toBeDisabled();

  // Keyboard activation satisfies the prerequisite and enables verification.
  expect(await tabToTestId(page, 'complete-prerequisite')).toBe(true);
  await page.keyboard.press('Enter');
  await expect(root).toHaveAttribute('data-scenario-sim', 'goal-ready-to-verify');
  await expect(page.getByTestId('goal-gate')).toHaveText('Ready to verify');
  await expect(dependency).toContainText('Satisfied (simulation)');
  await expect(page.getByTestId('complete-prerequisite')).toBeDisabled();
  await expect(page.getByTestId('run-verification')).toBeEnabled();

  expect(await tabToTestId(page, 'run-verification')).toBe(true);
  await page.keyboard.press('Enter');
  await expect(root).toHaveAttribute('data-scenario-sim', 'goal-complete');
  await expect(page.getByTestId('goal-gate')).toHaveText('Goal complete');
  await expect(page.getByTestId('complete-prerequisite')).toBeDisabled();
  await expect(page.getByTestId('run-verification')).toBeDisabled();
  await expect(page.getByTestId('simulation-status')).toHaveText('Goal complete (simulation)');

  // Presentation state survives a view switch; the recorded graph stays recorded.
  await page.getByTestId('view-graph').click();
  await expect(page.getByTestId('shell-root')).toHaveAttribute(
    'data-scenario-sim',
    'goal-complete',
  );
  await page.getByTestId('view-conversation').click();
  await expect(page.getByTestId('goal-gate')).toHaveText('Goal complete');

  // Per-theme automated accessibility of the goal end state.
  for (const family of ['relay', 'ion', 'pulsar', 'phosphor'] as const) {
    for (const appearance of ['dark', 'light'] as const) {
      await clickSetting(page, `family-${family}`);
      await clickSetting(page, `appearance-${appearance}`);
      await expect(root).toHaveAttribute('data-family', family);
      await expect(root).toHaveAttribute('data-resolved', appearance);
      await page.waitForTimeout(300);
      const axe = await new AxeBuilder({ page })
        .withTags(['wcag2a', 'wcag2aa', 'wcag21a', 'wcag21aa', 'wcag22aa'])
        .analyze();
      expect(axe.violations, `${family}/${appearance} goal end state`).toEqual([]);
    }
  }
});
