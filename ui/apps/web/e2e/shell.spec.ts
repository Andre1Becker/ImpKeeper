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

test('renders the labelled fixture shell without hidden reasoning or network access', async ({
  page,
}) => {
  await expect(page).toHaveTitle(/ImpKeeper/);
  await expect(page.getByTestId('simulation-tag')).toContainText('Local simulation');
  await expect(page.getByTestId('readonly-note')).toContainText('no model call');
  await expect(page.locator('meta[http-equiv="Content-Security-Policy"]')).toHaveAttribute(
    'content',
    /default-src 'none'/,
  );
  await expect(
    page.getByRole('button', { name: /^(approve|deny|pause|stop|cancel|steer)/i }),
  ).toHaveCount(0);

  const bodyText = await page.locator('body').innerText();
  expect(bodyText).not.toContain(HIDDEN_MARKER);
  const html = await page.content();
  expect(html).not.toContain(HIDDEN_MARKER);

  await page.getByTestId('scenario-coding').click();
  await expect(page.getByTestId('pending-approval')).toContainText('Pending approval');
  await expect(page.getByTestId('changed-files')).toContainText('src/config.js');
  await expect(page.getByTestId('thread')).toContainText('Fixture answer');

  const groups = await page.getByRole('region', { name: 'Grouped activity' }).count();
  expect(groups).toBe(1);
  const announcement = page.getByTestId('activity-announcement');
  await expect(announcement).toHaveAttribute('aria-live', 'polite');
  await expect(announcement).toContainText('Activity updated');
  await expect(page.getByTestId('activity-announcement')).not.toContainText(HIDDEN_MARKER);
});

test('compact status bar stays visible in the viewport with and without banners', async ({
  page,
}) => {
  const inViewport = async () =>
    await page.evaluate(() => {
      const status = document.querySelector('[data-testid="status-bar"]')?.getBoundingClientRect();
      const main = document.querySelector('.sb-main')?.getBoundingClientRect();
      return {
        statusBottom: status?.bottom ?? 0,
        statusHeight: status?.height ?? 0,
        mainHeight: main?.height ?? 0,
        viewport: window.innerHeight,
      };
    });
  const normal = await inViewport();
  expect(normal.statusHeight).toBeGreaterThan(0);
  expect(normal.statusBottom).toBeLessThanOrEqual(normal.viewport);
  expect(normal.mainHeight).toBeGreaterThan(100);

  await page.evaluate(() => {
    localStorage.setItem('impkeeper.shell.layout.v1', '{"version":1,"bad":true}');
  });
  await page.reload();
  await expect(page.getByTestId('layout-error')).toBeVisible();
  const withBanner = await inViewport();
  expect(withBanner.statusHeight).toBeGreaterThan(0);
  expect(withBanner.statusBottom).toBeLessThanOrEqual(withBanner.viewport);
  expect(withBanner.mainHeight).toBeGreaterThan(100);
});

test('layout presets are permission-neutral over the same views and preserve scenario state', async ({
  page,
}) => {
  const root = page.getByTestId('shell-root');
  await page.getByTestId('scenario-coding').click();
  const pendingBefore = await page.getByTestId('pending-approval').textContent();
  const titleBefore = await page.locator('.sb-conv-title').innerText();
  const statusBefore = await page.locator('.sb-pill[data-status="waiting_for_approval"]').count();
  expect(statusBefore).toBeGreaterThan(0);

  for (const preset of ['focus', 'control-center', 'workbench'] as const) {
    await page.getByTestId(`layout-preset-${preset}`).click();
    await expect(root).toHaveAttribute('data-layout', preset);
    const navBox = await page.getByTestId('project-nav').boundingBox();
    const convBox = await page.getByTestId('conversation').boundingBox();
    const inspBox = await page.getByTestId('inspector').boundingBox();
    expect(navBox && convBox && inspBox).toBeTruthy();
    if (preset === 'workbench') {
      expect(navBox!.x).toBeLessThan(convBox!.x);
      expect(convBox!.x).toBeLessThan(inspBox!.x);
    } else if (preset === 'focus') {
      expect(convBox!.y).toBeLessThan(navBox!.y);
      expect(convBox!.y).toBeLessThan(inspBox!.y);
    } else {
      expect(inspBox!.x).toBeLessThan(convBox!.x);
      expect(convBox!.x).toBeLessThan(navBox!.x);
    }
    await expect(page.getByTestId(`layout-preset-${preset}`)).toHaveAttribute(
      'aria-pressed',
      'true',
    );
    expect(await page.getByTestId('pending-approval').textContent()).toBe(pendingBefore);
    await expect(page.locator('.sb-conv-title')).toHaveText(titleBefore);
    await expect(page.getByTestId('scenario-coding')).toHaveAttribute('aria-current', 'true');
    await expect(
      page.locator('.sb-pill[data-status="waiting_for_approval"]').first(),
    ).toBeVisible();
  }
  await expect(page.getByTestId('pending-approval')).toBeVisible();
  expect(await page.evaluate(() => document.body.innerText)).not.toContain(HIDDEN_MARKER);
});

