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

test('vault view renders the lock state and credential metadata read-only', async ({ page }) => {
  test.setTimeout(90_000);
  await expect(page.getByTestId('view-vault')).toHaveAttribute('aria-pressed', 'false');
  await page.getByTestId('view-vault').click();
  await expect(page.getByTestId('view-vault')).toHaveAttribute('aria-pressed', 'true');
  const view = page.getByTestId('vault-view');
  await expect(view).toBeVisible();
  await expect(page.getByTestId('thread')).toHaveCount(0);
  await expect(view.locator('button')).toHaveCount(0);

  const stateLabel = page.getByTestId('vault-state-label');
  await expect(stateLabel).toContainText('Locked');
  await expect(stateLabel).toHaveAttribute('data-vault-state', 'locked');
  await expect(page.getByTestId('vault-checked')).toHaveText(/^Checked at \d{2}:\d{2} UTC$/);
  await expect(page.getByTestId('vault-unlock-mode')).toHaveText('Unlock mode: Manual');
  await expect(page.getByTestId('vault-format')).toHaveText('Format version: 1 · Key epoch: 1');

  await expect(page.getByTestId('vault-credentials')).toContainText('Credential metadata (4)');
  const rowOrder = await page
    .locator('[data-testid^="vault-credential-cred-"]')
    .evaluateAll((nodes) => nodes.map((node) => node.getAttribute('data-testid')));
  expect(rowOrder).toEqual([
    'vault-credential-cred-anthropic-console',
    'vault-credential-cred-deepseek-api',
    'vault-credential-cred-openai-oauth',
    'vault-credential-cred-openai-work',
  ]);
  await expect(page.getByTestId('vault-credential-cred-anthropic-console')).toContainText(
    'Kind: API key',
  );
  await expect(page.getByTestId('vault-credential-cred-anthropic-console')).toContainText(
    'Expired',
  );
  await expect(page.getByTestId('vault-credential-cred-openai-oauth')).toContainText(
    'Consent granted',
  );
  await expect(page.getByTestId('vault-credential-cred-openai-work')).toContainText('Missing');
  await expect(page.getByTestId('vault-credential-cred-openai-work')).toContainText(
    'Consent pending',
  );
  await expect(page.getByTestId('vault-expiry-cred-deepseek-api')).toHaveText('No recorded expiry');
  await expect(page.getByTestId('vault-readonly-note')).toContainText('Read-only vault view');
  await expect(page.getByTestId('vault-readonly-note')).toContainText('carried forward');
  await expect(page.getByTestId('vault-readonly-note')).toContainText('Local simulation');
  await expect(
    page.getByRole('button', {
      name: /^(unlock|lock|rotate|revoke|delete|edit|approve|deny|pause|stop|cancel|steer)\b/i,
    }),
  ).toHaveCount(0);
  for (const forbidden of [
    'Unlock vault',
    'Lock vault',
    'Rotate credential',
    'Revoke credential',
  ]) {
    await expect(page.getByRole('button', { name: forbidden, exact: true })).toHaveCount(0);
  }
  expect(await page.evaluate(() => document.body.innerText)).not.toContain(HIDDEN_MARKER);
  expect(await page.content()).not.toContain(HIDDEN_MARKER);

  await page.getByText('Reset scenario').click();
  await expect(page.getByTestId('view-conversation')).toHaveAttribute('aria-pressed', 'true');
  await expect(page.getByTestId('thread')).toBeVisible();
});

