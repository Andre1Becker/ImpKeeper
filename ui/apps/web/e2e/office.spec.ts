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

const AUTHORITY_BUTTON_NAME =
  /^(approve|deny|pause|stop|cancel|resume|steer|retry|reorder|reassign|inspect|follow|replay)\b/i;
const OFFICE_VIEW_ONLY_CONTROLS: Record<string, { testId: string; labels: string[] }> = {
  motion: { testId: 'office-motion-toggle', labels: ['Pause motion', 'Resume motion'] },
  'jump-live': { testId: 'office-jump-live', labels: ['Jump to live'] },
};

/**
 * Task-authority buttons: the closed authority-verb regex over the accessible
 * name, excluding only the fixed view-only office controls (known
 * `data-office-control` value, exact `data-testid` and exact label).
 */
async function countAuthorityButtons(page: import('playwright/test').Page): Promise<number> {
  const candidates = page.getByRole('button', { name: AUTHORITY_BUTTON_NAME });
  const count = await candidates.count();
  let exempt = 0;
  for (let index = 0; index < count; index += 1) {
    const exempted = await candidates.nth(index).evaluate((element, controls) => {
      const control = element.getAttribute('data-office-control');
      if (control === null || !Object.prototype.hasOwnProperty.call(controls, control)) {
        return false;
      }
      const allowed = controls[control]!;
      const normalise = (value: string | null): string => (value ?? '').replace(/\s+/g, ' ').trim();
      let name = '';
      const labelledBy = element.getAttribute('aria-labelledby');
      if (labelledBy !== null && normalise(labelledBy).length > 0) {
        name = normalise(
          labelledBy
            .split(/\s+/)
            .map((id) => document.getElementById(id)?.textContent ?? '')
            .join(' '),
        );
      }
      if (name.length === 0) {
        name = normalise(element.getAttribute('aria-label'));
      }
      if (name.length === 0) {
        name = normalise(
          element.tagName === 'INPUT' ? element.getAttribute('value') : element.textContent,
        );
      }
      if (name.length === 0) {
        name = normalise(element.getAttribute('title'));
      }
      return (
        name.length > 0 &&
        element.getAttribute('data-testid') === allowed.testId &&
        allowed.labels.includes(name)
      );
    }, OFFICE_VIEW_ONLY_CONTROLS);
    if (exempted) {
      exempt += 1;
    }
  }
  return count - exempt;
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

test('activity office view renders desks, shared seat, waiting count and whiteboard read-only', async ({
  page,
}) => {
  test.setTimeout(90_000);
  await expect(page.getByTestId('view-office')).toHaveAttribute('aria-pressed', 'false');
  await page.getByTestId('scenario-eta').click();
  await page.getByTestId('view-office').click();
  await expect(page.getByTestId('view-office')).toHaveAttribute('aria-pressed', 'true');
  await expect(page.getByTestId('task-view-office')).toBeVisible();
  await expect(page.getByTestId('office-floor')).toContainText('project-tidepool');
  await expect(page.getByTestId('office-waiting-count')).toHaveText('Waiting off-screen: 1');
  for (let index = 0; index < 4; index += 1) {
    await expect(page.getByTestId(`office-desk-${index}`)).not.toContainText('Empty desk');
  }
  await expect(page.getByTestId('office-worker-lead:task-eta-deadline')).toContainText('Lead');
  await expect(page.getByTestId('office-worker-lead:task-eta-deadline')).toContainText('Laptop');
  await expect(page.getByTestId('office-worker-lead:task-eta-deadline')).toContainText('Coffee');
  await expect(page.getByTestId('office-bubble-lead:task-eta-deadline')).toContainText('saving');
  await expect(page.getByTestId('office-worker-lead:task-eta-unknown')).toContainText('Tea');
  await expect(page.getByTestId('office-worker-lead:task-eta-quota')).toContainText('Water');
  await expect(page.getByTestId('office-worker-lead:task-eta-quota')).toContainText('Waiting');
  await expect(page.getByTestId('office-worker-lead:task-eta-resumed')).toContainText('Energy');
  await expect(page.getByTestId('office-shared-seat-0')).toContainText('Empty desk');
  await expect(page.getByTestId('office-shared-seat-1')).toContainText('Empty desk');
  await expect(page.getByTestId('office-ambient')).toHaveAttribute('data-plant-motion', 'true');
  await expect(page.getByTestId('office-ambient')).toHaveAttribute('data-window-motion', 'true');
  await expect(page.getByTestId('office-ambient')).toContainText('Plant motion');
  await expect(page.getByTestId('office-ambient')).toContainText('Window motion');
  await expect(page.getByTestId('office-whiteboard')).toContainText('No completed tasks.');
  await expect(page.getByTestId('office-deliveries')).toContainText('No verified deliveries.');

  await page.getByTestId('office-worker-lead:task-eta-quota').click();
  await expect(page.getByTestId('office-worker-lead:task-eta-quota')).toHaveAttribute(
    'aria-current',
    'true',
  );
  await expect(page.getByTestId('task-detail')).toContainText('Sync tide stations');

  await page.getByTestId('scenario-goal').click();
  await expect(page.getByTestId('task-view-office')).toBeVisible();
  await expect(page.getByTestId('office-desk-0')).toContainText('lead:task-goal-verify');
  await expect(
    page.getByTestId('office-worker-subagent:task-goal-verify:slot-audit'),
  ).toContainText('Subagent');
  await expect(page.getByTestId('office-whiteboard')).toContainText('task-goal-build');
  await expect(page.getByTestId('office-deliveries')).toContainText('slot-check');
  await expect(page.getByTestId('office-deliveries')).toContainText('1 receipts');
  await page.getByTestId('office-worker-subagent:task-goal-verify:slot-audit').click();
  await expect(
    page.getByTestId('office-worker-subagent:task-goal-verify:slot-audit'),
  ).toHaveAttribute('aria-current', 'true');
  await expect(page.getByTestId('task-detail')).toContainText('Independent verification');

  await page.getByTestId('scenario-question').click();
  await expect(page.getByTestId('task-view-office')).toBeVisible();
  for (let index = 0; index < 4; index += 1) {
    await expect(page.getByTestId(`office-desk-${index}`)).toContainText('Empty desk');
  }
  await expect(page.getByTestId('office-whiteboard')).toContainText('task-cache-question');
  await expect(page.getByTestId('office-ambient')).toHaveAttribute('data-plant-motion', 'true');
  // The question fixture carries hidden-reasoning markers, so this is non-vacuous.
  expect(await page.evaluate(() => document.body.innerText)).not.toContain(HIDDEN_MARKER);
  expect(await page.content()).not.toContain(HIDDEN_MARKER);
  await expect(page.getByTestId('task-view-office')).not.toContainText('Achievement');

  await expect(page.getByTestId('office-motion-toggle')).toHaveAttribute(
    'data-office-control',
    'motion',
  );
  await expect(page.getByTestId('office-replay-point')).toHaveAttribute(
    'data-office-control',
    'replay',
  );
  await expect(page.getByTestId('office-jump-live')).toHaveAttribute(
    'data-office-control',
    'jump-live',
  );
  expect(await countAuthorityButtons(page)).toBe(0);

  await page.getByText('Reset scenario').click();
  await expect(page.getByTestId('view-conversation')).toHaveAttribute('aria-pressed', 'true');
  await expect(page.getByTestId('thread')).toBeVisible();
});

test('activity office view supports keyboard switching, zoom and status not colour alone', async ({
  page,
}) => {
  test.setTimeout(120_000);
  await page.getByTestId('scenario-eta').click();
  expect(await tabToTestId(page, 'view-office')).toBe(true);
  const outline = await page.evaluate(() => {
    const style = getComputedStyle(document.activeElement!);
    return { style: style.outlineStyle, width: Number.parseFloat(style.outlineWidth) };
  });
  expect(outline.style).toBe('solid');
  expect(outline.width).toBeGreaterThanOrEqual(2);
  await page.keyboard.press('Enter');
  await expect(page.getByTestId('view-office')).toHaveAttribute('aria-pressed', 'true');
  await expect(page.getByTestId('task-view-office')).toBeVisible();
  expect(await tabToTestId(page, 'office-worker-lead:task-eta-quota')).toBe(true);
  const workerOutline = await page.evaluate(() => {
    const style = getComputedStyle(document.activeElement!);
    return { style: style.outlineStyle, width: Number.parseFloat(style.outlineWidth) };
  });
  expect(workerOutline.style).toBe('solid');
  expect(workerOutline.width).toBeGreaterThanOrEqual(2);
  await page.keyboard.press('Enter');
  await expect(page.getByTestId('office-worker-lead:task-eta-quota')).toHaveAttribute(
    'aria-current',
    'true',
  );
  await expect(page.getByTestId('task-detail')).toContainText('Sync tide stations');
  await expect(page.getByTestId('office-worker-detail')).toContainText('Lead');
  await expect(page.getByTestId('office-worker-detail-activity')).toHaveText('waiting');
  await expect(page.getByTestId('office-worker-detail-tool')).toHaveText('Not recorded');

  const states = page.locator('.sb-office-state');
  const stateCount = await states.count();
  expect(stateCount).toBeGreaterThanOrEqual(4);
  for (let index = 0; index < stateCount; index += 1) {
    const state = states.nth(index);
    await expect(state.locator('.ph')).toHaveCount(1);
    await expect(state.locator('.ph')).toHaveAttribute('aria-hidden', 'true');
    await expect(state).not.toBeEmpty();
  }
  await expect(page.locator('.sb-office-plant .ph')).toHaveAttribute('aria-hidden', 'true');
  await expect(page.locator('.sb-office-window .ph')).toHaveAttribute('aria-hidden', 'true');

  const ambientMotion = await page.evaluate(() => {
    const node = document.querySelector('.sb-office-plant .ph');
    if (!node) {
      return null;
    }
    const style = getComputedStyle(node);
    return { name: style.animationName, duration: style.animationDuration };
  });
  expect(ambientMotion).not.toBeNull();
  expect(ambientMotion?.name).toBe('sb-office-sway');
  expect(ambientMotion?.duration).not.toBe('0s');

  await clickSetting(page, 'reduce-motion-sim');
  await expect(page.getByTestId('shell-root')).toHaveAttribute('data-reduce-motion', 'true');
  const reducedMotion = await page.evaluate(() => {
    const node = document.querySelector('.sb-office-plant .ph');
    if (!node) {
      return null;
    }
    const style = getComputedStyle(node);
    return { duration: style.animationDuration, iterations: style.animationIterationCount };
  });
  expect(reducedMotion?.duration).toBe('0s');
  expect(reducedMotion?.iterations).toBe('1');
  await clickSetting(page, 'reduce-motion-sim');
  await expect(page.getByTestId('shell-root')).toHaveAttribute('data-reduce-motion', 'false');

  await page.setViewportSize({ width: 640, height: 450 });
  await page.reload();
  await expect(page.getByTestId('shell-root')).toBeVisible();
  await page.getByTestId('scenario-eta').click();
  await page.getByTestId('view-office').click();
  await expect(page.getByTestId('task-view-office')).toBeVisible();
  await settle(page);
  const metrics = await page.evaluate(() => ({
    horizontalOverflow: document.documentElement.scrollWidth - document.documentElement.clientWidth,
    verticalOverflow: document.documentElement.scrollHeight - document.documentElement.clientHeight,
  }));
  expect(metrics.horizontalOverflow, 'office horizontal overflow').toBeLessThanOrEqual(1);
  expect(metrics.verticalOverflow, 'office vertical overflow').toBeLessThanOrEqual(1);
  const axe = await new AxeBuilder({ page })
    .withTags(['wcag2a', 'wcag2aa', 'wcag21a', 'wcag21aa', 'wcag22aa'])
    .analyze();
  expect(axe.violations, 'office view axe at 200 percent zoom').toEqual([]);
});

test('activity office view passes automated accessibility in every palette and appearance', async ({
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
      await page.getByTestId('view-office').click();
      await settle(page);
      await expect(page.getByTestId('view-office')).toHaveAttribute('aria-pressed', 'true');
      const axe = await new AxeBuilder({ page })
        .withTags(['wcag2a', 'wcag2aa', 'wcag21a', 'wcag21aa', 'wcag22aa'])
        .analyze();
      expect(axe.violations, `${family}/${appearance} office view`).toEqual([]);
    }
  }
});

