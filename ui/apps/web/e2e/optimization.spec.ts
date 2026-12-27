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

test('optimization view renders proposals, metrics and history read-only', async ({ page }) => {
  test.setTimeout(90_000);
  await expect(page.getByTestId('view-optimization')).toHaveAttribute('aria-pressed', 'false');
  await page.getByTestId('view-optimization').click();
  await expect(page.getByTestId('view-optimization')).toHaveAttribute('aria-pressed', 'true');
  const view = page.getByTestId('optimization-view');
  await expect(view).toBeVisible();
  await expect(page.getByTestId('thread')).toHaveCount(0);
  await expect(view.locator('button')).toHaveCount(0);

  await expect(page.getByTestId('optimization-captured')).toHaveText(/^Captured at \d\d:\d\d UTC$/);
  const mode = page.getByTestId('optimization-mode');
  await expect(mode).toHaveAttribute('data-mode', 'suggest');
  await expect(mode).toContainText('Optimizer mode: Suggest');
  await expect(mode.locator('.ph')).toHaveAttribute('aria-hidden', 'true');
  await expect(page.getByTestId('optimization-mode-note')).toContainText(
    'Suggest is the default optimizer mode',
  );
  await expect(page.getByTestId('optimization-legend')).toContainText(
    'Unknown is never rendered as 0',
  );
  await expect(page.getByTestId('optimization-proposal-count')).toHaveText('3 recorded proposals');
  const summaryTruncated = page.getByTestId('optimization-proposals-truncated');
  await expect(summaryTruncated).toHaveAttribute('data-truncated', 'false');
  await expect(summaryTruncated).toContainText(
    'Not truncated: all recorded proposals are included.',
  );

  const proposalOrder = await page
    .locator('.sb-opt-proposal')
    .evaluateAll((nodes) => nodes.map((node) => node.getAttribute('data-testid')));
  expect(proposalOrder).toEqual([
    'optimization-proposal-proposal-instructions-dedupe',
    'optimization-proposal-proposal-routing-guard',
    'optimization-proposal-proposal-skills-refresh',
  ]);

  const first = 'proposal-instructions-dedupe';
  const firstStatus = page.getByTestId(`optimization-proposal-status-${first}`);
  await expect(firstStatus).toHaveAttribute('data-status', 'adopted');
  await expect(firstStatus).toContainText('Adopted');
  await expect(firstStatus.locator('.ph')).toHaveAttribute('aria-hidden', 'true');
  await expect(page.getByTestId(`optimization-proposal-target-${first}`)).toContainText(
    'Instructions',
  );
  await expect(page.getByTestId(`optimization-proposal-risk-${first}`)).toContainText('Low');
  await expect(page.getByTestId(`optimization-proposal-evidence-${first}`)).toContainText(
    'Measured',
  );
  await expect(page.getByTestId(`optimization-proposal-revision-${first}`)).toHaveText('3');
  await expect(page.getByTestId(`optimization-proposal-reversible-${first}`)).toHaveText('Yes');
  await expect(page.getByTestId(`optimization-proposal-objective-${first}`)).toHaveText(
    'Remove duplicated project instructions.',
  );
  await expect(page.getByTestId(`optimization-proposal-scope-${first}`)).toHaveText(
    'Project instruction file',
  );
  await expect(page.getByTestId(`optimization-metric-value-${first}-baseline`)).toHaveText(
    '120 count',
  );
  await expect(page.getByTestId(`optimization-metric-label-${first}-baseline`)).toContainText(
    'Measured',
  );
  await expect(page.getByTestId(`optimization-metric-value-${first}-expected-benefit`)).toHaveText(
    '35 percent',
  );
  await expect(
    page.getByTestId(`optimization-metric-label-${first}-expected-benefit`),
  ).toContainText('Estimated');
  await expect(page.getByTestId(`optimization-metric-value-${first}-measured-benefit`)).toHaveText(
    '28 percent',
  );
  await expect(page.getByTestId(`optimization-metric-value-${first}-overhead`)).toHaveText(
    '1200 tokens',
  );
  await expect(page.getByTestId(`optimization-metric-label-${first}-overhead`)).toContainText(
    'Calculated',
  );
  const firstPill = page.getByTestId(`optimization-metric-label-${first}-baseline`);
  await expect(firstPill.locator('.ph')).toHaveAttribute('aria-hidden', 'true');
  await expect(page.getByTestId(`optimization-check-outcome-${first}-check-build`)).toContainText(
    'Passed',
  );
  await expect(
    page.getByTestId(`optimization-check-outcome-${first}-check-regression`),
  ).toContainText('Failed');
  await expect(page.getByTestId(`optimization-approval-state-${first}`)).toContainText('Approved');
  await expect(page.getByTestId(`optimization-approval-actor-${first}`)).toHaveText('Actor: owner');
  await expect(page.getByTestId(`optimization-rollback-plan-${first}`)).toHaveText(
    'Rollback plan: Restore the previous project instruction set.',
  );
  await expect(page.getByTestId(`optimization-rollback-available-${first}`)).toHaveText(
    'Rollback available: Yes',
  );
  await expect(page.getByTestId(`optimization-updated-${first}`)).toHaveText(
    'Updated 2026-01-09 22:06 UTC',
  );
  await expect(
    page.getByTestId(`optimization-history-list-${first}`).locator('.sb-opt-history-row'),
  ).toHaveCount(3);
  await expect(page.getByTestId(`optimization-history-status-${first}-3`)).toContainText('Adopted');
  await expect(page.getByTestId(`optimization-history-recorded-${first}-1`)).toHaveText(
    '2026-01-08 23:06 UTC',
  );

  const second = 'proposal-routing-guard';
  await expect(page.getByTestId(`optimization-proposal-status-${second}`)).toContainText(
    'Deferred',
  );
  await expect(page.getByTestId(`optimization-proposal-target-${second}`)).toContainText('Routing');
  await expect(page.getByTestId(`optimization-proposal-risk-${second}`)).toContainText('High');
  await expect(page.getByTestId(`optimization-proposal-evidence-${second}`)).toContainText(
    'Calculated',
  );
  await expect(page.getByTestId(`optimization-metric-value-${second}-measured-benefit`)).toHaveText(
    'Unknown',
  );
  await expect(
    page.getByTestId(`optimization-metric-label-${second}-measured-benefit`),
  ).toContainText('Unknown');
  await expect(
    page.getByTestId(`optimization-check-outcome-${second}-check-latency`),
  ).toContainText('Not run');
  await expect(
    page.getByTestId(`optimization-check-outcome-${second}-check-quality`),
  ).toContainText('Blocked');
  await expect(page.getByTestId(`optimization-approval-state-${second}`)).toContainText('Denied');
  await expect(page.getByTestId(`optimization-approval-actor-${second}`)).toHaveText(
    'Actor: owner',
  );
  await expect(page.getByTestId(`optimization-history-status-${second}-2`)).toContainText(
    'Deferred',
  );

  const third = 'proposal-skills-refresh';
  await expect(page.getByTestId(`optimization-proposal-status-${third}`)).toContainText('Proposed');
  await expect(page.getByTestId(`optimization-proposal-target-${third}`)).toContainText('Skills');
  await expect(page.getByTestId(`optimization-proposal-risk-${third}`)).toContainText('Medium');
  await expect(page.getByTestId(`optimization-proposal-evidence-${third}`)).toContainText(
    'Provider reported',
  );
  await expect(page.getByTestId(`optimization-proposal-reversible-${third}`)).toHaveText('No');
  await expect(page.getByTestId(`optimization-metric-value-${third}-baseline`)).toHaveText(
    '2400 tokens',
  );
  await expect(page.getByTestId(`optimization-metric-value-${third}-expected-benefit`)).toHaveText(
    'Unknown',
  );
  await expect(page.getByTestId(`optimization-metric-value-${third}-measured-benefit`)).toHaveText(
    'Unknown',
  );
  await expect(page.getByTestId(`optimization-metric-value-${third}-overhead`)).toHaveText(
    '600 tokens',
  );
  await expect(page.getByTestId(`optimization-checks-empty-${third}`)).toHaveText(
    'No regression checks recorded.',
  );
  await expect(page.getByTestId(`optimization-approval-state-${third}`)).toContainText('Pending');
  await expect(page.getByTestId(`optimization-approval-actor-${third}`)).toHaveText('Actor: None');
  await expect(page.getByTestId(`optimization-history-empty-${third}`)).toHaveText(
    'No recorded history.',
  );

  await expect(page.getByTestId('optimization-readonly-note')).toContainText(
    'Read-only optimization view',
  );
  await expect(page.getByTestId('optimization-readonly-note')).toContainText(
    'no model or network request',
  );
  await expect(page.getByTestId('optimization-readonly-note')).toContainText('carried forward');
  await expect(page.getByTestId('optimization-readonly-note')).toContainText(
    'proposal controls (approve, reject, defer, test, disable, roll back)',
  );
  await expect(page.getByTestId('optimization-readonly-note')).toContainText(
    'WP14 evaluation and regression backend',
  );
  await expect(page.getByTestId('optimization-readonly-note')).toContainText(
    'WP14 is not implemented (fixture-only read model)',
  );
  await expect(page.getByTestId('optimization-readonly-note')).toContainText(
    'no approve, reject, defer, test, disable, roll back, apply, edit, create or delete control exists',
  );
  await expect(page.getByTestId('optimization-readonly-note')).toContainText('Local simulation');
  const optView = page.getByTestId('optimization-view');
  await expect(optView.locator('button')).toHaveCount(0);
  await expect(
    optView.getByRole('button', {
      name: /^(approve|reject|defer|test|disable|roll back|rollback|apply|edit|create|delete)\b/i,
    }),
  ).toHaveCount(0);
  for (const forbidden of [
    'Approve proposal',
    'Reject proposal',
    'Defer proposal',
    'Test proposal',
    'Disable proposal',
    'Roll back proposal',
    'Apply proposal',
  ]) {
    await expect(page.getByRole('button', { name: forbidden, exact: true })).toHaveCount(0);
  }
  expect(await page.evaluate(() => document.body.innerText)).not.toContain(HIDDEN_MARKER);
  expect(await page.content()).not.toContain(HIDDEN_MARKER);

  await page.getByText('Reset scenario').click();
  await expect(page.getByTestId('view-conversation')).toHaveAttribute('aria-pressed', 'true');
  await expect(page.getByTestId('thread')).toBeVisible();
});

