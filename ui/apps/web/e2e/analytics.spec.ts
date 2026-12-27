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

test('analytics view renders categories and metrics read-only', async ({ page }) => {
  test.setTimeout(90_000);
  await expect(page.getByTestId('view-analytics')).toHaveAttribute('aria-pressed', 'false');
  await page.getByTestId('view-analytics').click();
  await expect(page.getByTestId('view-analytics')).toHaveAttribute('aria-pressed', 'true');
  const view = page.getByTestId('analytics-view');
  await expect(view).toBeVisible();
  await expect(page.getByTestId('thread')).toHaveCount(0);
  await expect(view.locator('button')).toHaveCount(0);

  await expect(page.getByTestId('analytics-captured')).toHaveText(/^Captured at \d\d:\d\d UTC$/);
  await expect(page.getByTestId('analytics-window')).toHaveText(
    /^Window: \d{4}-\d\d-\d\d \d\d:\d\d–\d{4}-\d\d-\d\d \d\d:\d\d UTC$/,
  );
  await expect(page.getByTestId('analytics-window')).toContainText('2026-01-09 22:06');
  await expect(page.getByTestId('analytics-window')).toContainText('2026-01-10 00:06');
  await expect(page.getByTestId('analytics-comparison')).toHaveText(
    /^Comparison: \d{4}-\d\d-\d\d \d\d:\d\d–\d{4}-\d\d-\d\d \d\d:\d\d UTC$/,
  );
  await expect(page.getByTestId('analytics-filters')).toContainText('provider=deepseek-api');
  await expect(page.getByTestId('analytics-filters')).toContainText('task_status=completed');
  await expect(page.getByTestId('analytics-evidence-legend')).toHaveText(
    'Values are labelled Measured / Provider reported / Calculated / Estimated / Unknown; Unknown is never rendered as 0.',
  );

  const categoryOrder = await page
    .locator('.sb-an-category')
    .evaluateAll((nodes) => nodes.map((node) => node.getAttribute('data-testid')));
  expect(categoryOrder).toEqual([
    'analytics-category-overview',
    'analytics-category-tasks',
    'analytics-category-models',
    'analytics-category-providers',
    'analytics-category-agents',
    'analytics-category-context',
    'analytics-category-skills',
    'analytics-category-tools',
    'analytics-category-financial',
    'analytics-category-optimization',
    'analytics-category-system_resources',
  ]);
  await expect(page.getByTestId('analytics-category-system_resources')).toContainText(
    'System resource use',
  );
  const records = page.getByTestId('analytics-metric-overview-records');
  await expect(records).toContainText('Records');
  await expect(records).toContainText('Measured');
  await expect(page.getByTestId('analytics-metric-value-overview-records')).toHaveText(
    '1280 count',
  );
  await expect(page.getByTestId('analytics-metric-comparison-overview-records')).toHaveText(
    'Comparison: 1100 count',
  );
  await expect(page.getByTestId('analytics-metric-value-overview-input_tokens')).toHaveText(
    '145000 tokens',
  );
  await expect(page.getByTestId('analytics-metric-comparison-overview-input_tokens')).toHaveText(
    'Comparison: 132000 tokens',
  );

  const unknownMetric = page.getByTestId('analytics-metric-system_resources-records');
  await expect(unknownMetric).toHaveAttribute('data-label', 'unknown');
  await expect(page.getByTestId('analytics-metric-value-system_resources-records')).toHaveText(
    'Unknown',
  );
  await expect(
    page.getByTestId('analytics-metric-comparison-system_resources-records'),
  ).toHaveCount(0);
  const unknownBreakdown = page.getByTestId(
    'analytics-breakdown-system_resources-resource:worker-16',
  );
  await expect(unknownBreakdown).toHaveAttribute('data-label', 'unknown');
  await expect(unknownBreakdown.locator('.sb-an-value')).toHaveText('Unknown');
  const unknownValues = page.locator('[data-label="unknown"] .sb-an-value');
  const unknownCount = await unknownValues.count();
  expect(unknownCount).toBeGreaterThan(0);
  for (let index = 0; index < unknownCount; index += 1) {
    await expect(unknownValues.nth(index)).toHaveText('Unknown');
  }

  const systemTruncated = page.getByTestId('analytics-category-truncated-system_resources');
  await expect(systemTruncated).toHaveAttribute('data-truncated', 'true');
  await expect(systemTruncated).toContainText(
    'Showing the first 16 breakdown rows; further rows are not included.',
  );
  const overviewTruncated = page.getByTestId('analytics-category-truncated-overview');
  await expect(overviewTruncated).toHaveAttribute('data-truncated', 'false');
  await expect(overviewTruncated).toContainText(
    'Not truncated: all recorded breakdown rows are included.',
  );
  await expect(
    page.getByTestId('analytics-category-breakdown-system_resources').locator('.sb-an-breakdown'),
  ).toHaveCount(16);

  await expect(page.getByTestId('analytics-readonly-note')).toContainText(
    'Read-only analytics view',
  );
  await expect(page.getByTestId('analytics-readonly-note')).toContainText(
    'no model or network request',
  );
  await expect(page.getByTestId('analytics-readonly-note')).toContainText('carried forward');
  await expect(page.getByTestId('analytics-readonly-note')).toContainText(
    'no interactive filter, export, edit or delete control exists',
  );
  await expect(page.getByTestId('analytics-readonly-note')).toContainText('Local simulation');
  await expect(
    page.getByRole('button', {
      name: /^(filter|export|compare|drill-down|edit|delete|revoke|unlock|lock|install|activate|pause|stop|cancel|steer)\b/i,
    }),
  ).toHaveCount(0);
  for (const forbidden of [
    'Filter analytics',
    'Export analytics',
    'Compare periods',
    'Delete report',
  ]) {
    await expect(page.getByRole('button', { name: forbidden, exact: true })).toHaveCount(0);
  }
  expect(await page.evaluate(() => document.body.innerText)).not.toContain(HIDDEN_MARKER);
  expect(await page.content()).not.toContain(HIDDEN_MARKER);

  await page.getByText('Reset scenario').click();
  await expect(page.getByTestId('view-conversation')).toHaveAttribute('aria-pressed', 'true');
  await expect(page.getByTestId('thread')).toBeVisible();
});