test('activity office view stays read-only and preserved across layout presets and scenario changes', async ({
  page,
}) => {
  await page.getByTestId('scenario-goal').click();
  await page.getByTestId('view-office').click();
  for (const preset of ['focus', 'control-center', 'workbench'] as const) {
    await page.getByTestId(`layout-preset-${preset}`).click();
    await expect(page.getByTestId('view-office')).toHaveAttribute('aria-pressed', 'true');
    await expect(page.getByTestId('task-view-office')).toBeVisible();
    await expect(page.getByTestId('scenario-goal')).toHaveAttribute('aria-current', 'true');
  }
  await page.getByTestId('scenario-coding').click();
  await expect(page.getByTestId('view-office')).toHaveAttribute('aria-pressed', 'true');
  await expect(page.getByTestId('office-desk-0')).toContainText('lead:task-coding-ttl');
  await expect(page.getByTestId('pending-approval')).toContainText('Pending approval');
  await page.getByTestId('view-goals').click();
  await page.getByTestId('scenario-eta').click();
  await expect(page.getByTestId('view-goals')).toHaveAttribute('aria-pressed', 'true');
  await expect(page.getByTestId('goal-state')).toHaveAttribute('data-state', 'in_progress');
  expect(await page.evaluate(() => document.body.innerText)).not.toContain(HIDDEN_MARKER);
  await page.getByText('Reset scenario').click();
  await expect(page.getByTestId('view-conversation')).toHaveAttribute('aria-pressed', 'true');
  await expect(page.getByTestId('thread')).toBeVisible();
});

