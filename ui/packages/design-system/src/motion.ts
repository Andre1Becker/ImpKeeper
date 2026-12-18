import { EASINGS, MOTION_DURATIONS, type MotionCatalogue } from './tokens';

export interface MotionResolution {
  catalogue: MotionCatalogue;
  reducedMotion: boolean;
  transitionsEnabled: boolean;
  useSpring: boolean;
  durationFeedbackMs: number;
  durationPanelMs: number;
  easing: string;
}

/**
 * Catalogue B (`expressive`) is the default with spring-eased transitions;
 * catalogue A (`calm`) uses calm timing without springs. Shared-element
 * morphing is not implemented in this sub-slice and stays carried forward.
 * Reduced motion (system preference or the explicit
 * simulation flag) disables all non-essential motion.
 */
export function resolveMotion(
  catalogue: MotionCatalogue,
  prefersReducedMotion: boolean,
  simulateReducedMotion = false,
): MotionResolution {
  const reducedMotion = prefersReducedMotion || simulateReducedMotion;
  if (reducedMotion) {
    return {
      catalogue,
      reducedMotion: true,
      transitionsEnabled: false,
      useSpring: false,
      durationFeedbackMs: 0,
      durationPanelMs: 0,
      easing: 'linear',
    };
  }
  if (catalogue === 'calm') {
    return {
      catalogue,
      reducedMotion: false,
      transitionsEnabled: true,
      useSpring: false,
      durationFeedbackMs: MOTION_DURATIONS.feedback,
      durationPanelMs: MOTION_DURATIONS.panelMin,
      easing: EASINGS.out,
    };
  }
  return {
    catalogue,
    reducedMotion: false,
    transitionsEnabled: true,
    useSpring: true,
    durationFeedbackMs: MOTION_DURATIONS.feedback,
    durationPanelMs: MOTION_DURATIONS.panel,
    easing: EASINGS.spring,
  };
}
