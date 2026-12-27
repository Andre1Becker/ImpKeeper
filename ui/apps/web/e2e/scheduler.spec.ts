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

test('scheduler view renders triggers, plans and firings read-only', async ({ page }) => {
  test.setTimeout(90_000);
  await expect(page.getByTestId('view-scheduler')).toHaveAttribute('aria-pressed', 'false');
  await page.getByTestId('view-scheduler').click();
  await expect(page.getByTestId('view-scheduler')).toHaveAttribute('aria-pressed', 'true');
  const view = page.getByTestId('scheduler-view');
  await expect(view).toBeVisible();
  await expect(page.getByTestId('thread')).toHaveCount(0);
  await expect(view.locator('button')).toHaveCount(0);

  await expect(page.getByTestId('scheduler-captured')).toHaveText(/^Captured at \d\d:\d\d UTC$/);
  await expect(page.getByTestId('scheduler-trigger-count')).toHaveText('3 recorded triggers');
  const summaryTruncated = page.getByTestId('scheduler-triggers-truncated');
  await expect(summaryTruncated).toHaveAttribute('data-truncated', 'false');
  await expect(summaryTruncated).toContainText(
    'Not truncated: all recorded triggers are included.',
  );

  const triggerOrder = await page
    .locator('.sb-sc-trigger')
    .evaluateAll((nodes) => nodes.map((node) => node.getAttribute('data-testid')));
  expect(triggerOrder).toEqual([
    'scheduler-trigger-trigger-nightly-audit',
    'scheduler-trigger-trigger-noon-report',
    'scheduler-trigger-trigger-weekly-digest',
  ]);

  const nightlyState = page.getByTestId('scheduler-trigger-state-trigger-nightly-audit');
  await expect(nightlyState).toHaveAttribute('data-state', 'enabled');
  await expect(nightlyState).toContainText('Enabled');
  await expect(nightlyState.locator('.ph')).toHaveAttribute('aria-hidden', 'true');
  const nightlyKind = page.getByTestId('scheduler-trigger-kind-trigger-nightly-audit');
  await expect(nightlyKind).toHaveAttribute('data-kind', 'recurring');
  await expect(nightlyKind).toContainText('Recurring');
  await expect(page.getByTestId('scheduler-trigger-state-trigger-noon-report')).toContainText(
    'Disabled',
  );
  await expect(page.getByTestId('scheduler-trigger-kind-trigger-noon-report')).toContainText(
    'One-time',
  );
  await expect(page.getByTestId('scheduler-trigger-state-trigger-weekly-digest')).toContainText(
    'Cancelled',
  );
  await expect(page.getByTestId('scheduler-trigger-kind-trigger-weekly-digest')).toContainText(
    'Interval',
  );

  await expect(
    page.getByTestId('scheduler-trigger-missed-policy-trigger-nightly-audit'),
  ).toHaveText('Skip');
  await expect(page.getByTestId('scheduler-trigger-timezone-trigger-nightly-audit')).toHaveText(
    'Europe/Berlin',
  );
  await expect(page.getByTestId('scheduler-trigger-local-date-trigger-nightly-audit')).toHaveText(
    'Not recorded.',
  );
  await expect(page.getByTestId('scheduler-trigger-local-time-trigger-nightly-audit')).toHaveText(
    '03:30',
  );
  await expect(page.getByTestId('scheduler-trigger-interval-trigger-nightly-audit')).toHaveText(
    'Not recorded.',
  );
  await expect(page.getByTestId('scheduler-trigger-window-trigger-nightly-audit')).toHaveText(
    '180–300 minutes',
  );
  await expect(page.getByTestId('scheduler-trigger-deadline-trigger-nightly-audit')).toHaveText(
    '900 seconds',
  );
  await expect(page.getByTestId('scheduler-trigger-budget-total-trigger-nightly-audit')).toHaveText(
    '20000 tokens',
  );
  await expect(
    page.getByTestId('scheduler-trigger-budget-per-firing-trigger-nightly-audit'),
  ).toHaveText('2500 tokens');
  await expect(page.getByTestId('scheduler-trigger-budget-spent-trigger-nightly-audit')).toHaveText(
    '20000 tokens',
  );
  await expect(page.getByTestId('scheduler-trigger-version-trigger-nightly-audit')).toHaveText('5');
  await expect(page.getByTestId('scheduler-trigger-actor-trigger-nightly-audit')).toHaveText(
    'owner',
  );
  await expect(page.getByTestId('scheduler-trigger-created-trigger-nightly-audit')).toHaveText(
    '2026-01-08 23:06 UTC',
  );
  await expect(page.getByTestId('scheduler-trigger-updated-trigger-nightly-audit')).toHaveText(
    '2026-01-09 22:36 UTC',
  );
  await expect(page.getByTestId('scheduler-trigger-last-slot-trigger-nightly-audit')).toHaveText(
    '2026-01-09 22:36 UTC',
  );

  const planOutcome = page.getByTestId('scheduler-plan-outcome-trigger-nightly-audit');
  await expect(planOutcome).toHaveAttribute('data-outcome', 'would_refuse_budget');
  await expect(planOutcome).toContainText('Would refuse (budget)');
  await expect(planOutcome.locator('.ph')).toHaveAttribute('aria-hidden', 'true');
  await expect(page.getByTestId('scheduler-plan-scheduled-slot-trigger-nightly-audit')).toHaveText(
    'Scheduled slot: 2026-01-09 23:36 UTC',
  );
  await expect(page.getByTestId('scheduler-plan-due-slots-trigger-nightly-audit')).toHaveText(
    '1 due slot',
  );
  await expect(page.getByTestId('scheduler-trigger-actor-trigger-noon-report')).toHaveText('None');
  await expect(page.getByTestId('scheduler-trigger-last-slot-trigger-noon-report')).toHaveText(
    'No slot processed yet.',
  );
  await expect(page.getByTestId('scheduler-plan-outcome-trigger-noon-report')).toContainText(
    'Disabled',
  );
  await expect(page.getByTestId('scheduler-plan-scheduled-slot-trigger-noon-report')).toHaveText(
    'Scheduled slot: None',
  );
  await expect(page.getByTestId('scheduler-plan-due-slots-trigger-noon-report')).toHaveText(
    'No due slots.',
  );
  await expect(page.getByTestId('scheduler-plan-outcome-trigger-weekly-digest')).toContainText(
    'Cancelled',
  );

  await expect(page.getByTestId('scheduler-firings-empty-trigger-noon-report')).toHaveText(
    'No recorded firings for this trigger.',
  );
  await expect(
    page.getByTestId('scheduler-firings-truncated-trigger-nightly-audit'),
  ).toHaveAttribute('data-truncated', 'true');
  await expect(page.getByTestId('scheduler-firings-truncated-trigger-nightly-audit')).toContainText(
    'Showing the most recent 64 firings; older firings are not included.',
  );
  await expect(
    page.getByTestId('scheduler-firing-list-trigger-nightly-audit').locator('.sb-sc-firing'),
  ).toHaveCount(64);
  const firstFiring = page.getByTestId('scheduler-firing-trigger-nightly-audit-1767884800');
  await expect(firstFiring).toHaveAttribute('data-outcome', 'fired_coalesced');
  await expect(
    page.getByTestId('scheduler-firing-outcome-trigger-nightly-audit-1767884800'),
  ).toContainText('Fired (coalesced)');
  await expect(
    page.getByTestId('scheduler-firing-slot-trigger-nightly-audit-1767884800'),
  ).toHaveText('2026-01-08 15:06 UTC');
  await expect(
    page.getByTestId('scheduler-firing-task-trigger-nightly-audit-1767884800'),
  ).toHaveText('Task: trigger:16:project-tidepool:trigger-nightly-audit:1767884800');
  await expect(
    page.getByTestId('scheduler-firing-debit-trigger-nightly-audit-1767884800'),
  ).toHaveText('Debit: 2500 tokens');
  await expect(
    page.getByTestId('scheduler-firing-recorded-trigger-nightly-audit-1767884800'),
  ).toHaveText('Recorded at 2026-01-08 15:06 UTC');
  const lastFiring = page.getByTestId('scheduler-firing-trigger-nightly-audit-1767998200');
  await expect(lastFiring).toHaveAttribute('data-outcome', 'skipped_missed');
  await expect(
    page.getByTestId('scheduler-firing-outcome-trigger-nightly-audit-1767998200'),
  ).toContainText('Skipped (missed)');
  await expect(
    page.getByTestId('scheduler-firing-task-trigger-nightly-audit-1767998200'),
  ).toHaveText('Task: None');
  await expect(
    page.getByTestId('scheduler-firing-debit-trigger-nightly-audit-1767998200'),
  ).toHaveText('Debit: 0 tokens');
  const weeklyFiring = page.getByTestId('scheduler-firing-trigger-weekly-digest-1767996400');
  await expect(weeklyFiring).toHaveAttribute('data-outcome', 'fired');
  await expect(
    page.getByTestId('scheduler-firing-outcome-trigger-weekly-digest-1767996400'),
  ).toContainText('Fired');
  await expect(
    page.getByTestId('scheduler-firing-task-trigger-weekly-digest-1767996400'),
  ).toHaveText('Task: trigger:16:project-tidepool:trigger-weekly-digest:1767996400');
  await expect(
    page.getByTestId('scheduler-firings-truncated-trigger-weekly-digest'),
  ).toHaveAttribute('data-truncated', 'false');

  await expect(page.getByTestId('scheduler-readonly-note')).toContainText(
    'Read-only scheduler view',
  );
  await expect(page.getByTestId('scheduler-readonly-note')).toContainText(
    'no model or network request',
  );
  await expect(page.getByTestId('scheduler-readonly-note')).toContainText('carried forward');
  await expect(page.getByTestId('scheduler-readonly-note')).toContainText(
    'explicit host tick and dry run',
  );
  await expect(page.getByTestId('scheduler-readonly-note')).toContainText(
    'no create, update, activate, pause, cancel, tick, dry-run, delete or edit control exists',
  );
  await expect(page.getByTestId('scheduler-readonly-note')).toContainText('Local simulation');
  await expect(
    page.getByRole('button', {
      name: /^(create|update|activate|pause|cancel|tick|dry-run|dry run|delete|edit|run-now|revoke|unlock|lock|install|steer)\b/i,
    }),
  ).toHaveCount(0);
  for (const forbidden of [
    'Activate trigger',
    'Run tick',
    'Dry run triggers',
    'Cancel trigger',
    'Delete trigger',
  ]) {
    await expect(page.getByRole('button', { name: forbidden, exact: true })).toHaveCount(0);
  }
  expect(await page.evaluate(() => document.body.innerText)).not.toContain(HIDDEN_MARKER);
  expect(await page.content()).not.toContain(HIDDEN_MARKER);

  await page.getByText('Reset scenario').click();
  await expect(page.getByTestId('view-conversation')).toHaveAttribute('aria-pressed', 'true');
  await expect(page.getByTestId('thread')).toBeVisible();
});

