import { expect, test } from 'playwright/test';
import AxeBuilder from '@axe-core/playwright';
import { clickSetting, closeSettings, openSettings } from './settings';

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

interface TabStop {
  tag: string;
  testid: string;
  role: string;
  label: string;
  outlineStyle: string;
  outlineWidth: string;
}

async function activeStop(page: import('playwright/test').Page): Promise<TabStop | null> {
  return await page.evaluate(() => {
    const element = document.activeElement as HTMLElement | null;
    if (!element || element === document.body) {
      return null;
    }
    const style = getComputedStyle(element);
    return {
      tag: element.tagName,
      testid: element.getAttribute('data-testid') ?? '',
      role: element.getAttribute('role') ?? '',
      label:
        element.getAttribute('aria-label') ??
        (element.textContent ?? '').trim().replace(/\s+/g, ' ').slice(0, 80),
      outlineStyle: style.outlineStyle,
      outlineWidth: style.outlineWidth,
    };
  });
}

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

test('keyboard-only walkthrough reaches every shell action with visible focus', async ({
  page,
}) => {
  test.setTimeout(90_000);
  await page.keyboard.press('Tab');
  const first = await activeStop(page);
  expect(first?.tag).toBe('A');
  expect(first?.label).toBe('Skip to conversation');
  await page.keyboard.press('Enter');
  await expect(page.locator('#conversation')).toBeFocused();

  await page.reload();
  await expect(page.getByTestId('shell-root')).toBeVisible();
  const stops: TabStop[] = [];
  for (let index = 0; index < 200; index += 1) {
    await page.keyboard.press('Tab');
    const stop = await activeStop(page);
    if (!stop) {
      continue;
    }
    if (stops.length > 0 && stop.tag === stops[0]!.tag && stop.testid === stops[0]!.testid) {
      break;
    }
    stops.push(stop);
  }
  expect(stops.length).toBeGreaterThanOrEqual(40);
  for (const stop of stops) {
    expect(stop.outlineStyle, `${stop.testid} outline style`).toBe('solid');
    expect(
      Number.parseFloat(stop.outlineWidth),
      `${stop.testid} outline width`,
    ).toBeGreaterThanOrEqual(2);
  }
  const byKey = new Set(stops.map((stop) => `${stop.testid}|${stop.role}|${stop.label}`));
  const requiredTestIds = [
    'layout-preset-workbench',
    'view-conversation',
    'view-list',
    'view-board',
    'view-timeline',
    'view-graph',
    'view-agents',
    'view-goals',
    'view-knowledge',
    'view-vault',
    'view-extensions',
    'view-security',
    'view-analytics',
    'view-scheduler',
    'view-optimization',
    'layout-preset-focus',
    'layout-preset-control-center',
    'open-palette',
    'toggle-left',
    'toggle-right',
    'scenario-question',
    'scenario-coding',
    'scenario-goal',
    'task-task-cache-question',
    'search-input',
    'replay-probe-from-start',
    'replay-probe-saved',
    'replay-probe-tampered',
    'replay-probe-cross-project',
    'replay-probe-cross-task',
    'replay-probe-malformed',
    'replay-probe-future',
    'replay-probe-resync',
    'open-settings',
  ];
  for (const testId of requiredTestIds) {
    expect(
      stops.some((stop) => stop.testid === testId),
      `keyboard reachable: ${testId}`,
    ).toBe(true);
  }
  expect(stops.filter((stop) => stop.role === 'separator')).toHaveLength(2);
  expect(byKey.size).toBeGreaterThanOrEqual(requiredTestIds.length);
  expect(stops.some((stop) => stop.label === 'Reset scenario')).toBe(true);

  // Every moved preference is reachable by keyboard inside the Settings window.
  for (const [tab, ids] of [
    [
      'appearance',
      [
        ...['relay', 'ion', 'pulsar', 'phosphor'].map((family) => `family-${family}`),
        'appearance-dark',
        'appearance-light',
        'appearance-system',
        'accent-input',
        'accent-apply',
        'accent-clear',
      ],
    ],
    ['motion', ['motion-expressive', 'motion-calm', 'reduce-motion-sim']],
    [
      'layout',
      [
        'settings-reset-layout',
        'layout-visible-projectList',
        'layout-visible-inspector',
        'layout-visible-activity',
      ],
    ],
    [
      'shortcuts',
      ['palette', 'toggleSidebar', 'toggleInspector', 'search', 'resetLayout'].map(
        (action) => `shortcut-input-${action}`,
      ),
    ],
  ] as const) {
    await openSettings(page, tab);
    for (const testId of ids) {
      expect(await tabToTestId(page, testId), `keyboard reachable: ${testId}`).toBe(true);
      const stop = await activeStop(page);
      expect(stop?.outlineStyle, `${testId} outline style`).toBe('solid');
    }
  }
  await expect(page.getByRole('button', { name: 'Restore default shortcuts' })).toBeVisible();
  await page.keyboard.press('Escape');
  await expect(page.getByTestId('open-settings')).toBeFocused();

  await page.reload();
  await expect(page.getByTestId('shell-root')).toBeVisible();
  expect(await tabToTestId(page, 'open-palette')).toBe(true);
  await page.keyboard.press('Enter');
  const dialog = page.getByRole('dialog', { name: 'Command palette' });
  await expect(dialog).toBeVisible();
  await expect(dialog.getByLabel('Filter commands')).toBeFocused();
  await page.keyboard.press('Escape');
  await expect(dialog).toBeHidden();
  await expect(page.getByTestId('open-palette')).toBeFocused();

  await page.reload();
  await expect(page.getByTestId('shell-root')).toBeVisible();
  expect(await tabToTestId(page, 'layout-preset-focus')).toBe(true);
  await page.keyboard.press('Enter');
  await expect(page.getByTestId('shell-root')).toHaveAttribute('data-layout', 'focus');

  await page.reload();
  await expect(page.getByTestId('shell-root')).toBeVisible();
  expect(await tabToTestId(page, 'open-settings')).toBe(true);
  await page.keyboard.press('Enter');
  expect(await tabToTestId(page, 'family-ion')).toBe(true);
  await page.keyboard.press('Enter');
  await expect(page.getByTestId('shell-root')).toHaveAttribute('data-family', 'ion');
  await page.reload();
  await expect(page.getByTestId('shell-root')).toBeVisible();
  expect(await tabToTestId(page, 'open-settings')).toBe(true);
  await page.keyboard.press('Enter');
  expect(await tabToTestId(page, 'appearance-light')).toBe(true);
  await page.keyboard.press('Enter');
  await expect(page.getByTestId('shell-root')).toHaveAttribute('data-resolved', 'light');

  await page.reload();
  await expect(page.getByTestId('shell-root')).toBeVisible();
  expect(await tabToTestId(page, 'scenario-coding')).toBe(true);
  await page.keyboard.press('Enter');
  await expect(page.getByTestId('scenario-coding')).toHaveAttribute('aria-current', 'true');
  expect(await tabToTestId(page, 'replay-probe-saved')).toBe(true);
  await page.keyboard.press('Enter');
  await expect(page.getByTestId('replay-success')).toContainText('3 events');
  expect(await page.evaluate(() => document.activeElement?.getAttribute('data-testid'))).toBe(
    'replay-probe-saved',
  );

  await page.reload();
  await expect(page.getByTestId('shell-root')).toBeVisible();
  expect(await tabToTestId(page, 'view-board')).toBe(true);
  await page.keyboard.press('Enter');
  await expect(page.getByTestId('view-board')).toHaveAttribute('aria-pressed', 'true');
  await expect(page.getByTestId('task-view-board')).toBeVisible();

  await page.reload();
  await expect(page.getByTestId('shell-root')).toBeVisible();
  expect(await tabToTestId(page, 'view-graph')).toBe(true);
  await page.keyboard.press('Enter');
  await expect(page.getByTestId('view-graph')).toHaveAttribute('aria-pressed', 'true');
  await expect(page.getByTestId('task-view-graph')).toBeVisible();

  await page.reload();
  await expect(page.getByTestId('shell-root')).toBeVisible();
  expect(await tabToTestId(page, 'view-knowledge')).toBe(true);
  await page.keyboard.press('Enter');
  await expect(page.getByTestId('view-knowledge')).toHaveAttribute('aria-pressed', 'true');
  await expect(page.getByTestId('knowledge-view')).toBeVisible();

  await page.reload();
  await expect(page.getByTestId('shell-root')).toBeVisible();
  expect(await tabToTestId(page, 'view-vault')).toBe(true);
  await page.keyboard.press('Enter');
  await expect(page.getByTestId('view-vault')).toHaveAttribute('aria-pressed', 'true');
  await expect(page.getByTestId('vault-view')).toBeVisible();

  await page.reload();
  await expect(page.getByTestId('shell-root')).toBeVisible();
  expect(await tabToTestId(page, 'view-extensions')).toBe(true);
  await page.keyboard.press('Enter');
  await expect(page.getByTestId('view-extensions')).toHaveAttribute('aria-pressed', 'true');
  await expect(page.getByTestId('extension-view')).toBeVisible();

  await page.reload();
  await expect(page.getByTestId('shell-root')).toBeVisible();
  expect(await tabToTestId(page, 'view-security')).toBe(true);
  await page.keyboard.press('Enter');
  await expect(page.getByTestId('view-security')).toHaveAttribute('aria-pressed', 'true');
  await expect(page.getByTestId('security-view')).toBeVisible();

  await page.reload();
  await expect(page.getByTestId('shell-root')).toBeVisible();
  expect(await tabToTestId(page, 'view-analytics')).toBe(true);
  await page.keyboard.press('Enter');
  await expect(page.getByTestId('view-analytics')).toHaveAttribute('aria-pressed', 'true');
  await expect(page.getByTestId('analytics-view')).toBeVisible();

  await page.reload();
  await expect(page.getByTestId('shell-root')).toBeVisible();
  expect(await tabToTestId(page, 'view-scheduler')).toBe(true);
  await page.keyboard.press('Enter');
  await expect(page.getByTestId('view-scheduler')).toHaveAttribute('aria-pressed', 'true');
  await expect(page.getByTestId('scheduler-view')).toBeVisible();

  await page.reload();
  await expect(page.getByTestId('shell-root')).toBeVisible();
  expect(await tabToTestId(page, 'view-optimization')).toBe(true);
  await page.keyboard.press('Enter');
  await expect(page.getByTestId('view-optimization')).toHaveAttribute('aria-pressed', 'true');
  await expect(page.getByTestId('optimization-view')).toBeVisible();
});