test('analytics view supports keyboard switching, zoom and status not colour alone', async ({
  page,
}) => {
  test.setTimeout(120_000);
  expect(await tabToTestId(page, 'view-analytics')).toBe(true);
  const outline = await page.evaluate(() => {
    const style = getComputedStyle(document.activeElement!);
    return { style: style.outlineStyle, width: Number.parseFloat(style.outlineWidth) };
  });
  expect(outline.style).toBe('solid');
  expect(outline.width).toBeGreaterThanOrEqual(2);
  await page.keyboard.press('Enter');
  await expect(page.getByTestId('view-analytics')).toHaveAttribute('aria-pressed', 'true');
  await expect(page.getByTestId('analytics-view')).toBeVisible();

  const pills = page.locator('.sb-an-pill');
  const pillCount = await pills.count();
  expect(pillCount).toBeGreaterThan(0);
  for (let index = 0; index < pillCount; index += 1) {
    const pill = pills.nth(index);
    await expect(pill.locator('.ph')).toHaveCount(1);
    await expect(pill.locator('.ph')).toHaveAttribute('aria-hidden', 'true');
    await expect(pill).not.toBeEmpty();
  }
  const statusLines = page.locator('.sb-an-status');
  const statusCount = await statusLines.count();
  expect(statusCount).toBe(11);
  for (let index = 0; index < statusCount; index += 1) {
    const line = statusLines.nth(index);
    await expect(line.locator('.ph')).toHaveCount(1);
    await expect(line.locator('.ph')).toHaveAttribute('aria-hidden', 'true');
    await expect(line).not.toBeEmpty();
  }

  await page.setViewportSize({ width: 640, height: 450 });
  await page.reload();
  await expect(page.getByTestId('shell-root')).toBeVisible();
  await page.getByTestId('view-analytics').click();
  await expect(page.getByTestId('analytics-view')).toBeVisible();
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

test('analytics view passes automated accessibility in every palette and appearance', async ({
  page,
}) => {
  test.setTimeout(300_000);
  for (const family of ['relay', 'ion', 'pulsar', 'phosphor'] as const) {
    for (const appearance of ['dark', 'light'] as const) {
      await clickSetting(page, `family-${family}`);
      await clickSetting(page, `appearance-${appearance}`);
      await expect(page.getByTestId('shell-root')).toHaveAttribute('data-family', family);
      await expect(page.getByTestId('shell-root')).toHaveAttribute('data-resolved', appearance);
      await page.getByTestId('view-analytics').click();
      await settle(page);
      await expect(page.getByTestId('view-analytics')).toHaveAttribute('aria-pressed', 'true');
      const axe = await new AxeBuilder({ page })
        .withTags(['wcag2a', 'wcag2aa', 'wcag21a', 'wcag21aa', 'wcag22aa'])
        .analyze();
      expect(axe.violations, `${family}/${appearance} analytics view`).toEqual([]);
    }
  }
});

test('analytics view stays read-only and preserved across layout presets and scenario changes', async ({
  page,
}) => {
  await page.getByTestId('scenario-goal').click();
  await page.getByTestId('view-analytics').click();
  for (const preset of ['focus', 'control-center', 'workbench'] as const) {
    await page.getByTestId(`layout-preset-${preset}`).click();
    await expect(page.getByTestId('view-analytics')).toHaveAttribute('aria-pressed', 'true');
    await expect(page.getByTestId('analytics-view')).toBeVisible();
    await expect(page.getByTestId('scenario-goal')).toHaveAttribute('aria-current', 'true');
  }
  await page.getByTestId('scenario-coding').click();
  await expect(page.getByTestId('view-analytics')).toHaveAttribute('aria-pressed', 'true');
  await expect(page.getByTestId('analytics-view')).toBeVisible();
  await expect(page.getByTestId('pending-approval')).toContainText('Pending approval');
  expect(await page.evaluate(() => document.body.innerText)).not.toContain(HIDDEN_MARKER);
  await page.getByText('Reset scenario').click();
  await expect(page.getByTestId('view-conversation')).toHaveAttribute('aria-pressed', 'true');
  await expect(page.getByTestId('thread')).toBeVisible();
});

test('analytics view honours reduced motion with no active animations', async ({ page }) => {
  test.setTimeout(120_000);
  await page.emulateMedia({ reducedMotion: 'reduce' });
  await page.reload();
  await expect(page.getByTestId('shell-root')).toBeVisible();
  await expect(page.getByTestId('shell-root')).toHaveAttribute('data-reduce-motion', 'true');
  await page.getByTestId('view-analytics').click();
  await expect(page.getByTestId('analytics-view')).toBeVisible();
  await settle(page);
  const motion = await page.evaluate(() => {
    const view = document.querySelector('[data-testid="analytics-view"]');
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
