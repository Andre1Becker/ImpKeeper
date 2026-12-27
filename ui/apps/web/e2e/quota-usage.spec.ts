import { expect, test } from 'playwright/test';
import AxeBuilder from '@axe-core/playwright';
import { clickSetting } from './settings';

const BASE_URL = 'http://127.0.0.1:4173';
const NOTE = 'Plan quota usage is approximate and may be imprecise.';
const FAMILIES = ['relay', 'ion', 'pulsar', 'phosphor'] as const;
const APPEARANCES = ['dark', 'light'] as const;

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

async function axeViolations(page: import('playwright/test').Page) {
  const result = await new AxeBuilder({ page })
    .withTags(['wcag2a', 'wcag2aa', 'wcag21a', 'wcag21aa', 'wcag22aa'])
    .analyze();
  return result.violations;
}

test('subscription quota usage chips switch with the account and keep API-key prices', async ({
  page,
}) => {
  const header = page.getByTestId('session-model-header');
  const chip = page.getByTestId('session-quota-chip');
  const composerChip = page.getByTestId('composer-quota-chip');
  await expect(header).toContainText('OpenAI Codex');
  await expect(header).toContainText('gpt-5-codex');
  await expect(header).toContainText('Work');
  await expect(chip).toHaveText('3% 5h used · 0.2% Weekly used');
  await expect(composerChip).toHaveText('3% 5h used · 0.2% Weekly used');
  await expect(chip).toHaveAttribute('title', NOTE);
  await expect(chip).toHaveAttribute('aria-label', /Quota usage: 3% 5h used · 0\.2% Weekly used\./);
  await expect(chip).toHaveAttribute('aria-label', /may be imprecise/);
  await expect(chip.locator('.ph')).toHaveAttribute('aria-hidden', 'true');
  await expect(page.getByTestId('session-model-price')).toHaveCount(0);
  await expect(page.getByTestId('composer-model-price')).toHaveCount(0);
  const initialText = await page.locator('body').innerText();
  expect(initialText).not.toContain('$3.00');
  expect(initialText).not.toContain('1M input');

  const detail = page.getByTestId('model-quota-detail');
  await expect(detail).toContainText('Reported · Provider-reported plan usage');
  await expect(detail).toContainText('2026-01-10 00:05 UTC');
  await expect(detail).toContainText('Reset at 2026-01-10 01:06 UTC');
  await expect(detail).toContainText(NOTE);

  const select = page.getByTestId('composer-model-select');
  await select.focus();
  await expect(select).toBeFocused();
  await page.keyboard.press('ArrowDown');
  await expect(select).toHaveValue('openai-personal');
  await expect(chip).toHaveText('92% 5h used · 100% Weekly used');
  await expect(chip).toHaveAttribute('data-quota-tone', 'exhausted');
  await expect(detail).toContainText('No reset recorded');
  await expect(page.getByTestId('session-model-price')).toHaveCount(0);

  await select.selectOption('anthropic-key');
  await expect(page.getByTestId('session-model-price')).toHaveText(
    '$3.00 / 1M input · $15.00 / 1M output',
  );
  await expect(page.getByTestId('composer-model-price')).toHaveText(
    '$3.00 / 1M input · $15.00 / 1M output',
  );
  await expect(chip).toHaveCount(0);
  await expect(composerChip).toHaveCount(0);
  await expect(page.getByTestId('quota-window-list')).toHaveCount(0);
  await expect(page.getByTestId('model-detail-price')).toHaveText(
    'Price: $3.00 / 1M input · $15.00 / 1M output',
  );
  await expect(detail).toContainText('price shown instead of plan quota usage');

  await page.getByRole('button', { name: 'Reset scenario' }).click();
  await expect(select).toHaveValue('openai-work');
  await expect(chip).toHaveText('3% 5h used · 0.2% Weekly used');
  await expect(page.getByTestId('session-model-price')).toHaveCount(0);
});

test('subscription quota usage display passes reduced motion, zoom and per-theme accessibility', async ({
  page,
}) => {
  await page.emulateMedia({ reducedMotion: 'reduce', colorScheme: 'dark' });
  await page.reload();
  const root = page.getByTestId('shell-root');
  await expect(root).toHaveAttribute('data-reduce-motion', 'true');
  await expect(page.getByTestId('session-quota-chip')).toHaveText('3% 5h used · 0.2% Weekly used');
  expect(await axeViolations(page)).toEqual([]);

  for (const family of FAMILIES) {
    for (const appearance of APPEARANCES) {
      await clickSetting(page, `family-${family}`);
      await clickSetting(page, `appearance-${appearance}`);
      await page.waitForTimeout(260);
      expect(await axeViolations(page), `${family}/${appearance}`).toEqual([]);
      await expect(page.getByTestId('session-quota-chip')).toBeVisible();
      await expect(page.getByTestId('composer-model-select')).toBeVisible();
    }
  }

  await clickSetting(page, 'family-relay');
  await clickSetting(page, 'appearance-light');
  await page.getByTestId('composer-model-select').selectOption('anthropic-key');
  expect(await axeViolations(page)).toEqual([]);
  await expect(page.getByTestId('session-model-price')).toBeVisible();

  await page.setViewportSize({ width: 640, height: 450 });
  const metrics = await page.evaluate(() => ({
    horizontalOverflow: document.documentElement.scrollWidth - document.documentElement.clientWidth,
    verticalOverflow: document.documentElement.scrollHeight - document.documentElement.clientHeight,
  }));
  expect(metrics.horizontalOverflow).toBeLessThanOrEqual(1);
  expect(metrics.verticalOverflow).toBeLessThanOrEqual(1);
  expect(await axeViolations(page)).toEqual([]);
  await expect(page.getByTestId('session-model-price')).toBeVisible();
  await page.getByTestId('composer-model-select').selectOption('openai-personal');
  expect(await axeViolations(page)).toEqual([]);
  await expect(page.getByTestId('session-quota-chip')).toHaveText('92% 5h used · 100% Weekly used');
});