test('palette, appearance and custom accent follow the Round 11 rules', async ({ page }) => {
  const root = page.getByTestId('shell-root');
  const accent = async () =>
    root.evaluate((element) => element.style.getPropertyValue('--accent').trim());
  const live = async () =>
    root.evaluate((element) => element.style.getPropertyValue('--live').trim());

  await expect(root).toHaveAttribute('data-family', 'relay');
  await expect(root).toHaveAttribute('data-resolved', 'dark');
  expect(await accent()).toBe('#78B5FF');

  await openSettings(page);
  for (const [family, darkAccent, liveDark] of [
    ['ion', '#78B5FF', '#46F5EB'],
    ['pulsar', '#C6A1FF', '#FF76BE'],
    ['phosphor', '#85FBA1', '#43FF78'],
    ['relay', '#78B5FF', '#43FF78'],
  ] as const) {
    await clickSetting(page, `family-${family}`);
    await expect(root).toHaveAttribute('data-family', family);
    expect(await accent()).toBe(darkAccent);
    expect(await live()).toBe(liveDark);
  }

  await page.getByTestId('accent-input').fill('#223355');
  await expect(page.getByTestId('accent-message')).toContainText('interface_accent_contrast');
  await expect(page.getByTestId('accent-apply')).toBeDisabled();
  expect(await accent()).toBe('#78B5FF');

  await clickSetting(page, 'appearance-light');
  await expect(root).toHaveAttribute('data-resolved', 'light');
  expect(await accent()).toBe('#1B54BA');
  expect(await live()).toBe('#0B6E41');

  const liveBefore = await live();
  await page.getByTestId('accent-input').fill('#F0F0F0');
  await expect(page.getByTestId('accent-message')).toContainText('interface_accent_contrast');
  await expect(page.getByTestId('accent-apply')).toBeDisabled();
  expect(await accent()).toBe('#1B54BA');

  await page.getByTestId('accent-input').fill('#7A2FBF');
  await expect(page.getByTestId('accent-message')).toContainText('AA check passed');
  await page.getByTestId('accent-apply').click();
  expect(await accent()).toBe('#7A2FBF');
  expect(await live()).toBe(liveBefore);

  expect(await page.evaluate(() => getComputedStyle(document.documentElement).colorScheme)).toBe(
    'light',
  );

  await page.getByTestId('accent-clear').click();
  expect(await accent()).toBe('#1B54BA');

  const panelDurationMs = () =>
    page.evaluate(() => {
      const raw = getComputedStyle(document.documentElement)
        .getPropertyValue('--dur-panel-transition')
        .trim();
      return raw.endsWith('ms') ? Number.parseFloat(raw) : Number.parseFloat(raw) * 1000;
    });
  await openSettings(page, 'motion');
  await clickSetting(page, 'motion-calm');
  await expect(page.locator('html')).toHaveAttribute('data-motion', 'calm');
  expect(await panelDurationMs()).toBeCloseTo(180);
  await clickSetting(page, 'motion-expressive');
  await expect(page.locator('html')).toHaveAttribute('data-motion', 'expressive');
  expect(await panelDurationMs()).toBeCloseTo(220);
  expect(
    await page.evaluate(() =>
      getComputedStyle(document.documentElement).getPropertyValue('--ease').trim(),
    ),
  ).toContain('linear(');

  await openSettings(page);
  await clickSetting(page, 'appearance-system');
  await expect(root).toHaveAttribute('data-resolved', 'light');
});

