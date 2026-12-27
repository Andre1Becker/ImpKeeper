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

test('security view renders categories and recent audit entries read-only', async ({ page }) => {
  test.setTimeout(90_000);
  await expect(page.getByTestId('view-security')).toHaveAttribute('aria-pressed', 'false');
  await page.getByTestId('view-security').click();
  await expect(page.getByTestId('view-security')).toHaveAttribute('aria-pressed', 'true');
  const view = page.getByTestId('security-view');
  await expect(view).toBeVisible();
  await expect(page.getByTestId('thread')).toHaveCount(0);
  await expect(view.locator('button')).toHaveCount(0);

  await expect(page.getByTestId('security-captured')).toHaveText(/^Captured at \d\d:\d\d UTC$/);
  await expect(page.getByTestId('security-entry-count')).toHaveText('Recorded entries: 14');
  const truncatedState = page.getByTestId('security-truncated-state');
  await expect(truncatedState).toHaveAttribute('data-truncated', 'false');
  await expect(truncatedState).toContainText('Not truncated: all recorded entries are included.');
  await expect(page.getByTestId('security-redaction-note')).toHaveText(
    'Audit detail payloads are not included in this read model.',
  );

  const categoryOrder = await page
    .locator('.sb-sec-category')
    .evaluateAll((nodes) => nodes.map((node) => node.getAttribute('data-testid')));
  expect(categoryOrder).toEqual([
    'security-category-grants',
    'security-category-approvals',
    'security-category-credential_use',
    'security-category-targets',
    'security-category-authentication',
    'security-category-blocked_actions',
    'security-category-sandbox_violations',
    'security-category-browser_remote_sessions',
    'security-category-plugins_extensions',
    'security-category-transfers',
    'security-category-policy_changes',
  ]);
  const grants = page.getByTestId('security-category-grants');
  await expect(grants).toContainText('Grants (2)');
  await expect(grants.locator('.sb-sec-category-label')).toHaveText('Grants (2)');
  await expect(page.getByTestId('security-category-approvals')).toContainText('Approvals (2)');
  await expect(page.getByTestId('security-category-browser_remote_sessions')).toContainText(
    'Browser and remote sessions (2)',
  );
  await expect(page.getByTestId('security-category-empty-plugins_extensions')).toHaveText(
    'No recorded entries in this category.',
  );
  await expect(page.getByTestId('security-category-empty-transfers')).toHaveText(
    'No recorded entries in this category.',
  );

  const grantEntries = await grants
    .locator('[data-testid^="security-entry-"]')
    .evaluateAll((nodes) => nodes.map((node) => node.getAttribute('data-testid')));
  expect(grantEntries).toEqual(['security-entry-4', 'security-entry-3']);
  const grantRow = page.getByTestId('security-entry-4');
  await expect(grantRow).toContainText('#4 · Grant revoked');
  await expect(grantRow).toContainText('Actor: owner · Target: grant-provider-tidepool');
  await expect(grantRow).toContainText(/Recorded \d\d:\d\d UTC/);
  await expect(grantRow.locator('.sb-sec-pill')).toHaveAttribute('data-outcome', 'revoked');
  await expect(grantRow.locator('.sb-sec-pill')).toContainText('Revoked');
  await expect(page.getByTestId('security-entry-8')).toContainText('Denied');
  await expect(page.getByTestId('security-entry-14')).toContainText('Intent');

  await expect(page.getByTestId('security-readonly-note')).toContainText('Read-only security view');
  await expect(page.getByTestId('security-readonly-note')).toContainText('carried forward');
  await expect(page.getByTestId('security-readonly-note')).toContainText('Local simulation');
  await expect(
    page.getByRole('button', {
      name: /^(revoke|unlock|lock|export|edit|delete|install|activate|pause|stop|cancel|steer)\b/i,
    }),
  ).toHaveCount(0);
  for (const forbidden of ['Revoke session', 'Revoke grant', 'Export audit', 'Delete entry']) {
    await expect(page.getByRole('button', { name: forbidden, exact: true })).toHaveCount(0);
  }
  expect(await page.evaluate(() => document.body.innerText)).not.toContain(HIDDEN_MARKER);
  expect(await page.content()).not.toContain(HIDDEN_MARKER);

  await page.getByText('Reset scenario').click();
  await expect(page.getByTestId('view-conversation')).toHaveAttribute('aria-pressed', 'true');
  await expect(page.getByTestId('thread')).toBeVisible();
});