test('screen-reader announcements are grouped per change and never per event or token', async ({
  page,
}) => {
  await page.evaluate(() => {
    const store = { mutations: [] as { count: number; types: string[]; text: string }[] };
    (
      window as unknown as { __announcementMutations: typeof store.mutations }
    ).__announcementMutations = store.mutations;
    const target = document.querySelector('[data-testid="activity-announcement"]');
    if (!target) {
      throw new Error('missing activity announcement');
    }
    const observer = new MutationObserver((records) => {
      store.mutations.push({
        count: records.length,
        types: records.map((record) => record.type),
        text: target.textContent ?? '',
      });
    });
    observer.observe(target, { subtree: true, childList: true, characterData: true });
  });

  await page.getByTestId('scenario-coding').click();
  await expect(page.getByTestId('activity-announcement')).toContainText('Activity updated');
  await settle(page);
  const mutations = await page.evaluate(
    () =>
      (window as unknown as { __announcementMutations: { count: number; types: string[] }[] })
        .__announcementMutations,
  );
  expect(mutations).toHaveLength(1);
  expect(mutations[0]!.count).toBe(1);
  expect(mutations[0]!.types).toEqual(['characterData']);

  const itemCount = await page.locator('.sb-activity-item').count();
  const groupCount = await page.locator('.sb-activity-group').count();
  expect(itemCount).toBeGreaterThan(1);
  const announcement = await page.getByTestId('activity-announcement').textContent();
  expect(announcement).toContain(
    `Activity updated: ${itemCount} recorded events in ${groupCount} tasks.`,
  );
  expect(await page.locator('.sb-activity [role="status"]').count()).toBe(1);
  expect(await page.locator('.sb-activity [aria-live]').count()).toBe(1);
  expect(
    await page.locator('.sb-activity-item [role="status"], .sb-activity-item [aria-live]').count(),
  ).toBe(0);

  await page.evaluate(() => {
    (
      window as unknown as { __announcementMutations: { count: number; types: string[] }[] }
    ).__announcementMutations.length = 0;
  });
  await page.getByTestId('search-input').fill('Shorten');
  await settle(page);
  expect(
    await page.evaluate(
      () =>
        (window as unknown as { __announcementMutations: { count: number; types: string[] }[] })
          .__announcementMutations,
    ),
  ).toEqual([]);
  await page.getByTestId('search-input').fill('');

  expect(await page.evaluate(() => document.body.innerText)).not.toContain(HIDDEN_MARKER);
  expect(await page.content()).not.toContain(HIDDEN_MARKER);
});