test('panels resize by keyboard, collapse by shortcut and restore layout state on reload', async ({
  page,
}) => {
  const root = page.getByTestId('shell-root');
  const leftResizer = page.getByRole('separator', { name: 'Resize projects panel' });
  await expect(leftResizer).toHaveAttribute('aria-valuenow', '264');
  await leftResizer.focus();
  await page.keyboard.press('ArrowRight');
  await page.keyboard.press('ArrowRight');
  await expect(leftResizer).toHaveAttribute('aria-valuenow', '296');
  await page.keyboard.press('End');
  await expect(leftResizer).toHaveAttribute('aria-valuenow', '420');
  await page.keyboard.press('Home');
  await expect(leftResizer).toHaveAttribute('aria-valuenow', '200');
  await page.keyboard.press('ArrowRight');
  await expect(leftResizer).toHaveAttribute('aria-valuenow', '216');
  await expect
    .poll(async () => Math.round((await page.getByTestId('project-nav').boundingBox())?.width ?? 0))
    .toBe(216);

  const separatorBox = await leftResizer.boundingBox();
  expect(separatorBox).toBeTruthy();
  const startX = separatorBox!.x + separatorBox!.width / 2;
  const startY = separatorBox!.y + Math.min(separatorBox!.height / 2, 200);
  await page.mouse.move(startX, startY);
  await page.mouse.down();
  await page.mouse.move(startX + 48, startY, { steps: 4 });
  await page.mouse.up();
  await expect
    .poll(async () => Number(await leftResizer.getAttribute('aria-valuenow')))
    .toBeGreaterThan(216);
  await leftResizer.focus();
  await page.keyboard.press('Home');
  await page.keyboard.press('ArrowRight');
  await expect(leftResizer).toHaveAttribute('aria-valuenow', '216');

  await page.getByTestId('toggle-left').click();
  await expect(page.getByTestId('project-nav')).toBeHidden();
  await expect(page.getByTestId('toggle-left')).toHaveAttribute('aria-expanded', 'false');
  await page.keyboard.press('Control+b');
  await expect(page.getByTestId('project-nav')).toBeVisible();

  await page.getByTestId('toggle-right').click();
  await expect(page.getByTestId('inspector')).toBeHidden();
  await page.keyboard.press('Control+i');
  await expect(page.getByTestId('inspector')).toBeVisible();

  await page.getByTestId('layout-preset-control-center').click();
  const controlResizer = page.getByRole('separator', { name: 'Resize projects panel' });
  await expect(controlResizer).toHaveAttribute('aria-valuenow', '216');
  await expect
    .poll(async () => Math.round((await page.getByTestId('project-nav').boundingBox())?.width ?? 0))
    .toBe(216);
  const controlBox = await controlResizer.boundingBox();
  expect(controlBox).toBeTruthy();
  const controlX = controlBox!.x + controlBox!.width / 2;
  const controlY = controlBox!.y + Math.min(controlBox!.height / 2, 200);
  await page.mouse.move(controlX, controlY);
  await page.mouse.down();
  await page.mouse.move(controlX - 40, controlY, { steps: 4 });
  await page.mouse.up();
  await expect
    .poll(async () => Number(await controlResizer.getAttribute('aria-valuenow')))
    .toBeGreaterThan(216);
  await controlResizer.focus();
  await page.keyboard.press('Home');
  await page.keyboard.press('ArrowRight');
  await expect(controlResizer).toHaveAttribute('aria-valuenow', '216');

  await page.getByTestId('layout-preset-focus').click();
  await expect(page.getByRole('separator', { name: 'Resize projects panel' })).toHaveCount(0);
  await expect(page.getByRole('separator', { name: 'Resize inspector panel' })).toHaveCount(0);
  await page.getByTestId('scenario-coding').click();
  await expect(root).toHaveAttribute('data-layout', 'focus');

  const stored = await page.evaluate(() =>
    JSON.parse(localStorage.getItem('impkeeper.shell.layout.v1') ?? '{}'),
  );
  expect(stored.preset).toBe('focus');
  expect(stored.panels.leftWidth).toBe(216);
  expect(stored.panels.leftCollapsed).toBe(false);
  expect(stored.scenarioId).toBeUndefined();
  expect(stored.pendingApproval).toBeUndefined();

  await page.reload();
  await expect(page.getByTestId('shell-root')).toHaveAttribute('data-layout', 'focus');
  await expect(page.getByRole('separator', { name: 'Resize projects panel' })).toHaveCount(0);
  const restored = await page.evaluate(() =>
    JSON.parse(localStorage.getItem('impkeeper.shell.layout.v1') ?? '{}'),
  );
  expect(restored.panels.leftWidth).toBe(216);
  await page.getByTestId('layout-preset-workbench').click();
  await expect(page.getByRole('separator', { name: 'Resize projects panel' })).toHaveAttribute(
    'aria-valuenow',
    '216',
  );
  await expect(page.getByTestId('scenario-question')).toHaveAttribute('aria-current', 'true');
});

