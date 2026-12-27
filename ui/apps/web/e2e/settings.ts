import type { Page } from 'playwright/test';

export type SettingsTab = 'appearance' | 'motion' | 'layout' | 'shortcuts';

/** Opens the Settings window (if closed) on the given topic. */
export async function openSettings(page: Page, tab: SettingsTab = 'appearance'): Promise<void> {
  if (!(await page.getByTestId('settings-dialog').isVisible())) {
    await page.getByTestId('open-settings').click();
  }
  await page.getByTestId(`settings-tab-${tab}`).click();
}

export async function closeSettings(page: Page): Promise<void> {
  await page.getByTestId('settings-close').click();
}

/** Clicks one Settings control; closes the window again if this call opened it. */
export async function clickSetting(page: Page, testId: string): Promise<void> {
  const motion = testId.startsWith('motion-') || testId === 'reduce-motion-sim';
  const wasOpen = await page.getByTestId('settings-dialog').isVisible();
  await openSettings(page, motion ? 'motion' : 'appearance');
  await page.getByTestId(testId).click();
  if (!wasOpen) {
    await closeSettings(page);
  }
}
