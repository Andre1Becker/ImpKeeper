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
 * Catalogue B (`expressive`) is the default with spring-eased transitions and
 * shared-element morphing between views; catalogue A (`calm`) uses calm timing
 * without springs or morphing. Reduced motion (system preference or the
 * explicit simulation flag) disables all non-essential motion, including the
 * view morph.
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

/** Fixed reasons a view switch runs without a shared-element morph. */
export const VIEW_MORPH_REASONS = ['reduced-motion', 'calm-catalogue', 'no-selected-task'] as const;

export type ViewMorphReason = (typeof VIEW_MORPH_REASONS)[number];

/** Fixed reason when the runtime finds no usable shared anchor to morph. */
export const VIEW_MORPH_NO_SHARED_ELEMENT = 'no-shared-element' as const;

export type ViewMorphPlainReason = ViewMorphReason | typeof VIEW_MORPH_NO_SHARED_ELEMENT;

export type ViewMorphStatus = 'idle' | 'morph' | 'plain';

export type ViewMorphPlan =
  | { kind: 'morph'; durationMs: number; easing: string }
  | { kind: 'plain'; reason: ViewMorphReason };

export interface ViewMorphRect {
  left: number;
  top: number;
  width: number;
  height: number;
}

export interface ViewMorphKeyframe {
  transform: string;
  transformOrigin: 'left top';
}

/** Transform origin shared by both morph keyframes (the measured rectangle is top-left anchored). */
export const VIEW_MORPH_TRANSFORM_ORIGIN = 'left top' as const;

/**
 * Decides whether a view switch may morph the shared selected-task anchor.
 * Order is contract: reduced motion (either catalogue), then the calm
 * catalogue, then a missing selection; only catalogue B with reduced motion
 * off and a selected task resolves to `morph` with the spring tokens.
 */
export function resolveViewMorph(
  motion: MotionResolution,
  selectedTaskId: string | null,
): ViewMorphPlan {
  if (motion.reducedMotion) {
    return { kind: 'plain', reason: 'reduced-motion' };
  }
  if (motion.catalogue === 'calm') {
    return { kind: 'plain', reason: 'calm-catalogue' };
  }
  if (selectedTaskId === null || selectedTaskId.length === 0) {
    return { kind: 'plain', reason: 'no-selected-task' };
  }
  return { kind: 'morph', durationMs: MOTION_DURATIONS.spring, easing: EASINGS.spring };
}

function isPositiveFiniteNumber(value: unknown): value is number {
  return typeof value === 'number' && Number.isFinite(value) && value > 0;
}

function isFiniteNumber(value: unknown): value is number {
  return typeof value === 'number' && Number.isFinite(value);
}

function isMorphRect(rect: unknown): rect is ViewMorphRect {
  if (typeof rect !== 'object' || rect === null) {
    return false;
  }
  const candidate = rect as ViewMorphRect;
  return (
    isFiniteNumber(candidate.left) &&
    isFiniteNumber(candidate.top) &&
    isPositiveFiniteNumber(candidate.width) &&
    isPositiveFiniteNumber(candidate.height)
  );
}

function formatMorphNumber(value: number): string {
  const rounded = Math.round(value * 1000) / 1000;
  return Object.is(rounded, -0) ? '0' : String(rounded);
}

/**
 * Inverse-transform keyframes from the outgoing to the incoming measured
 * rectangle (transform-origin is `left top`, the animation ends at
 * `transform: none`). Fails closed to `null` for any malformed rectangle so
 * the caller runs no animation. Never mutates its inputs.
 */
export function viewMorphKeyframes(
  from: ViewMorphRect,
  to: ViewMorphRect,
): [ViewMorphKeyframe, ViewMorphKeyframe] | null {
  if (!isMorphRect(from) || !isMorphRect(to)) {
    return null;
  }
  const dx = from.left - to.left;
  const dy = from.top - to.top;
  const sx = from.width / to.width;
  const sy = from.height / to.height;
  if (![dx, dy, sx, sy].every((value) => Number.isFinite(value))) {
    return null;
  }
  return [
    {
      transform: `translate(${formatMorphNumber(dx)}px, ${formatMorphNumber(dy)}px) scale(${formatMorphNumber(sx)}, ${formatMorphNumber(sy)})`,
      transformOrigin: VIEW_MORPH_TRANSFORM_ORIGIN,
    },
    { transform: 'none', transformOrigin: VIEW_MORPH_TRANSFORM_ORIGIN },
  ];
}