test('command palette, search shortcut and shortcut remapping work with Esc confined to dismissal', async ({
  page,
}) => {
  const root = page.getByTestId('shell-root');
  await page.getByTestId('scenario-coding').click();
  const pendingBefore = await page.getByTestId('pending-approval').textContent();

  await page.getByTestId('open-palette').click();
  const dialog = page.getByRole('dialog', { name: 'Command palette' });
  await expect(dialog).toBeVisible();
  const input = dialog.getByLabel('Filter commands');
  await expect(input).toHaveAttribute('role', 'combobox');
  await expect(input).toBeFocused();
  await page.keyboard.press('Tab');
  await expect(input).toBeFocused();
  await page.keyboard.press('Shift+Tab');
  await expect(input).toBeFocused();
  const options = dialog.getByRole('option');
  await expect(options.first()).toHaveAttribute('data-selected', 'true');
  await input.press('ArrowDown');
  await expect(options.nth(1)).toHaveAttribute('data-selected', 'true');
  await input.press('ArrowUp');
  await expect(options.first()).toHaveAttribute('data-selected', 'true');
  await input.fill('Focus');
  await expect(options).toHaveCount(1);
  await expect(options).toContainText('Switch layout to Focus');
  await input.press('Escape');
  await expect(dialog).toBeHidden();
  await expect(page.getByTestId('open-palette')).toBeFocused();
  expect(await page.getByTestId('pending-approval').textContent()).toBe(pendingBefore);

  await page.keyboard.press('Control+Shift+f');
  await expect(page.getByTestId('search-input')).toBeFocused();
  await page.getByTestId('search-input').fill('Shorten');
  await expect(page.getByTestId('task-task-coding-ttl')).toBeVisible();
  await page.getByTestId('search-input').fill('');

  await page.keyboard.press('Control+k');
  const reopened = page.getByRole('dialog', { name: 'Command palette' });
  await reopened.getByLabel('Filter commands').fill('control center');
  await reopened.getByLabel('Filter commands').press('Enter');
  await expect(root).toHaveAttribute('data-layout', 'control-center');
  expect(await page.getByTestId('pending-approval').textContent()).toBe(pendingBefore);

  await openSettings(page, 'shortcuts');
  const shortcut = page.getByTestId('shortcut-input-palette');
  await shortcut.fill('Ctrl+P');
  await shortcut.press('Enter');
  await expect(page.getByTestId('shortcut-message')).toHaveCount(0);
  await closeSettings(page);
  await page.keyboard.press('Control+k');
  await expect(page.getByRole('dialog', { name: 'Command palette' })).toBeHidden();
  await page.keyboard.press('Control+p');
  await expect(page.getByRole('dialog', { name: 'Command palette' })).toBeVisible();
  await page.keyboard.press('Escape');
  await expect(page.getByRole('dialog', { name: 'Command palette' })).toBeHidden();

  await openSettings(page, 'shortcuts');
  const inspectorShortcut = page.getByTestId('shortcut-input-toggleInspector');
  await inspectorShortcut.fill('Ctrl+B');
  await inspectorShortcut.press('Enter');
  await expect(page.getByTestId('shortcut-message')).toContainText('interface_shortcut_conflict');

  await page.getByRole('button', { name: 'Restore default shortcuts' }).click();
  await closeSettings(page);
  await page.keyboard.press('Control+k');
  await expect(page.getByRole('dialog', { name: 'Command palette' })).toBeVisible();
  await page.keyboard.press('Escape');
  expect(await page.getByTestId('pending-approval').textContent()).toBe(pendingBefore);
});