test('activity office view pauses motion and replays earlier recorded points read-only', async ({
  page,
}) => {
  test.setTimeout(120_000);
  await page.getByTestId('scenario-question').click();
  await page.getByTestId('view-office').click();
  await expect(page.getByTestId('office-controls')).toBeVisible();
  const office = page.getByTestId('task-view-office');
  await expect(office).toHaveAttribute('data-office-motion', 'running');
  await expect(page.getByTestId('office-motion-state')).toHaveText('Office motion: running');
  await expect(page.getByTestId('office-motion-toggle')).toHaveText(/Pause motion/);
  const plant = page.locator('.sb-office-plant .ph');
  const windowIcon = page.locator('.sb-office-window .ph');
  expect(await plant.evaluate((node) => getComputedStyle(node).animationPlayState)).toBe('running');
  // Keyboard-only operation with visible focus pauses and resumes motion.
  expect(await tabToTestId(page, 'office-motion-toggle')).toBe(true);
  const motionOutline = await page.evaluate(() => {
    const style = getComputedStyle(document.activeElement!);
    return { style: style.outlineStyle, width: Number.parseFloat(style.outlineWidth) };
  });
  expect(motionOutline.style).toBe('solid');
  expect(motionOutline.width).toBeGreaterThanOrEqual(2);
  await page.keyboard.press('Enter');
  await expect(office).toHaveAttribute('data-office-motion', 'paused');
  await page.keyboard.press('Enter');
  await expect(office).toHaveAttribute('data-office-motion', 'running');
  await page.getByTestId('office-motion-toggle').click();
  await expect(office).toHaveAttribute('data-office-motion', 'paused');
  await expect(page.getByTestId('office-motion-toggle')).toHaveText(/Resume motion/);
  expect(await plant.evaluate((node) => getComputedStyle(node).animationPlayState)).toBe('paused');
  expect(await windowIcon.evaluate((node) => getComputedStyle(node).animationPlayState)).toBe(
    'paused',
  );
  await page.getByTestId('office-motion-toggle').click();
  await expect(office).toHaveAttribute('data-office-motion', 'running');
  expect(await plant.evaluate((node) => getComputedStyle(node).animationPlayState)).toBe('running');

  await clickSetting(page, 'reduce-motion-sim');
  await expect(page.getByTestId('shell-root')).toHaveAttribute('data-reduce-motion', 'true');
  await expect(office).toHaveAttribute('data-office-motion', 'paused');
  await expect(page.getByTestId('office-motion-toggle')).toBeDisabled();
  await expect(page.getByTestId('office-motion-state')).toContainText('reduced motion active');
  await clickSetting(page, 'reduce-motion-sim');
  await expect(office).toHaveAttribute('data-office-motion', 'running');

  const select = page.getByTestId('office-replay-point');
  expect(
    await select
      .locator('option')
      .evaluateAll((options) => options.map((option) => (option as HTMLOptionElement).value)),
  ).toEqual(['live', '1', '2', '3']);
  await expect(page.getByTestId('office-jump-live')).toBeDisabled();
  await expect(page.getByTestId('office-replay-status')).toHaveText('Live · latest recorded point');
  await expect(page.getByTestId('office-whiteboard')).toContainText('task-cache-question');
  await select.selectOption('3');
  await expect(page.getByTestId('office-replay-status')).toHaveText(
    'Replaying recorded point seq 3 · read-only view',
  );
  await expect(page.getByTestId('office-whiteboard')).toContainText('No completed tasks.');
  await expect(page.getByTestId('office-worker-lead:task-cache-question')).toContainText('Working');
  await expect(page.getByTestId('office-bubble-lead:task-cache-question')).toContainText('saving');
  await expect(page.getByTestId('office-jump-live')).toBeEnabled();
  await expect(page.getByTestId('task-detail')).toContainText('Read cache lifetime');
  // Tabbing from the recorded-point selector reaches Jump to live with visible focus.
  await select.focus();
  await page.keyboard.press('Tab');
  expect(await page.evaluate(() => document.activeElement?.getAttribute('data-testid'))).toBe(
    'office-jump-live',
  );
  const jumpOutline = await page.evaluate(() => {
    const style = getComputedStyle(document.activeElement!);
    return { style: style.outlineStyle, width: Number.parseFloat(style.outlineWidth) };
  });
  expect(jumpOutline.style).toBe('solid');
  expect(jumpOutline.width).toBeGreaterThanOrEqual(2);
  await page.keyboard.press('Enter');
  await expect(page.getByTestId('office-replay-status')).toHaveText('Live · latest recorded point');
  await expect(page.getByTestId('office-whiteboard')).toContainText('task-cache-question');
  await expect(page.getByTestId('office-jump-live')).toBeDisabled();
  await expect(page.getByRole('button', { name: /2x|speed|fast|forward/i })).toHaveCount(0);
  await expect(page.getByLabel(/speed/i)).toHaveCount(0);
  expect(await countAuthorityButtons(page)).toBe(0);
});