test('optimization view supports keyboard switching, zoom and status not colour alone', async ({
  page,
}) => {
  test.setTimeout(120_000);
  expect(await tabToTestId(page, 'view-optimization')).toBe(true);
  const outline = await page.evaluate(() => {
    const style = getComputedStyle(document.activeElement!);
    return { style: style.outlineStyle, width: Number.parseFloat(style.outlineWidth) };
  });
  expect(outline.style).toBe('solid');
  expect(outline.width).toBeGreaterThanOrEqual(2);
  await page.keyboard.press('Enter');
  await expect(page.getByTestId('view-optimization')).toHaveAttribute('aria-pressed', 'true');
  await expect(page.getByTestId('optimization-view')).toBeVisible();

  const pills = page.locator('.sb-opt-pill');
  const pillCount = await pills.count();
  expect(pillCount).toBeGreaterThan(0);
  for (let index = 0; index < pillCount; index += 1) {
    const pill = pills.nth(index);
    await expect(pill.locator('.ph')).toHaveCount(1);
    await expect(pill.locator('.ph')).toHaveAttribute('aria-hidden', 'true');
    await expect(pill).not.toBeEmpty();
  }
  const statusLines = page.locator('.sb-opt-status');
  const statusCount = await statusLines.count();
  expect(statusCount).toBe(1);
  for (let index = 0; index < statusCount; index += 1) {
    const line = statusLines.nth(index);
    await expect(line.locator('.ph')).toHaveCount(1);
    await expect(line.locator('.ph')).toHaveAttribute('aria-hidden', 'true');
    await expect(line).not.toBeEmpty();
  }

  await page.setViewportSize({ width: 640, height: 450 });
  await page.reload();
  await expect(page.getByTestId('shell-root')).toBeVisible();
  await page.getByTestId('view-optimization').click();
  await expect(page.getByTestId('optimization-view')).toBeVisible();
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

test('optimization view passes automated accessibility in every palette and appearance', async ({
  page,
}) => {
  test.setTimeout(300_000);
  for (const family of ['relay', 'ion', 'pulsar', 'phosphor'] as const) {
    for (const appearance of ['dark', 'light'] as const) {
      await clickSetting(page, `family-${family}`);
      await clickSetting(page, `appearance-${appearance}`);
      await expect(page.getByTestId('shell-root')).toHaveAttribute('data-family', family);
      await expect(page.getByTestId('shell-root')).toHaveAttribute('data-resolved', appearance);
      await page.getByTestId('view-optimization').click();
      await settle(page);
      await expect(page.getByTestId('view-optimization')).toHaveAttribute('aria-pressed', 'true');
      const axe = await new AxeBuilder({ page })
        .withTags(['wcag2a', 'wcag2aa', 'wcag21a', 'wcag21aa', 'wcag22aa'])
        .analyze();
      expect(axe.violations, `${family}/${appearance} optimization view`).toEqual([]);
    }
  }
});

test('optimization view stays read-only and preserved across layout presets and scenario changes', async ({
  page,
}) => {
  await page.getByTestId('scenario-goal').click();
  await page.getByTestId('view-optimization').click();
  for (const preset of ['focus', 'control-center', 'workbench'] as const) {
    await page.getByTestId(`layout-preset-${preset}`).click();
    await expect(page.getByTestId('view-optimization')).toHaveAttribute('aria-pressed', 'true');
    await expect(page.getByTestId('optimization-view')).toBeVisible();
    await expect(page.getByTestId('scenario-goal')).toHaveAttribute('aria-current', 'true');
  }
  await page.getByTestId('scenario-coding').click();
  await expect(page.getByTestId('view-optimization')).toHaveAttribute('aria-pressed', 'true');
  await expect(page.getByTestId('optimization-view')).toBeVisible();
  await expect(page.getByTestId('pending-approval')).toContainText('Pending approval');
  expect(await page.evaluate(() => document.body.innerText)).not.toContain(HIDDEN_MARKER);
  await page.getByText('Reset scenario').click();
  await expect(page.getByTestId('view-conversation')).toHaveAttribute('aria-pressed', 'true');
  await expect(page.getByTestId('thread')).toBeVisible();
});

test('optimization view honours reduced motion with no active animations', async ({ page }) => {
  test.setTimeout(120_000);
  await page.emulateMedia({ reducedMotion: 'reduce' });
  await page.reload();
  await expect(page.getByTestId('shell-root')).toBeVisible();
  await expect(page.getByTestId('shell-root')).toHaveAttribute('data-reduce-motion', 'true');
  await page.getByTestId('view-optimization').click();
  await expect(page.getByTestId('optimization-view')).toBeVisible();
  await settle(page);
  const motion = await page.evaluate(() => {
    const view = document.querySelector('[data-testid="optimization-view"]');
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