test('replays recorded events from signed cursors and fails closed visibly', async ({ page }) => {
  await page.getByTestId('scenario-coding').click();
  await page.getByTestId('replay-probe-saved').click();
  await expect(page.getByTestId('replay-success')).toContainText('3 events');
  await expect(page.getByTestId('replay-seq-list')).toHaveText('6, 7, 8');
  await expect(page.getByTestId('replay-success')).toContainText('No gaps or duplicates');
  await expect(page.getByTestId('resync-banner')).toHaveCount(0);

  const pendingBefore = await page.getByTestId('pending-approval').textContent();
  const cases = [
    ['tampered', 'interface_cursor_tampered'],
    ['cross-project', 'interface_cursor_cross_project'],
    ['cross-task', 'interface_cursor_cross_task'],
    ['malformed', 'interface_cursor_malformed'],
    ['future', 'interface_cursor_future'],
    ['resync', 'interface_resync_required'],
  ] as const;
  for (const [probe, reason] of cases) {
    await page.getByTestId(`replay-probe-${probe}`).click();
    await expect(page.getByTestId('replay-resync')).toHaveAttribute('data-resync-reason', reason);
    await expect(page.getByTestId('resync-banner')).toBeVisible();
    await expect(page.getByTestId('resync-banner')).toHaveAttribute('data-resync-reason', reason);
    await expect(page.getByTestId('replay-success')).toHaveCount(0);
  }
  expect(await page.evaluate(() => document.body.innerText)).not.toContain(HIDDEN_MARKER);
  expect(await page.content()).not.toContain(HIDDEN_MARKER);

  await page.getByTestId('layout-preset-focus').click();
  await expect(page.getByTestId('resync-banner')).toHaveAttribute(
    'data-resync-reason',
    'interface_resync_required',
  );
  await expect(page.getByTestId('replay-resync')).toBeVisible();
  expect(await page.getByTestId('pending-approval').textContent()).toBe(pendingBefore);
  const stored = await page.evaluate(() =>
    JSON.parse(localStorage.getItem('impkeeper.shell.layout.v1') ?? '{}'),
  );
  expect(JSON.stringify(stored)).not.toContain('resync');
  expect(stored.replayState).toBeUndefined();

  const axe = await new AxeBuilder({ page })
    .withTags(['wcag2a', 'wcag2aa', 'wcag21a', 'wcag21aa', 'wcag22aa'])
    .analyze();
  expect(axe.violations).toEqual([]);

  await page.getByTestId('replay-probe-from-start').click();
  await expect(page.getByTestId('replay-success')).toContainText('No gaps or duplicates');
  await expect(page.getByTestId('replay-seq-list')).toHaveText('5, 6, 7, 8');
  await expect(page.getByTestId('resync-banner')).toHaveCount(0);

  await page.getByTestId('replay-probe-tampered').click();
  await expect(page.getByTestId('resync-banner')).toBeVisible();
  await page.getByTestId('scenario-question').click();
  await expect(page.getByTestId('resync-banner')).toHaveCount(0);
});