test('200 percent zoom keeps the shell usable without horizontal overflow', async ({ page }) => {
  // Browser zoom at 200 % halves the CSS viewport: 1280 × 900 -> 640 × 450 CSS px.
  await page.setViewportSize({ width: 640, height: 450 });
  await page.reload();
  await expect(page.getByTestId('shell-root')).toBeVisible();
  const metrics = await page.evaluate(() => {
    const status = document.querySelector('[data-testid="status-bar"]')?.getBoundingClientRect();
    const main = document.querySelector('.sb-main')?.getBoundingClientRect();
    return {
      horizontalOverflow:
        document.documentElement.scrollWidth - document.documentElement.clientWidth,
      verticalOverflow:
        document.documentElement.scrollHeight - document.documentElement.clientHeight,
      viewportHeight: window.innerHeight,
      statusHeight: status?.height ?? 0,
      statusBottom: status?.bottom ?? 0,
      mainHeight: main?.height ?? 0,
    };
  });
  expect(metrics.horizontalOverflow).toBeLessThanOrEqual(1);
  expect(metrics.verticalOverflow).toBeLessThanOrEqual(1);
  expect(metrics.statusHeight).toBeGreaterThan(0);
  expect(metrics.statusBottom).toBeLessThanOrEqual(metrics.viewportHeight + 1);
  expect(metrics.mainHeight).toBeGreaterThan(50);

  await page.getByTestId('scenario-coding').click();
  await expect(page.getByTestId('pending-approval')).toContainText('Pending approval');
  await page.getByTestId('open-palette').click();
  await expect(page.getByRole('dialog', { name: 'Command palette' })).toBeVisible();
  await page.keyboard.press('Escape');
  await expect(page.getByRole('dialog', { name: 'Command palette' })).toBeHidden();

  for (const view of ['list', 'board', 'timeline', 'graph', 'agents', 'goals'] as const) {
    await page.getByTestId(`view-${view}`).click();
    await expect(page.getByTestId(`task-view-${view}`)).toBeVisible();
    const viewMetrics = await page.evaluate(() => ({
      horizontalOverflow:
        document.documentElement.scrollWidth - document.documentElement.clientWidth,
      verticalOverflow:
        document.documentElement.scrollHeight - document.documentElement.clientHeight,
    }));
    expect(viewMetrics.horizontalOverflow, `${view} view horizontal overflow`).toBeLessThanOrEqual(
      1,
    );
    expect(viewMetrics.verticalOverflow, `${view} view vertical overflow`).toBeLessThanOrEqual(1);
    const viewAxe = await new AxeBuilder({ page })
      .withTags(['wcag2a', 'wcag2aa', 'wcag21a', 'wcag21aa', 'wcag22aa'])
      .analyze();
    expect(viewAxe.violations, `${view} view axe`).toEqual([]);
  }
  await page.getByTestId('view-knowledge').click();
  await expect(page.getByTestId('knowledge-view')).toBeVisible();
  const knowledgeMetrics = await page.evaluate(() => ({
    horizontalOverflow: document.documentElement.scrollWidth - document.documentElement.clientWidth,
    verticalOverflow: document.documentElement.scrollHeight - document.documentElement.clientHeight,
  }));
  expect(
    knowledgeMetrics.horizontalOverflow,
    'knowledge view horizontal overflow',
  ).toBeLessThanOrEqual(1);
  expect(knowledgeMetrics.verticalOverflow, 'knowledge view vertical overflow').toBeLessThanOrEqual(
    1,
  );
  const knowledgeAxe = await new AxeBuilder({ page })
    .withTags(['wcag2a', 'wcag2aa', 'wcag21a', 'wcag21aa', 'wcag22aa'])
    .analyze();
  expect(knowledgeAxe.violations, 'knowledge view axe at 200 percent zoom').toEqual([]);
  await page.getByTestId('view-vault').click();
  await expect(page.getByTestId('vault-view')).toBeVisible();
  const vaultMetrics = await page.evaluate(() => ({
    horizontalOverflow: document.documentElement.scrollWidth - document.documentElement.clientWidth,
    verticalOverflow: document.documentElement.scrollHeight - document.documentElement.clientHeight,
  }));
  expect(vaultMetrics.horizontalOverflow, 'vault view horizontal overflow').toBeLessThanOrEqual(1);
  expect(vaultMetrics.verticalOverflow, 'vault view vertical overflow').toBeLessThanOrEqual(1);
  const vaultAxe = await new AxeBuilder({ page })
    .withTags(['wcag2a', 'wcag2aa', 'wcag21a', 'wcag21aa', 'wcag22aa'])
    .analyze();
  expect(vaultAxe.violations, 'vault view axe at 200 percent zoom').toEqual([]);
  await page.getByTestId('view-extensions').click();
  await expect(page.getByTestId('extension-view')).toBeVisible();
  const extensionMetrics = await page.evaluate(() => ({
    horizontalOverflow: document.documentElement.scrollWidth - document.documentElement.clientWidth,
    verticalOverflow: document.documentElement.scrollHeight - document.documentElement.clientHeight,
  }));
  expect(
    extensionMetrics.horizontalOverflow,
    'extension view horizontal overflow',
  ).toBeLessThanOrEqual(1);
  expect(extensionMetrics.verticalOverflow, 'extension view vertical overflow').toBeLessThanOrEqual(
    1,
  );
  const extensionAxe = await new AxeBuilder({ page })
    .withTags(['wcag2a', 'wcag2aa', 'wcag21a', 'wcag21aa', 'wcag22aa'])
    .analyze();
  expect(extensionAxe.violations, 'extension view axe at 200 percent zoom').toEqual([]);
  await page.getByTestId('view-security').click();
  await expect(page.getByTestId('security-view')).toBeVisible();
  const securityMetrics = await page.evaluate(() => ({
    horizontalOverflow: document.documentElement.scrollWidth - document.documentElement.clientWidth,
    verticalOverflow: document.documentElement.scrollHeight - document.documentElement.clientHeight,
  }));
  expect(
    securityMetrics.horizontalOverflow,
    'security view horizontal overflow',
  ).toBeLessThanOrEqual(1);
  expect(securityMetrics.verticalOverflow, 'security view vertical overflow').toBeLessThanOrEqual(
    1,
  );
  const securityAxe = await new AxeBuilder({ page })
    .withTags(['wcag2a', 'wcag2aa', 'wcag21a', 'wcag21aa', 'wcag22aa'])
    .analyze();
  expect(securityAxe.violations, 'security view axe at 200 percent zoom').toEqual([]);
  await page.getByTestId('view-analytics').click();
  await expect(page.getByTestId('analytics-view')).toBeVisible();
  const analyticsMetrics = await page.evaluate(() => ({
    horizontalOverflow: document.documentElement.scrollWidth - document.documentElement.clientWidth,
    verticalOverflow: document.documentElement.scrollHeight - document.documentElement.clientHeight,
  }));
  expect(
    analyticsMetrics.horizontalOverflow,
    'analytics view horizontal overflow',
  ).toBeLessThanOrEqual(1);
  expect(analyticsMetrics.verticalOverflow, 'analytics view vertical overflow').toBeLessThanOrEqual(
    1,
  );
  const analyticsAxe = await new AxeBuilder({ page })
    .withTags(['wcag2a', 'wcag2aa', 'wcag21a', 'wcag21aa', 'wcag22aa'])
    .analyze();
  expect(analyticsAxe.violations, 'analytics view axe at 200 percent zoom').toEqual([]);
  await page.getByTestId('view-scheduler').click();
  await expect(page.getByTestId('scheduler-view')).toBeVisible();
  const schedulerMetrics = await page.evaluate(() => ({
    horizontalOverflow: document.documentElement.scrollWidth - document.documentElement.clientWidth,
    verticalOverflow: document.documentElement.scrollHeight - document.documentElement.clientHeight,
  }));
  expect(
    schedulerMetrics.horizontalOverflow,
    'scheduler view horizontal overflow',
  ).toBeLessThanOrEqual(1);
  expect(schedulerMetrics.verticalOverflow, 'scheduler view vertical overflow').toBeLessThanOrEqual(
    1,
  );
  const schedulerAxe = await new AxeBuilder({ page })
    .withTags(['wcag2a', 'wcag2aa', 'wcag21a', 'wcag21aa', 'wcag22aa'])
    .analyze();
  expect(schedulerAxe.violations, 'scheduler view axe at 200 percent zoom').toEqual([]);
  await page.getByTestId('view-optimization').click();
  await expect(page.getByTestId('optimization-view')).toBeVisible();
  const optimizationMetrics = await page.evaluate(() => ({
    horizontalOverflow: document.documentElement.scrollWidth - document.documentElement.clientWidth,
    verticalOverflow: document.documentElement.scrollHeight - document.documentElement.clientHeight,
  }));
  expect(
    optimizationMetrics.horizontalOverflow,
    'optimization view horizontal overflow',
  ).toBeLessThanOrEqual(1);
  expect(
    optimizationMetrics.verticalOverflow,
    'optimization view vertical overflow',
  ).toBeLessThanOrEqual(1);
  const optimizationAxe = await new AxeBuilder({ page })
    .withTags(['wcag2a', 'wcag2aa', 'wcag21a', 'wcag21aa', 'wcag22aa'])
    .analyze();
  expect(optimizationAxe.violations, 'optimization view axe at 200 percent zoom').toEqual([]);
  await page.getByTestId('scenario-eta').click();
  for (const view of ['list', 'board', 'timeline'] as const) {
    await page.getByTestId(`view-${view}`).click();
    await page.getByTestId('task-task-eta-deadline').click();
    await expect(page.getByTestId('eta-primary')).toBeVisible();
    const etaMetrics = await page.evaluate(() => ({
      horizontalOverflow:
        document.documentElement.scrollWidth - document.documentElement.clientWidth,
      verticalOverflow:
        document.documentElement.scrollHeight - document.documentElement.clientHeight,
    }));
    expect(etaMetrics.horizontalOverflow, `ETA ${view} horizontal overflow`).toBeLessThanOrEqual(1);
    expect(etaMetrics.verticalOverflow, `ETA ${view} vertical overflow`).toBeLessThanOrEqual(1);
    const etaAxe = await new AxeBuilder({ page })
      .withTags(['wcag2a', 'wcag2aa', 'wcag21a', 'wcag21aa', 'wcag22aa'])
      .analyze();
    expect(etaAxe.violations, `ETA ${view} axe at 200 percent zoom`).toEqual([]);
  }
  await page.getByTestId('view-conversation').click();

  const axe = await new AxeBuilder({ page })
    .withTags(['wcag2a', 'wcag2aa', 'wcag21a', 'wcag21aa', 'wcag22aa'])
    .analyze();
  expect(axe.violations).toEqual([]);
});