test('scheduler view supports keyboard switching, zoom and status not colour alone', async ({
  page,
}) => {
  test.setTimeout(120_000);
  expect(await tabToTestId(page, 'view-scheduler')).toBe(true);
  const outline = await page.evaluate(() => {
    const style = getComputedStyle(document.activeElement!);
    return { style: style.outlineStyle, width: Number.parseFloat(style.outlineWidth) };
  });
  expect(outline.style).toBe('solid');
  expect(outline.width).toBeGreaterThanOrEqual(2);
  await page.keyboard.press('Enter');
  await expect(page.getByTestId('view-scheduler')).toHaveAttribute('aria-pressed', 'true');
  await expect(page.getByTestId('scheduler-view')).toBeVisible();

  const pills = page.locator('.sb-sc-pill');
  const pillCount = await pills.count();
  expect(pillCount).toBeGreaterThan(0);
  for (let index = 0; index < pillCount; index += 1) {
    const pill = pills.nth(index);
    await expect(pill.locator('.ph')).toHaveCount(1);
    await expect(pill.locator('.ph')).toHaveAttribute('aria-hidden', 'true');
    await expect(pill).not.toBeEmpty();
  }
  const statusLines = page.locator('.sb-sc-status');
  const statusCount = await statusLines.count();
  expect(statusCount).toBe(4);
  for (let index = 0; index < statusCount; index += 1) {
    const line = statusLines.nth(index);
    await expect(line.locator('.ph')).toHaveCount(1);
    await expect(line.locator('.ph')).toHaveAttribute('aria-hidden', 'true');
    await expect(line).not.toBeEmpty();
  }

  await page.setViewportSize({ width: 640, height: 450 });
  await page.reload();
  await expect(page.getByTestId('shell-root')).toBeVisible();
  await page.getByTestId('view-scheduler').click();
  await expect(page.getByTestId('scheduler-view')).toBeVisible();
  await settle(page);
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
});