test('automated accessibility checks pass across every palette and appearance', async ({
  page,
}) => {
  test.setTimeout(120_000);
  for (const family of ['relay', 'ion', 'pulsar', 'phosphor'] as const) {
    for (const appearance of ['dark', 'light'] as const) {
      await clickSetting(page, `family-${family}`);
      await clickSetting(page, `appearance-${appearance}`);
      await page.getByTestId('scenario-coding').click();
      const results = await new AxeBuilder({ page })
        .withTags(['wcag2a', 'wcag2aa', 'wcag21a', 'wcag21aa', 'wcag22aa'])
        .analyze();
      const summary = results.violations
        .map(
          (violation) =>
            `${violation.id}: ${violation.nodes.map((node) => node.target).join(' | ')}`,
        )
        .join('; ');
      expect(results.violations, `${family}/${appearance}: ${summary}`).toEqual([]);
    }
  }
});

test('keyboard-only focus is visible and status is never colour alone', async ({ page }) => {
  await page.keyboard.press('Tab');
  const focused = await page.evaluate(() => {
    const active = document.activeElement;
    return active ? { tag: active.tagName, testId: active.getAttribute('data-testid') } : null;
  });
  expect(focused?.tag).toBe('A');
  await page.keyboard.press('Tab');
  const focusVisible = await page.evaluate(() => {
    const active = document.activeElement as HTMLElement | null;
    if (!active) {
      return null;
    }
    const style = getComputedStyle(active);
    return { outlineStyle: style.outlineStyle, outlineWidth: style.outlineWidth };
  });
  expect(focusVisible?.outlineStyle).toBe('solid');
  expect(focusVisible?.outlineWidth).not.toBe('0px');

  const pill = page.locator('.sb-pill').first();
  await expect(pill.locator('.ph')).toHaveCount(1);
  await expect(pill.locator('.sb-pill-label')).not.toBeEmpty();
});

test('small viewports avoid horizontal overflow and reduced motion disables transitions', async ({
  page,
}) => {
  await page.setViewportSize({ width: 640, height: 900 });
  const overflow = await page.evaluate(
    () => document.documentElement.scrollWidth - document.documentElement.clientWidth,
  );
  expect(overflow).toBeLessThanOrEqual(1);

  // Below 1100px the responsive CSS hides the palette button labels; each
  // family button must keep an accessible name through aria-label (found by
  // the WebKitGTK desktop smoke test at its narrow default viewport).
  await openSettings(page);
  for (const [family, label] of [
    ['relay', 'Use Relay palette'],
    ['ion', 'Use Ion palette'],
    ['pulsar', 'Use Pulsar palette'],
    ['phosphor', 'Use Phosphor palette'],
  ] as const) {
    await expect(page.getByTestId(`family-${family}`)).toHaveAttribute('aria-label', label);
    await expect(page.getByRole('button', { name: label })).toBeVisible();
  }
  await closeSettings(page);
  await page.getByTestId('scenario-coding').click();
  const narrowAxe = await new AxeBuilder({ page })
    .withTags(['wcag2a', 'wcag2aa', 'wcag21a', 'wcag21aa', 'wcag22aa'])
    .analyze();
  expect(narrowAxe.violations).toEqual([]);

  await page.emulateMedia({ reducedMotion: 'reduce' });
  await page.reload();
  await expect(page.getByTestId('shell-root')).toHaveAttribute('data-reduce-motion', 'true');
  const duration = await page
    .getByTestId('layout-preset-focus')
    .evaluate((element) => getComputedStyle(element).transitionDuration);
  expect(duration).toBe('0s');

  await openSettings(page, 'motion');
  await page.getByTestId('reduce-motion-sim').check();
  await expect(page.getByTestId('motion-state')).toContainText('Reduced motion active');
});