test('activity office worker selection shows role, status, activity and tool in the inspector read-only', async ({
  page,
}) => {
  test.setTimeout(90_000);
  await page.getByTestId('scenario-goal').click();
  await page.getByTestId('view-office').click();
  await expect(page.getByTestId('office-worker-detail')).toContainText(
    'Select a seated worker in the Office view',
  );
  const worker = page.getByTestId('office-worker-subagent:task-goal-verify:slot-audit');
  await worker.click();
  await expect(worker).toHaveAttribute('aria-current', 'true');
  const detail = page.getByTestId('office-worker-detail');
  await expect(detail).toContainText('subagent:task-goal-verify:slot-audit');
  await expect(detail).toContainText('Subagent');
  await expect(detail).toContainText('Blocked');
  await expect(page.getByTestId('office-worker-detail-activity')).toHaveText('blocked');
  await expect(page.getByTestId('office-worker-detail-tool')).toHaveText('Not recorded');
  await expect(detail.locator('.sb-office-state .ph')).toHaveAttribute('aria-hidden', 'true');
  await expect(page.getByTestId('task-detail')).toContainText('Independent verification');
  expect(await countAuthorityButtons(page)).toBe(0);
  expect(await page.evaluate(() => document.body.innerText)).not.toContain(HIDDEN_MARKER);
  await page.getByTestId('task-task-goal-build').click();
  await expect(page.getByTestId('office-worker-detail')).toContainText(
    'Select a seated worker in the Office view',
  );
});