test('scheduler view passes automated accessibility in every palette and appearance', async ({
  page,
}) => {
  test.setTimeout(300_000);
  for (const family of ['relay', 'ion', 'pulsar', 'phosphor'] as const) {
    for (const appearance of ['dark', 'light'] as const) {
      await clickSetting(page, `family-${family}`);
      await clickSetting(page, `appearance-${appearance}`);
      await expect(page.getByTestId('shell-root')).toHaveAttribute('data-family', family);
      await expect(page.getByTestId('shell-root')).toHaveAttribute('data-resolved', appearance);
      await page.getByTestId('view-scheduler').click();
      await settle(page);
      await expect(page.getByTestId('view-scheduler')).toHaveAttribute('aria-pressed', 'true');
      const axe = await new AxeBuilder({ page })
        .withTags(['wcag2a', 'wcag2aa', 'wcag21a', 'wcag21aa', 'wcag22aa'])
        .analyze();
      expect(axe.violations, `${family}/${appearance} scheduler view`).toEqual([]);
    }
  }
});

test('scheduler view stays read-only and preserved across layout presets and scenario changes', async ({
  page,
}) => {
  await page.getByTestId('scenario-goal').click();
  await page.getByTestId('view-scheduler').click();
  for (const preset of ['focus', 'control-center', 'workbench'] as const) {
    await page.getByTestId(`layout-preset-${preset}`).click();
    await expect(page.getByTestId('view-scheduler')).toHaveAttribute('aria-pressed', 'true');
    await expect(page.getByTestId('scheduler-view')).toBeVisible();
    await expect(page.getByTestId('scenario-goal')).toHaveAttribute('aria-current', 'true');
  }
  await page.getByTestId('scenario-coding').click();
  await expect(page.getByTestId('view-scheduler')).toHaveAttribute('aria-pressed', 'true');
  await expect(page.getByTestId('scheduler-view')).toBeVisible();
  await expect(page.getByTestId('pending-approval')).toContainText('Pending approval');
  expect(await page.evaluate(() => document.body.innerText)).not.toContain(HIDDEN_MARKER);
  await page.getByText('Reset scenario').click();
  await expect(page.getByTestId('view-conversation')).toHaveAttribute('aria-pressed', 'true');
  await expect(page.getByTestId('thread')).toBeVisible();
});