test('signature layout defaults, layout visible elements and contextual surfacing stay permission-neutral', async ({
  page,
}) => {
  const root = page.getByTestId('shell-root');
  await expect(root).toHaveAttribute('data-template', 'signature');

  await openSettings(page, 'layout');
  await expect(page.getByTestId('layout-template')).toContainText('Signature');
  await expect(page.getByTestId('layout-template')).toContainText('profile-local');
  for (const element of ['projectList', 'inspector', 'activity']) {
    await expect(page.getByTestId(`layout-visible-${element}`)).toBeChecked();
  }
  await closeSettings(page);

  await page.getByTestId('scenario-coding').click();
  await expect(page.getByTestId('pending-approval')).toContainText('Pending approval');
  await expect(page.getByTestId('surfacing-zone')).toHaveCount(0);
  const simBefore = await root.getAttribute('data-scenario-sim');
  expect(simBefore).toBeTruthy();

  await openSettings(page, 'layout');
  for (const element of ['projectList', 'inspector', 'activity']) {
    await page.getByTestId(`layout-visible-${element}`).uncheck();
  }
  await closeSettings(page);
  await expect(page.getByTestId('project-nav')).toBeHidden();
  await expect(page.getByTestId('inspector')).toBeHidden();
  await expect(page.getByRole('region', { name: 'Grouped activity' })).toHaveCount(0);
  expect(await root.getAttribute('data-scenario-sim')).toBe(simBefore);

  const safety = page.getByTestId('safety-bar');
  await expect(safety).toBeVisible();
  await expect(page.getByTestId('safety-project')).toContainText('Tidepool');
  await expect(page.getByTestId('safety-run-state')).toContainText('Waiting for approval');
  await expect(page.getByTestId('safety-approvals')).toHaveAttribute('data-pending', 'true');
  await expect(page.getByTestId('safety-emergency')).toContainText('Emergency stop');
  await expect(
    page.getByRole('button', { name: /^(approve|deny|pause|stop|cancel|steer)/i }),
  ).toHaveCount(0);

  const chip = page.getByTestId('surfaced-changedFiles');
  await expect(chip).toBeVisible();
  await expect(chip).toContainText('Changed files');
  await expect(
    page.getByTestId('surfacing-zone').locator('button, a, input, select, textarea, [tabindex]'),
  ).toHaveCount(0);
  expect(
    await page
      .getByTestId('surfacing-zone')
      .evaluate((element) => getComputedStyle(element).position),
  ).toBe('absolute');
  await expect(page.getByTestId('surfacing-announcement')).toHaveAttribute('aria-live', 'polite');
  await expect(page.getByTestId('surfacing-announcement')).toHaveText(
    'Surfaced: Changed files: 2 changed',
  );
  await expect(page.getByTestId('inspector')).toBeHidden();
  await expect(chip).toHaveCount(1);

  const stored = await page.evaluate(() =>
    JSON.parse(localStorage.getItem('impkeeper.shell.layout.v1') ?? '{}'),
  );
  expect(stored.template).toBe('signature');
  expect(stored.visible).toEqual({ projectList: false, inspector: false, activity: false });
  expect(stored.scenarioId).toBeUndefined();
  expect(stored.pendingApproval).toBeUndefined();

  await page.reload();
  await expect(page.getByTestId('shell-root')).toHaveAttribute('data-template', 'signature');
  await expect(page.getByTestId('project-nav')).toBeHidden();
  await expect(page.getByTestId('inspector')).toBeHidden();
  await expect(page.getByTestId('safety-bar')).toBeVisible();
  // The project nav is hidden, so select the coding scenario through the
  // command palette to give the hidden-inspector chip its backing state.
  await page.getByTestId('open-palette').click();
  const palette = page.getByRole('dialog', { name: 'Command palette' });
  await palette.getByLabel('Filter commands').fill('Keep tide readings fresh');
  await palette.getByLabel('Filter commands').press('Enter');
  await expect(page.getByTestId('surfaced-changedFiles')).toBeVisible();

  await openSettings(page, 'layout');
  await page.getByTestId('settings-reset-layout').click();
  await closeSettings(page);
  await expect(page.getByTestId('project-nav')).toBeVisible();
  await expect(page.getByTestId('inspector')).toBeVisible();
  await expect(page.getByRole('region', { name: 'Grouped activity' })).toHaveCount(1);
  await expect(page.getByTestId('surfaced-changedFiles')).toHaveCount(0);
  const restored = await page.evaluate(() =>
    JSON.parse(localStorage.getItem('impkeeper.shell.layout.v1') ?? '{}'),
  );
  expect(restored.template).toBe('signature');
  expect(restored.visible).toEqual({ projectList: true, inspector: true, activity: true });
});