test('vault view supports keyboard switching, zoom and status not colour alone', async ({
  page,
}) => {
  test.setTimeout(120_000);
  expect(await tabToTestId(page, 'view-vault')).toBe(true);
  const outline = await page.evaluate(() => {
    const style = getComputedStyle(document.activeElement!);
    return { style: style.outlineStyle, width: Number.parseFloat(style.outlineWidth) };
  });
  expect(outline.style).toBe('solid');
  expect(outline.width).toBeGreaterThanOrEqual(2);
  await page.keyboard.press('Enter');
  await expect(page.getByTestId('view-vault')).toHaveAttribute('aria-pressed', 'true');
  await expect(page.getByTestId('vault-view')).toBeVisible();

  const stateLabel = page.getByTestId('vault-state-label');
  await expect(stateLabel.locator('.ph')).toHaveCount(1);
  await expect(stateLabel.locator('.ph')).toHaveAttribute('aria-hidden', 'true');
  await expect(stateLabel).not.toBeEmpty();
  const pills = page.locator('.sb-vault-pill');
  const pillCount = await pills.count();
  expect(pillCount).toBe(4);
  for (let index = 0; index < pillCount; index += 1) {
    const pill = pills.nth(index);
    await expect(pill.locator('.ph')).toHaveCount(1);
    await expect(pill.locator('.ph')).toHaveAttribute('aria-hidden', 'true');
    await expect(pill).not.toBeEmpty();
  }

  await page.setViewportSize({ width: 640, height: 450 });
  await page.reload();
  await expect(page.getByTestId('shell-root')).toBeVisible();
  await page.getByTestId('view-vault').click();
  await expect(page.getByTestId('vault-view')).toBeVisible();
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

test('vault view passes automated accessibility in every palette and appearance', async ({
  page,
}) => {
  test.setTimeout(300_000);
  for (const family of ['relay', 'ion', 'pulsar', 'phosphor'] as const) {
    for (const appearance of ['dark', 'light'] as const) {
      await clickSetting(page, `family-${family}`);
      await clickSetting(page, `appearance-${appearance}`);
      await expect(page.getByTestId('shell-root')).toHaveAttribute('data-family', family);
      await expect(page.getByTestId('shell-root')).toHaveAttribute('data-resolved', appearance);
      await page.getByTestId('view-vault').click();
      await settle(page);
      await expect(page.getByTestId('view-vault')).toHaveAttribute('aria-pressed', 'true');
      const axe = await new AxeBuilder({ page })
        .withTags(['wcag2a', 'wcag2aa', 'wcag21a', 'wcag21aa', 'wcag22aa'])
        .analyze();
      expect(axe.violations, `${family}/${appearance} vault view`).toEqual([]);
    }
  }
});

test('vault view stays read-only and preserved across layout presets and scenario changes', async ({
  page,
}) => {
  await page.getByTestId('scenario-goal').click();
  await page.getByTestId('view-vault').click();
  for (const preset of ['focus', 'control-center', 'workbench'] as const) {
    await page.getByTestId(`layout-preset-${preset}`).click();
    await expect(page.getByTestId('view-vault')).toHaveAttribute('aria-pressed', 'true');
    await expect(page.getByTestId('vault-view')).toBeVisible();
    await expect(page.getByTestId('scenario-goal')).toHaveAttribute('aria-current', 'true');
  }
  await page.getByTestId('scenario-coding').click();
  await expect(page.getByTestId('view-vault')).toHaveAttribute('aria-pressed', 'true');
  await expect(page.getByTestId('vault-view')).toBeVisible();
  await expect(page.getByTestId('pending-approval')).toContainText('Pending approval');
  expect(await page.evaluate(() => document.body.innerText)).not.toContain(HIDDEN_MARKER);
  await page.getByText('Reset scenario').click();
  await expect(page.getByTestId('view-conversation')).toHaveAttribute('aria-pressed', 'true');
  await expect(page.getByTestId('thread')).toBeVisible();
});

test('vault view honours reduced motion with no active animations', async ({ page }) => {
  test.setTimeout(120_000);
  await page.emulateMedia({ reducedMotion: 'reduce' });
  await page.reload();
  await expect(page.getByTestId('shell-root')).toBeVisible();
  await expect(page.getByTestId('shell-root')).toHaveAttribute('data-reduce-motion', 'true');
  await page.getByTestId('view-vault').click();
  await expect(page.getByTestId('vault-view')).toBeVisible();
  await settle(page);
  const motion = await page.evaluate(() => {
    const view = document.querySelector('[data-testid="vault-view"]');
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