test('scheduler view honours reduced motion with no active animations', async ({ page }) => {
  test.setTimeout(120_000);
  await page.emulateMedia({ reducedMotion: 'reduce' });
  await page.reload();
  await expect(page.getByTestId('shell-root')).toBeVisible();
  await expect(page.getByTestId('shell-root')).toHaveAttribute('data-reduce-motion', 'true');
  await page.getByTestId('view-scheduler').click();
  await expect(page.getByTestId('scheduler-view')).toBeVisible();
  await settle(page);
  const motion = await page.evaluate(() => {
    const view = document.querySelector('[data-testid="scheduler-view"]');
    const preset = document.querySelector('[data-testid="layout-preset-focus"]');
    if (!view || !preset) {
      return null;
    }
    const nodes = [view, ...view.querySelectorAll('*')];
    const transitioning = nodes.filter((node) => {
      const style = getComputedStyle(node);
      return (
        style.animationName !== 'none' ||
        style.transitionDuration.split(',').some((value) => Number.parseFloat(value) > 0)
      );
    }).length;
    const running = (document.getAnimations?.() ?? []).filter(
      (animation) => animation.playState === 'running',
    ).length;
    return {
      transitioning,
      running,
      presetDuration: getComputedStyle(preset).transitionDuration,
    };
  });
  expect(motion).not.toBeNull();
  expect(motion?.transitioning).toBe(0);
  expect(motion?.running).toBe(0);
  expect(motion?.presetDuration).toBe('0s');
  const axe = await new AxeBuilder({ page })
    .withTags(['wcag2a', 'wcag2aa', 'wcag21a', 'wcag21aa', 'wcag22aa'])
    .analyze();
  expect(axe.violations).toEqual([]);
});