interface ContrastFailure {
  theme: string;
  kind: 'text' | 'boundary';
  selector: string;
  ratio: number;
  minimum: number;
  text: string;
}

interface ContrastAuditResult {
  failures: ContrastFailure[];
  sampled: Record<string, number>;
}

const TEXT_CONTRAST_SELECTORS = [
  '.sb-conv-title',
  '.sb-conv-kicker',
  '.sb-thread .sb-message p',
  '.sb-message-role',
  '.sb-activity-label',
  '.sb-activity-detail',
  '.sb-pill-label',
  '.sb-muted-note',
  '.sb-readonly-note',
  '.sb-sb-item',
  '.sb-card p',
  '.sb-scenario-title',
  '.sb-scenario-sub',
  '.sb-task-title',
  '.sb-panel h2',
  '.sb-panel h3',
  '.sb-banner',
  '.sb-error-note',
  '.sb-model-provider',
  '.sb-model-name',
  '.sb-model-account',
  '.sb-model-route-class',
  '.sb-quota-text',
  '.sb-quota-window-value',
  '.sb-quota-window-status',
  '.sb-quota-facts dt',
  '.sb-quota-facts dd',
];

const BOUNDARY_CONTRAST_SELECTORS = [
  '.sb-search',
  '.sb-input',
  '.sb-seg',
  '.sb-palette-switch',
  '.sb-ghost-btn',
  '.sb-primary-btn',
];

const MODEL_QUOTA_SUBSCRIPTION_CONTRAST_SELECTORS = [
  '.sb-composer-model .sb-field-label',
  '.sb-quota-window--current .sb-quota-window-value',
  '.sb-quota-window--stale .sb-quota-window-value',
  '.sb-quota-window--expired .sb-quota-window-value',
  '.sb-quota-window--unknown .sb-quota-window-value',
];
const MODEL_QUOTA_PRICE_CONTRAST_SELECTORS = ['.sb-model-price', '.sb-model-price-line'];

const DEPENDENCY_CONTRAST_SELECTORS = ['.sb-dep-state'];

const ETA_CONTRAST_SELECTORS = [
  '.sb-eta-line',
  '.sb-eta-reset',
  '.sb-eta-primary',
  '.sb-eta-relative',
  '.sb-eta-facts dt',
  '.sb-eta-facts dd',
  '.sb-eta-hint',
];

const VIEW_CONTRAST_SELECTORS = {
  list: ['.sb-view-row .sb-task-title', '.sb-task-detail-title'],
  board: ['.sb-board-col h3', '.sb-task-detail-title'],
  timeline: ['.sb-timeline-span', '.sb-timeline-latest', '.sb-task-detail-title'],
} as const;

const KNOWLEDGE_CONTRAST_SELECTORS = [
  '.sb-kn-status',
  '.sb-kn-pill',
  '.sb-kn-entry .sb-task-title',
  '.sb-kn-layer h4',
] as const;

const VAULT_CONTRAST_SELECTORS = [
  '.sb-vault-status',
  '.sb-vault-pill',
  '.sb-vault-credential .sb-task-title',
  '.sb-vault-section h4',
] as const;

const EXTENSION_CONTRAST_SELECTORS = [
  '.sb-ext-status',
  '.sb-ext-pill',
  '.sb-extension .sb-task-title',
  '.sb-ext-section h4',
] as const;

const SECURITY_CONTRAST_SELECTORS = [
  '.sb-sec-status',
  '.sb-sec-pill',
  '.sb-sec-entry .sb-task-title',
  '.sb-sec-section h4',
] as const;

const ANALYTICS_CONTRAST_SELECTORS = [
  '.sb-an-status',
  '.sb-an-pill',
  '.sb-an-metric .sb-task-title',
  '.sb-an-section h4',
] as const;

const SCHEDULER_CONTRAST_SELECTORS = [
  '.sb-sc-status',
  '.sb-sc-status[data-truncated="true"]',
  '.sb-sc-status[data-truncated="false"]',
  '.sb-sc-pill',
  '.sb-sc-trigger .sb-task-title',
  '.sb-sc-section h4',
] as const;

const OPTIMIZATION_CONTRAST_SELECTORS = [
  '.sb-opt-status',
  '.sb-opt-status[data-truncated="false"]',
  '.sb-opt-mode',
  '.sb-opt-pill',
  '.sb-opt-proposal .sb-task-title',
  '.sb-opt-section h4',
] as const;

const ORCHESTRATOR_CONTRAST_SELECTORS = {
  graph: [
    '.sb-graph-layer h4',
    '.sb-graph-endpoint code',
    '.sb-dep-state',
    '.sb-task-detail-title',
  ],
  agents: ['.sb-agent h4', '.sb-agent .sb-task-title', '.sb-task-detail-title'],
  goals: [
    '.sb-goal-state',
    '.sb-goal-head .sb-conv-kicker',
    '.sb-goal-head h3',
    '.sb-task-detail-title',
  ],
} as const;

const OFFICE_CONTRAST_SELECTORS = [
  '.sb-office-floor',
  '.sb-office-worker-id',
  '.sb-office-state',
  '.sb-office-bubble',
  '.sb-office-drink',
  '.sb-office-laptop',
  '.sb-office-ambient',
  '.sb-office-waiting-count',
  '.sb-office-desk-label',
  '.sb-office-task code',
  '.sb-office-panel > h4',
  '.sb-office-motion-state',
  '.sb-office-replay-status',
  '.sb-worker-facts dt',
  '.sb-worker-facts dd',
] as const;

const ACHIEVEMENTS_SHARED_CONTRAST_SELECTORS = ['.sb-profile-btn', '.sb-profile-unseen'] as const;

const ACHIEVEMENTS_TOAST_CONTRAST_SELECTORS = ['.sb-toast', '.sb-toast-list'] as const;

const ACHIEVEMENTS_MENU_CONTRAST_SELECTORS = ['.sb-profile-id', '.sb-profile-summary'] as const;

const ACHIEVEMENTS_PAGE_CONTRAST_SELECTORS = [
  '.sb-achievements-summary',
  '.sb-achievement-name',
  '.sb-achievement-state',
  '.sb-achievement-meta',
  '.sb-achievement-progress',
  '.sb-achievements-interactions h3',
  '.sb-interaction-seq',
  '.sb-interaction-kind',
  '.sb-interaction-detail',
] as const;

const ACHIEVEMENTS_MENU_BOUNDARY_SELECTORS = [
  '.sb-profile-btn',
  '.sb-profile-menu .sb-primary-btn',
  '.sb-profile-menu .sb-ghost-btn',
] as const;

const ACHIEVEMENTS_PAGE_BOUNDARY_SELECTORS = [
  '.sb-profile-btn',
  '.sb-achievements .sb-ghost-btn',
] as const;