test('security view supports keyboard switching, zoom and status not colour alone', async ({
  page,
}) => {
  test.setTimeout(120_000);
  expect(await tabToTestId(page, 'view-security')).toBe(true);
  const outline = await page.evaluate(() => {
    const style = getComputedStyle(document.activeElement!);
    return { style: style.outlineStyle, width: Number.parseFloat(style.outlineWidth) };
  });
  expect(outline.style).toBe('solid');
  expect(outline.width).toBeGreaterThanOrEqual(2);
  await page.keyboard.press('Enter');
  await expect(page.getByTestId('view-security')).toHaveAttribute('aria-pressed', 'true');
  await expect(page.getByTestId('security-view')).toBeVisible();

  const truncatedState = page.getByTestId('security-truncated-state');
  await expect(truncatedState.locator('.ph')).toHaveCount(1);
  await expect(truncatedState.locator('.ph')).toHaveAttribute('aria-hidden', 'true');
  await expect(truncatedState).not.toBeEmpty();
  const pills = page.locator('.sb-sec-pill');
  const pillCount = await pills.count();
  expect(pillCount).toBeGreaterThan(0);
  for (let index = 0; index < pillCount; index += 1) {
    const pill = pills.nth(index);
    await expect(pill.locator('.ph')).toHaveCount(1);
    await expect(pill.locator('.ph')).toHaveAttribute('aria-hidden', 'true');
    await expect(pill).not.toBeEmpty();
  }

  await page.setViewportSize({ width: 640, height: 450 });
  await page.reload();
  await expect(page.getByTestId('shell-root')).toBeVisible();
  await page.getByTestId('view-security').click();
  await expect(page.getByTestId('security-view')).toBeVisible();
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

test('security view passes automated accessibility in every palette and appearance', async ({
  page,
}) => {
  test.setTimeout(300_000);
  for (const family of ['relay', 'ion', 'pulsar', 'phosphor'] as const) {
    for (const appearance of ['dark', 'light'] as const) {
      await clickSetting(page, `family-${family}`);
      await clickSetting(page, `appearance-${appearance}`);
      await expect(page.getByTestId('shell-root')).toHaveAttribute('data-family', family);
      await expect(page.getByTestId('shell-root')).toHaveAttribute('data-resolved', appearance);
      await page.getByTestId('view-security').click();
      await settle(page);
      await expect(page.getByTestId('view-security')).toHaveAttribute('aria-pressed', 'true');
      const axe = await new AxeBuilder({ page })
        .withTags(['wcag2a', 'wcag2aa', 'wcag21a', 'wcag21aa', 'wcag22aa'])
        .analyze();
      expect(axe.violations, `${family}/${appearance} security view`).toEqual([]);
    }
  }
});

test('security view stays read-only and preserved across layout presets and scenario changes', async ({
  page,
}) => {
  await page.getByTestId('scenario-goal').click();
  await page.getByTestId('view-security').click();
  for (const preset of ['focus', 'control-center', 'workbench'] as const) {
    await page.getByTestId(`layout-preset-${preset}`).click();
    await expect(page.getByTestId('view-security')).toHaveAttribute('aria-pressed', 'true');
    await expect(page.getByTestId('security-view')).toBeVisible();
    await expect(page.getByTestId('scenario-goal')).toHaveAttribute('aria-current', 'true');
  }
  await page.getByTestId('scenario-coding').click();
  await expect(page.getByTestId('view-security')).toHaveAttribute('aria-pressed', 'true');
  await expect(page.getByTestId('security-view')).toBeVisible();
  await expect(page.getByTestId('pending-approval')).toContainText('Pending approval');
  expect(await page.evaluate(() => document.body.innerText)).not.toContain(HIDDEN_MARKER);
  await page.getByText('Reset scenario').click();
  await expect(page.getByTestId('view-conversation')).toHaveAttribute('aria-pressed', 'true');
  await expect(page.getByTestId('thread')).toBeVisible();
});

test('security view honours reduced motion with no active animations', async ({ page }) => {
  test.setTimeout(120_000);
  await page.emulateMedia({ reducedMotion: 'reduce' });
  await page.reload();
  await expect(page.getByTestId('shell-root')).toBeVisible();
  await expect(page.getByTestId('shell-root')).toHaveAttribute('data-reduce-motion', 'true');
  await page.getByTestId('view-security').click();
  await expect(page.getByTestId('security-view')).toBeVisible();
  await settle(page);
  const motion = await page.evaluate(() => {
    const view = document.querySelector('[data-testid="security-view"]');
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
