import { fireEvent, screen } from '@testing-library/react';

export type SettingsTab = 'appearance' | 'motion' | 'layout' | 'shortcuts';

/** Opens the Settings window (if closed) on the given topic. */
export function openSettings(tab: SettingsTab = 'appearance'): void {
  if (!screen.queryByTestId('settings-dialog')) {
    fireEvent.click(screen.getByTestId('open-settings'));
  }
  fireEvent.click(screen.getByTestId(`settings-tab-${tab}`));
}

export function closeSettings(): void {
  fireEvent.click(screen.getByTestId('settings-close'));
}

/** Clicks one Settings control; closes the window again if this call opened it. */
export function clickSetting(testId: string): void {
  const wasOpen = screen.queryByTestId('settings-dialog') !== null;
  openSettings(
    testId.startsWith('motion-') || testId === 'reduce-motion-sim' ? 'motion' : 'appearance',
  );
  fireEvent.click(screen.getByTestId(testId));
  if (!wasOpen) {
    closeSettings();
  }
}