async function auditRenderedContrast(
  page: import('playwright/test').Page,
  theme: string,
  selectors: { text?: string[]; boundary?: string[] } = {},
): Promise<ContrastAuditResult> {
  return await page.evaluate(
    ({ themeName, textSelectors, boundarySelectors }) => {
      function parse(color: string) {
        const match =
          /^rgba?\(\s*([\d.]+)[,\s]+([\d.]+)[,\s]+([\d.]+)(?:[,/\s]+([\d.]+))?\s*\)$/.exec(
            color.trim(),
          );
        if (!match) {
          return null;
        }
        return {
          r: Number(match[1]),
          g: Number(match[2]),
          b: Number(match[3]),
          a: match[4] === undefined ? 1 : Number(match[4]),
        };
      }
      type Colour = { r: number; g: number; b: number; a: number };
      function overlay(top: Colour, bottom: Colour): Colour {
        const alpha = top.a + bottom.a * (1 - top.a);
        if (alpha === 0) {
          return { r: 0, g: 0, b: 0, a: 0 };
        }
        return {
          r: (top.r * top.a + bottom.r * bottom.a * (1 - top.a)) / alpha,
          g: (top.g * top.a + bottom.g * bottom.a * (1 - top.a)) / alpha,
          b: (top.b * top.a + bottom.b * bottom.a * (1 - top.a)) / alpha,
          a: alpha,
        };
      }
      function backdropFor(element: Element): Colour {
        const layers: Colour[] = [];
        let node: Element | null = element;
        while (node) {
          const style = getComputedStyle(node);
          const colour = parse(style.backgroundColor);
          if (colour && colour.a > 0) {
            layers.push(colour);
          }
          if (colour && colour.a >= 1) {
            break;
          }
          node = node.parentElement;
        }
        let result: Colour = { r: 255, g: 255, b: 255, a: 1 };
        for (let index = layers.length - 1; index >= 0; index -= 1) {
          result = overlay(layers[index]!, result);
        }
        return result;
      }
      function linear(channel: number): number {
        const value = channel / 255;
        return value <= 0.03928 ? value / 12.92 : Math.pow((value + 0.055) / 1.055, 2.4);
      }
      function luminance(colour: Colour): number {
        return 0.2126 * linear(colour.r) + 0.7152 * linear(colour.g) + 0.0722 * linear(colour.b);
      }
      function ratio(first: Colour, second: Colour): number {
        const a = luminance(first);
        const b = luminance(second);
        return (Math.max(a, b) + 0.05) / (Math.min(a, b) + 0.05);
      }
      function visible(element: Element): boolean {
        const rect = element.getBoundingClientRect();
        if (rect.width === 0 || rect.height === 0) {
          return false;
        }
        const style = getComputedStyle(element);
        return (
          style.visibility !== 'hidden' &&
          style.display !== 'none' &&
          Number.parseFloat(style.opacity) > 0
        );
      }
      const failures: {
        theme: string;
        kind: 'text' | 'boundary';
        selector: string;
        ratio: number;
        minimum: number;
        text: string;
      }[] = [];
      const sampled: Record<string, number> = {};
      const sample = (selector: string) => {
        sampled[selector] = (sampled[selector] ?? 0) + 1;
      };

      for (const selector of textSelectors) {
        for (const element of document.querySelectorAll(selector)) {
          if (!visible(element)) {
            continue;
          }
          const text = (element.textContent ?? '').trim();
          if (!text) {
            continue;
          }
          const style = getComputedStyle(element);
          const foreground = parse(style.color);
          if (!foreground) {
            failures.push({
              theme: themeName,
              kind: 'text',
              selector,
              ratio: 0,
              minimum: 4.5,
              text: 'unparseable-colour',
            });
            continue;
          }
          sample(selector);
          const background = backdropFor(element);
          const opaqueForeground = overlay(foreground, background);
          const fontSize = Number.parseFloat(style.fontSize);
          const fontWeight = Number.parseInt(style.fontWeight, 10) || 400;
          const large = fontSize >= 24 || (fontSize >= 18.66 && fontWeight >= 700);
          const minimum = large ? 3 : 4.5;
          const measured = ratio(opaqueForeground, background);
          if (measured < minimum) {
            failures.push({
              theme: themeName,
              kind: 'text',
              selector,
              ratio: Number(measured.toFixed(2)),
              minimum,
              text: text.slice(0, 40),
            });
          }
        }
      }

      for (const selector of boundarySelectors) {
        for (const element of document.querySelectorAll(selector)) {
          if (!visible(element) || (element as HTMLButtonElement).disabled) {
            continue;
          }
          const style = getComputedStyle(element);
          const width = Number.parseFloat(style.borderTopWidth) || 0;
          if (width <= 0) {
            continue;
          }
          const border = parse(style.borderTopColor);
          if (!border) {
            failures.push({
              theme: themeName,
              kind: 'boundary',
              selector,
              ratio: 0,
              minimum: 3,
              text: 'unparseable-colour',
            });
            continue;
          }
          if (border.a === 0) {
            continue;
          }
          sample(selector);
          const ownStyle = parse(style.backgroundColor);
          const hasOwnFill = ownStyle !== null && ownStyle.a >= 1;
          const ownBackground = backdropFor(element);
          const parentBackground = backdropFor(element.parentElement ?? element);
          const paintedBorder = overlay(border, ownBackground);
          const minimum = 3;
          const sameAsFill =
            hasOwnFill &&
            Math.abs(paintedBorder.r - ownBackground.r) <= 1 &&
            Math.abs(paintedBorder.g - ownBackground.g) <= 1 &&
            Math.abs(paintedBorder.b - ownBackground.b) <= 1;
          const measured = !hasOwnFill
            ? ratio(paintedBorder, parentBackground)
            : sameAsFill
              ? ratio(ownBackground, parentBackground)
              : Math.min(
                  ratio(paintedBorder, ownBackground),
                  ratio(paintedBorder, parentBackground),
                );
          if (measured < minimum) {
            failures.push({
              theme: themeName,
              kind: 'boundary',
              selector,
              ratio: Number(measured.toFixed(2)),
              minimum,
              text: '',
            });
          }
        }
      }
      return { failures, sampled };
    },
    {
      themeName: theme,
      textSelectors: selectors.text ?? TEXT_CONTRAST_SELECTORS,
      boundarySelectors: selectors.boundary ?? BOUNDARY_CONTRAST_SELECTORS,
    },
  );
}

test('computed text and control-boundary contrast passes in both appearances across every palette', async ({
  page,
}) => {
  test.setTimeout(240_000);
  await page.getByTestId('scenario-coding').click();
  await openSettings(page);
  await page.getByTestId('accent-input').fill('#223355');
  await expect(page.getByTestId('accent-message')).toContainText('Refused');
  await page.getByTestId('accent-input').fill('#78B5FF');
  await expect(page.getByTestId('accent-message')).toContainText('AA check passed');
  await closeSettings(page);

  const failures: ContrastFailure[] = [];
  for (const family of ['relay', 'ion', 'pulsar', 'phosphor'] as const) {
    for (const appearance of ['dark', 'light'] as const) {
      const theme = `${family}/${appearance}`;
      await page.getByTestId('view-conversation').click();
      await page.getByTestId('scenario-coding').click();
      await clickSetting(page, `family-${family}`);
      await clickSetting(page, `appearance-${appearance}`);
      await page.getByTestId('composer-model-select').selectOption('openai-work');
      await settle(page);
      const subscriptionModel = await auditRenderedContrast(
        page,
        `${theme} subscription model display`,
        {
          text: MODEL_QUOTA_SUBSCRIPTION_CONTRAST_SELECTORS,
          boundary: ['.sb-model-select'],
        },
      );
      failures.push(...subscriptionModel.failures);
      for (const selector of [...MODEL_QUOTA_SUBSCRIPTION_CONTRAST_SELECTORS, '.sb-model-select']) {
        expect(
          subscriptionModel.sampled[selector] ?? 0,
          `${theme} sampled ${selector}`,
        ).toBeGreaterThan(0);
      }
      await page.getByTestId('composer-model-select').selectOption('anthropic-key');
      await settle(page);
      const apiKeyModel = await auditRenderedContrast(page, `${theme} API-key model display`, {
        text: MODEL_QUOTA_PRICE_CONTRAST_SELECTORS,
        boundary: [],
      });
      failures.push(...apiKeyModel.failures);
      for (const selector of MODEL_QUOTA_PRICE_CONTRAST_SELECTORS) {
        expect(apiKeyModel.sampled[selector] ?? 0, `${theme} sampled ${selector}`).toBeGreaterThan(
          0,
        );
      }
      await page.getByTestId('composer-model-select').selectOption('openai-work');
      await page.getByTestId('replay-probe-tampered').click();
      await expect(page.getByTestId('resync-banner')).toBeVisible();
      await openSettings(page);
      const themeAccent = await page.evaluate(() =>
        getComputedStyle(document.documentElement).getPropertyValue('--accent').trim(),
      );
      expect(themeAccent).toMatch(/^#[0-9a-fA-F]{6}$/);
      await page.getByTestId('accent-input').fill(themeAccent);
      await expect(page.getByTestId('accent-apply')).toBeEnabled();
      await settle(page);
      const appearanceSettings = await auditRenderedContrast(page, `${theme} appearance settings`);
      await openSettings(page, 'shortcuts');
      const duplicate = page.getByTestId('shortcut-input-toggleInspector');
      await duplicate.fill('Ctrl+B');
      await duplicate.press('Enter');
      await expect(page.getByTestId('shortcut-message')).toBeVisible();
      await settle(page);
      const shortcutSettings = await auditRenderedContrast(page, `${theme} shortcut settings`);
      await closeSettings(page);
      await settle(page);
      const main = await auditRenderedContrast(page, theme);
      const audits = [main, appearanceSettings, shortcutSettings];
      failures.push(...audits.flatMap((audit) => audit.failures));
      for (const selector of [...TEXT_CONTRAST_SELECTORS, ...BOUNDARY_CONTRAST_SELECTORS]) {
        expect(
          audits.reduce((total, audit) => total + (audit.sampled[selector] ?? 0), 0),
          `${theme} sampled ${selector}`,
        ).toBeGreaterThan(0);
      }
      await page.getByTestId('scenario-goal').click();
      await settle(page);
      const dependencies = await auditRenderedContrast(page, `${theme} dependencies`, {
        text: DEPENDENCY_CONTRAST_SELECTORS,
        boundary: [],
      });
      failures.push(...dependencies.failures);
      expect(
        dependencies.sampled['.sb-dep-state'] ?? 0,
        `${theme} sampled dependency states`,
      ).toBeGreaterThan(0);
      for (const view of ['list', 'board', 'timeline'] as const) {
        await page.getByTestId(`view-${view}`).click();
        const selectors = [...VIEW_CONTRAST_SELECTORS[view]];
        await settle(page);
        const viewAudit = await auditRenderedContrast(page, `${theme} ${view} view`, {
          text: selectors,
          boundary: [],
        });
        failures.push(...viewAudit.failures);
        for (const selector of selectors) {
          expect(
            viewAudit.sampled[selector] ?? 0,
            `${theme} ${view} sampled ${selector}`,
          ).toBeGreaterThan(0);
        }
      }
      for (const view of ['graph', 'agents', 'goals'] as const) {
        await page.getByTestId(`view-${view}`).click();
        const selectors = [...ORCHESTRATOR_CONTRAST_SELECTORS[view]];
        const boundaries = view === 'graph' ? ['.sb-graph-endpoint'] : [];
        await settle(page);
        const orchestratorAudit = await auditRenderedContrast(page, `${theme} ${view} view`, {
          text: selectors,
          boundary: boundaries,
        });
        failures.push(...orchestratorAudit.failures);
        for (const selector of [...selectors, ...boundaries]) {
          expect(
            orchestratorAudit.sampled[selector] ?? 0,
            `${theme} ${view} sampled ${selector}`,
          ).toBeGreaterThan(0);
        }
      }
      await page.getByTestId('scenario-question').click();
      await page.getByTestId('view-goals').click();
      await settle(page);
      const goalCompleted = await auditRenderedContrast(page, `${theme} goal completed`, {
        text: ['.sb-goal-state'],
        boundary: [],
      });
      failures.push(...goalCompleted.failures);
      expect(
        goalCompleted.sampled['.sb-goal-state'] ?? 0,
        `${theme} goal completed sampled`,
      ).toBeGreaterThan(0);
      await page.getByTestId('scenario-eta').click();
      await page.getByTestId('view-list').click();
      await page.getByTestId('list-task-task-eta-deadline').click();
      await settle(page);
      const etaEstimate = await auditRenderedContrast(page, `${theme} ETA estimate`, {
        text: ETA_CONTRAST_SELECTORS,
        boundary: [],
      });
      failures.push(...etaEstimate.failures);
      for (const selector of ETA_CONTRAST_SELECTORS) {
        expect(
          etaEstimate.sampled[selector] ?? 0,
          `${theme} ETA sampled ${selector}`,
        ).toBeGreaterThan(0);
      }
      await page.getByTestId('list-task-task-eta-quota').click();
      await settle(page);
      const etaReason = await auditRenderedContrast(page, `${theme} ETA reason`, {
        text: ETA_CONTRAST_SELECTORS,
        boundary: [],
      });
      failures.push(...etaReason.failures);
      expect(etaReason.sampled['.sb-eta-reset'] ?? 0, `${theme} ETA reset sampled`).toBeGreaterThan(
        0,
      );
      await page.getByTestId('view-goals').click();
      await settle(page);
      const goalInProgress = await auditRenderedContrast(page, `${theme} goal in progress`, {
        text: ['.sb-goal-state'],
        boundary: [],
      });
      failures.push(...goalInProgress.failures);
      expect(
        goalInProgress.sampled['.sb-goal-state'] ?? 0,
        `${theme} goal in progress sampled`,
      ).toBeGreaterThan(0);
      await page.getByTestId('view-knowledge').click();
      await settle(page);
      const knowledgeAudit = await auditRenderedContrast(page, `${theme} knowledge view`, {
        text: [...KNOWLEDGE_CONTRAST_SELECTORS],
        boundary: [],
      });
      failures.push(...knowledgeAudit.failures);
      for (const selector of KNOWLEDGE_CONTRAST_SELECTORS) {
        expect(
          knowledgeAudit.sampled[selector] ?? 0,
          `${theme} knowledge sampled ${selector}`,
        ).toBeGreaterThan(0);
      }
      await page.getByTestId('view-vault').click();
      await settle(page);
      const vaultAudit = await auditRenderedContrast(page, `${theme} vault view`, {
        text: [...VAULT_CONTRAST_SELECTORS],
        boundary: [],
      });
      failures.push(...vaultAudit.failures);
      for (const selector of VAULT_CONTRAST_SELECTORS) {
        expect(
          vaultAudit.sampled[selector] ?? 0,
          `${theme} vault sampled ${selector}`,
        ).toBeGreaterThan(0);
      }
      await page.getByTestId('view-extensions').click();
      await settle(page);
      const extensionAudit = await auditRenderedContrast(page, `${theme} extension view`, {
        text: [...EXTENSION_CONTRAST_SELECTORS],
        boundary: [],
      });
      failures.push(...extensionAudit.failures);
      for (const selector of EXTENSION_CONTRAST_SELECTORS) {
        expect(
          extensionAudit.sampled[selector] ?? 0,
          `${theme} extension sampled ${selector}`,
        ).toBeGreaterThan(0);
      }
      await page.getByTestId('view-security').click();
      await settle(page);
      const securityAudit = await auditRenderedContrast(page, `${theme} security view`, {
        text: [...SECURITY_CONTRAST_SELECTORS],
        boundary: [],
      });
      failures.push(...securityAudit.failures);
      for (const selector of SECURITY_CONTRAST_SELECTORS) {
        expect(
          securityAudit.sampled[selector] ?? 0,
          `${theme} security sampled ${selector}`,
        ).toBeGreaterThan(0);
      }
      await page.getByTestId('view-analytics').click();
      await settle(page);
      const analyticsAudit = await auditRenderedContrast(page, `${theme} analytics view`, {
        text: [...ANALYTICS_CONTRAST_SELECTORS],
        boundary: [],
      });
      failures.push(...analyticsAudit.failures);
      for (const selector of ANALYTICS_CONTRAST_SELECTORS) {
        expect(
          analyticsAudit.sampled[selector] ?? 0,
          `${theme} analytics sampled ${selector}`,
        ).toBeGreaterThan(0);
      }
      await page.getByTestId('view-scheduler').click();
      await settle(page);
      const schedulerAudit = await auditRenderedContrast(page, `${theme} scheduler view`, {
        text: [...SCHEDULER_CONTRAST_SELECTORS],
        boundary: [],
      });
      failures.push(...schedulerAudit.failures);
      for (const selector of SCHEDULER_CONTRAST_SELECTORS) {
        expect(
          schedulerAudit.sampled[selector] ?? 0,
          `${theme} scheduler sampled ${selector}`,
        ).toBeGreaterThan(0);
      }
      await page.getByTestId('view-optimization').click();
      await settle(page);
      const optimizationAudit = await auditRenderedContrast(page, `${theme} optimization view`, {
        text: [...OPTIMIZATION_CONTRAST_SELECTORS],
        boundary: [],
      });
      failures.push(...optimizationAudit.failures);
      for (const selector of OPTIMIZATION_CONTRAST_SELECTORS) {
        expect(
          optimizationAudit.sampled[selector] ?? 0,
          `${theme} optimization sampled ${selector}`,
        ).toBeGreaterThan(0);
      }
      await page.getByTestId('scenario-eta').click();
      await page.getByTestId('view-office').click();
      await page.getByTestId('office-worker-lead:task-eta-deadline').click();
      await settle(page);
      const officeAudit = await auditRenderedContrast(page, `${theme} office view`, {
        text: [...OFFICE_CONTRAST_SELECTORS],
        boundary: ['.sb-office-worker', '.sb-office-motion-toggle', '.sb-office-replay-select'],
      });
      failures.push(...officeAudit.failures);
      for (const selector of [
        ...OFFICE_CONTRAST_SELECTORS,
        '.sb-office-worker',
        '.sb-office-motion-toggle',
        '.sb-office-replay-select',
      ]) {
        expect(
          officeAudit.sampled[selector] ?? 0,
          `${theme} office sampled ${selector}`,
        ).toBeGreaterThan(0);
      }
      await page.getByTestId('view-conversation').click();
      await page.getByTestId('profile-entry').click();
      await expect(page.getByTestId('profile-menu')).toBeVisible();
      const menuText = [
        ...ACHIEVEMENTS_SHARED_CONTRAST_SELECTORS,
        ...ACHIEVEMENTS_MENU_CONTRAST_SELECTORS,
      ];
      const menuBoundary = [...ACHIEVEMENTS_MENU_BOUNDARY_SELECTORS];
      const profileMenuAudit = await auditRenderedContrast(page, `${theme} profile menu`, {
        text: menuText,
        boundary: menuBoundary,
      });
      failures.push(...profileMenuAudit.failures);
      for (const selector of [...menuText, ...menuBoundary]) {
        expect(
          profileMenuAudit.sampled[selector] ?? 0,
          `${theme} profile menu sampled ${selector}`,
        ).toBeGreaterThan(0);
      }
      await page.getByTestId('open-achievements').click();
      await settle(page);
      const pageText = [
        ...ACHIEVEMENTS_SHARED_CONTRAST_SELECTORS,
        ...ACHIEVEMENTS_PAGE_CONTRAST_SELECTORS,
      ];
      const pageBoundary = [...ACHIEVEMENTS_PAGE_BOUNDARY_SELECTORS];
      const achievementsAudit = await auditRenderedContrast(page, `${theme} achievements page`, {
        text: pageText,
        boundary: pageBoundary,
      });
      failures.push(...achievementsAudit.failures);
      for (const selector of [...pageText, ...pageBoundary]) {
        expect(
          achievementsAudit.sampled[selector] ?? 0,
          `${theme} achievements sampled ${selector}`,
        ).toBeGreaterThan(0);
      }
      await page.getByTestId('close-achievements').click();
      await page.getByTestId('view-conversation').click();

      // The unlock notice hides on its own: reload for a fresh one and pause it.
      await page.reload();
      await page.getByTestId('achievement-toast').hover();
      await settle(page);
      const toastText = [...ACHIEVEMENTS_TOAST_CONTRAST_SELECTORS];
      const toastBoundary = ['.sb-toast .sb-ghost-btn'];
      const toastAudit = await auditRenderedContrast(page, `${theme} unlock notice`, {
        text: toastText,
        boundary: toastBoundary,
      });
      failures.push(...toastAudit.failures);
      for (const selector of [...toastText, ...toastBoundary]) {
        expect(toastAudit.sampled[selector] ?? 0, `${theme} sampled ${selector}`).toBeGreaterThan(
          0,
        );
      }
    }
  }
  expect(failures).toEqual([]);
});

test('status is never conveyed by colour alone in every scenario', async ({ page }) => {
  for (const scenario of ['question', 'coding', 'goal', 'eta'] as const) {
    await page.getByTestId(`scenario-${scenario}`).click();
    const pills = page.locator('.sb-pill');
    const count = await pills.count();
    expect(count, `${scenario} status pills`).toBeGreaterThan(0);
    for (let index = 0; index < count; index += 1) {
      const pill = pills.nth(index);
      await expect(pill.locator('.ph')).toHaveCount(1);
      await expect(pill.locator('.ph')).toHaveAttribute('aria-hidden', 'true');
      await expect(pill.locator('.sb-pill-label')).not.toBeEmpty();
    }
    const dependencyStates = page.locator('.sb-dep-state');
    const dependencyCount = await dependencyStates.count();
    for (let index = 0; index < dependencyCount; index += 1) {
      const state = dependencyStates.nth(index);
      await expect(state.locator('.ph')).toHaveCount(1);
      await expect(state.locator('.ph')).toHaveAttribute('aria-hidden', 'true');
      await expect(state).toContainText(/Satisfied|Blocked/);
    }
    if (scenario === 'goal') {
      expect(dependencyCount).toBeGreaterThan(0);
    }
    if (scenario === 'coding') {
      const approvalHead = page.getByTestId('pending-approval').locator('.sb-card-head');
      await expect(approvalHead.locator('.ph')).toHaveCount(1);
      await expect(approvalHead.locator('.ph')).toHaveAttribute('aria-hidden', 'true');
      await expect(approvalHead).toContainText('Pending approval');
    }
  }
  await page.getByTestId('scenario-goal').click();
  for (const view of ['list', 'board', 'timeline'] as const) {
    await page.getByTestId(`view-${view}`).click();
    const viewContainer = page.getByTestId(`task-view-${view}`);
    const viewPills = viewContainer.locator('.sb-pill');
    const viewPillCount = await viewPills.count();
    expect(viewPillCount, `${view} view status pills`).toBeGreaterThan(0);
    for (let index = 0; index < viewPillCount; index += 1) {
      const pill = viewPills.nth(index);
      await expect(pill.locator('.ph')).toHaveCount(1);
      await expect(pill.locator('.ph')).toHaveAttribute('aria-hidden', 'true');
      await expect(pill.locator('.sb-pill-label')).not.toBeEmpty();
    }
  }
  for (const view of ['graph', 'agents', 'goals'] as const) {
    await page.getByTestId(`view-${view}`).click();
    const viewContainer = page.getByTestId(`task-view-${view}`);
    const viewPills = viewContainer.locator('.sb-pill');
    const viewPillCount = await viewPills.count();
    expect(viewPillCount, `${view} view status pills`).toBeGreaterThan(0);
    for (let index = 0; index < viewPillCount; index += 1) {
      const pill = viewPills.nth(index);
      await expect(pill.locator('.ph')).toHaveCount(1);
      await expect(pill.locator('.ph')).toHaveAttribute('aria-hidden', 'true');
      await expect(pill.locator('.sb-pill-label')).not.toBeEmpty();
    }
  }
  await page.getByTestId('view-graph').click();
  const graphStates = page.getByTestId('graph-edges').locator('.sb-dep-state');
  expect(await graphStates.count(), 'graph edge dependency states').toBeGreaterThan(0);
  for (let index = 0; index < (await graphStates.count()); index += 1) {
    const state = graphStates.nth(index);
    await expect(state.locator('.ph')).toHaveCount(1);
    await expect(state.locator('.ph')).toHaveAttribute('aria-hidden', 'true');
    await expect(state).toContainText(/Satisfied|Blocked/);
  }
  await page.getByTestId('view-goals').click();
  const goalState = page.getByTestId('goal-state');
  await expect(goalState.locator('.ph')).toHaveCount(1);
  await expect(goalState.locator('.ph')).toHaveAttribute('aria-hidden', 'true');
  await expect(goalState).not.toBeEmpty();
  const detailStates = page.getByTestId('task-detail').locator('.sb-dep-state');
  const detailStateCount = await detailStates.count();
  expect(detailStateCount, 'task detail dependency states').toBeGreaterThan(0);
  for (let index = 0; index < detailStateCount; index += 1) {
    const state = detailStates.nth(index);
    await expect(state.locator('.ph')).toHaveCount(1);
    await expect(state.locator('.ph')).toHaveAttribute('aria-hidden', 'true');
    await expect(state).toContainText(/Satisfied|Blocked/);
  }
  await page.getByTestId('view-knowledge').click();
  const freshness = page.getByTestId('knowledge-freshness');
  await expect(freshness.locator('.ph')).toHaveCount(1);
  await expect(freshness.locator('.ph')).toHaveAttribute('aria-hidden', 'true');
  await expect(freshness).not.toBeEmpty();
  const knowledgePills = page.getByTestId('knowledge-view').locator('.sb-kn-pill');
  const knowledgePillCount = await knowledgePills.count();
  expect(knowledgePillCount, 'knowledge view flag pills').toBeGreaterThan(0);
  for (let index = 0; index < knowledgePillCount; index += 1) {
    const pill = knowledgePills.nth(index);
    await expect(pill.locator('.ph')).toHaveCount(1);
    await expect(pill.locator('.ph')).toHaveAttribute('aria-hidden', 'true');
    await expect(pill).not.toBeEmpty();
  }
  await page.getByTestId('view-vault').click();
  const vaultState = page.getByTestId('vault-state-label');
  await expect(vaultState.locator('.ph')).toHaveCount(1);
  await expect(vaultState.locator('.ph')).toHaveAttribute('aria-hidden', 'true');
  await expect(vaultState).not.toBeEmpty();
  const vaultPills = page.getByTestId('vault-view').locator('.sb-vault-pill');
  const vaultPillCount = await vaultPills.count();
  expect(vaultPillCount, 'vault view status pills').toBeGreaterThan(0);
  for (let index = 0; index < vaultPillCount; index += 1) {
    const pill = vaultPills.nth(index);
    await expect(pill.locator('.ph')).toHaveCount(1);
    await expect(pill.locator('.ph')).toHaveAttribute('aria-hidden', 'true');
    await expect(pill).not.toBeEmpty();
  }
  await page.getByTestId('view-extensions').click();
  const extensionActivation = page.getByTestId('extension-activation-skill-diff-reviewer-1.2.0');
  await expect(extensionActivation.locator('.ph')).toHaveCount(1);
  await expect(extensionActivation.locator('.ph')).toHaveAttribute('aria-hidden', 'true');
  await expect(extensionActivation).not.toBeEmpty();
  const extensionPills = page.getByTestId('extension-view').locator('.sb-ext-pill');
  const extensionPillCount = await extensionPills.count();
  expect(extensionPillCount, 'extension view state pills').toBeGreaterThan(0);
  for (let index = 0; index < extensionPillCount; index += 1) {
    const pill = extensionPills.nth(index);
    await expect(pill.locator('.ph')).toHaveCount(1);
    await expect(pill.locator('.ph')).toHaveAttribute('aria-hidden', 'true');
    await expect(pill).not.toBeEmpty();
  }
  await page.getByTestId('view-security').click();
  const securityTruncated = page.getByTestId('security-truncated-state');
  await expect(securityTruncated.locator('.ph')).toHaveCount(1);
  await expect(securityTruncated.locator('.ph')).toHaveAttribute('aria-hidden', 'true');
  await expect(securityTruncated).not.toBeEmpty();
  const securityPills = page.getByTestId('security-view').locator('.sb-sec-pill');
  const securityPillCount = await securityPills.count();
  expect(securityPillCount, 'security view outcome pills').toBeGreaterThan(0);
  for (let index = 0; index < securityPillCount; index += 1) {
    const pill = securityPills.nth(index);
    await expect(pill.locator('.ph')).toHaveCount(1);
    await expect(pill.locator('.ph')).toHaveAttribute('aria-hidden', 'true');
    await expect(pill).not.toBeEmpty();
  }
  await page.getByTestId('view-analytics').click();
  const analyticsStatusLines = page.getByTestId('analytics-view').locator('.sb-an-status');
  const analyticsStatusCount = await analyticsStatusLines.count();
  expect(analyticsStatusCount, 'analytics category truncation states').toBe(11);
  for (let index = 0; index < analyticsStatusCount; index += 1) {
    const line = analyticsStatusLines.nth(index);
    await expect(line.locator('.ph')).toHaveCount(1);
    await expect(line.locator('.ph')).toHaveAttribute('aria-hidden', 'true');
    await expect(line).not.toBeEmpty();
  }
  const analyticsPills = page.getByTestId('analytics-view').locator('.sb-an-pill');
  const analyticsPillCount = await analyticsPills.count();
  expect(analyticsPillCount, 'analytics view evidence pills').toBeGreaterThan(0);
  for (let index = 0; index < analyticsPillCount; index += 1) {
    const pill = analyticsPills.nth(index);
    await expect(pill.locator('.ph')).toHaveCount(1);
    await expect(pill.locator('.ph')).toHaveAttribute('aria-hidden', 'true');
    await expect(pill).not.toBeEmpty();
  }
  await page.getByTestId('view-scheduler').click();
  const schedulerStatusLines = page.getByTestId('scheduler-view').locator('.sb-sc-status');
  const schedulerStatusCount = await schedulerStatusLines.count();
  expect(schedulerStatusCount, 'scheduler truncation states').toBe(4);
  for (let index = 0; index < schedulerStatusCount; index += 1) {
    const line = schedulerStatusLines.nth(index);
    await expect(line.locator('.ph')).toHaveCount(1);
    await expect(line.locator('.ph')).toHaveAttribute('aria-hidden', 'true');
    await expect(line).not.toBeEmpty();
  }
  const schedulerPills = page.getByTestId('scheduler-view').locator('.sb-sc-pill');
  const schedulerPillCount = await schedulerPills.count();
  expect(schedulerPillCount, 'scheduler view state pills').toBeGreaterThan(0);
  for (let index = 0; index < schedulerPillCount; index += 1) {
    const pill = schedulerPills.nth(index);
    await expect(pill.locator('.ph')).toHaveCount(1);
    await expect(pill.locator('.ph')).toHaveAttribute('aria-hidden', 'true');
    await expect(pill).not.toBeEmpty();
  }
  await page.getByTestId('view-optimization').click();
  const optimizationStatusLines = page.getByTestId('optimization-view').locator('.sb-opt-status');
  const optimizationStatusCount = await optimizationStatusLines.count();
  expect(optimizationStatusCount, 'optimization truncation states').toBe(1);
  for (let index = 0; index < optimizationStatusCount; index += 1) {
    const line = optimizationStatusLines.nth(index);
    await expect(line.locator('.ph')).toHaveCount(1);
    await expect(line.locator('.ph')).toHaveAttribute('aria-hidden', 'true');
    await expect(line).not.toBeEmpty();
  }
  const optimizationPills = page.getByTestId('optimization-view').locator('.sb-opt-pill');
  const optimizationPillCount = await optimizationPills.count();
  expect(optimizationPillCount, 'optimization view state pills').toBeGreaterThan(0);
  for (let index = 0; index < optimizationPillCount; index += 1) {
    const pill = optimizationPills.nth(index);
    await expect(pill.locator('.ph')).toHaveCount(1);
    await expect(pill.locator('.ph')).toHaveAttribute('aria-hidden', 'true');
    await expect(pill).not.toBeEmpty();
  }
  await page.getByTestId('view-conversation').click();
});
