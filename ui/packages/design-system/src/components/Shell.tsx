import {
  useCallback,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  type CSSProperties,
  type KeyboardEvent as ReactKeyboardEvent,
} from 'react';
import { groupActivity } from '../activity';
import {
  appendOwnerInteraction,
  inspectItem,
  openApprovalDetails,
  openFinishedTaskDetails,
  parseAchievementPage,
  replayActivityStream,
  type OwnerInteractionBuildResult,
  type OwnerInteractionRecord,
} from '../achievements';
import { checkCustomAccent } from '../contrast';
import { fixtureEtaReference, type EtaRenderContext } from '../eta';
import type { EventEnvelope } from '../events';
import type { ShellFixture } from '../fixtures';
import {
  buildReplayProbes,
  replayFixtureTask,
  resyncReasonLabel,
  type ReplayProbe,
  type ReplayProbeId,
  type ReplayResult,
} from '../replay';
import {
  defaultLayoutState,
  LAYOUT_PRESET_LABELS,
  LAYOUT_PRESETS,
  LAYOUT_STATE_INVALID,
  LAYOUT_STORAGE_KEY,
  PANEL_BOUNDS,
  parseLayoutState,
  resizePanel,
  serializeLayoutState,
  setLayoutPreset,
  setPanelCollapsed,
  togglePanel,
  type AppearanceSetting,
  type LayoutParseResult,
  type ShellLayoutState,
} from '../layout';
import { readWithLegacyTakeover, removeLegacyStorageKey } from '../storage';
import {
  resolveMotion,
  resolveViewMorph,
  VIEW_MORPH_NO_SHARED_ELEMENT,
  viewMorphKeyframes,
  type ViewMorphPlainReason,
  type ViewMorphRect,
  type ViewMorphStatus,
} from '../motion';
import {
  officeReplayPoints,
  officeReplayProjection,
  type OfficeProjectionInput,
  type OfficeWorker,
} from '../office';
import {
  DEFAULT_SHORTCUTS,
  matchShortcut,
  SHORTCUT_ACTION_LABELS,
  SHORTCUT_ACTIONS,
  validateShortcutMap,
  type ShortcutAction,
  type ShortcutMap,
} from '../shortcuts';
import { resolveAppearance, resolveTheme, THEME_ATTRIBUTES, themeStyle } from '../theme';
import {
  APPEARANCES,
  MOTION_CATALOGUES,
  PALETTE_FAMILIES,
  type Appearance,
  type PaletteFamily,
} from '../tokens';
import {
  chunkIntervalMs,
  CODING_APPROVED_STATUS_LABEL,
  CODING_DENIED_STATUS_LABEL,
  codingOutcomeLabel,
  GOAL_COMPLETE_STATUS_LABEL,
  GOAL_PREREQUISITE_STATUS_LABEL,
  goalGateLabel,
  goalVerificationEnabled,
  initialScenarioSimState,
  nextCodingSimState,
  nextGoalSimState,
  QUESTION_STREAM_COMPLETE_LABEL,
  QUESTION_STREAM_STARTED_LABEL,
  resetScenarioSimState,
  scenarioAnswerChunks,
  scenarioSimToken,
  type GoalSimAction,
  type ScenarioSimState,
} from '../scenario';
import { ActivityPanel } from './ActivityPanel';
import { AchievementToast, AchievementsPage, ProfileEntry, ProfileMenu } from './Achievements';
import { CommandPalette, type PaletteCommand } from './CommandPalette';
import { EtaDetailSection } from './Eta';
import { KnowledgeView } from './KnowledgeView';
import { VaultView } from './VaultView';
import { ExtensionView } from './ExtensionView';
import { SecurityView } from './SecurityView';
import { AnalyticsView } from './AnalyticsView';
import { SchedulerView } from './SchedulerView';
import { OptimizationView } from './OptimizationView';
import { ModelDisplay, ModelQuotaDetailSection } from './ModelDisplay';
import { OfficeView, OfficeWorkerSection } from './OfficeView';
import { AgentsTaskView, GoalsTaskView, GraphTaskView } from './OrchestratorViews';
import { Resizer } from './Resizer';
import { StatusPill } from './StatusPill';
import {
  BoardTaskView,
  ListTaskView,
  TaskDetailSection,
  TaskViewSwitcher,
  TimelineTaskView,
} from './TaskViews';
import {
  buildTaskRow,
  buildTaskRows,
  DEFAULT_TASK_VIEW,
  filterTasksByQuery,
  type TaskViewId,
} from '../views';

export interface ShellProps {
  fixture: ShellFixture;
  /** IANA time zone for ETA clock times; defaults to the user's local time zone. */
  timeZone?: string;
}

interface ShellReplayState {
  probeId: ReplayProbeId;
  taskId: string;
  result: ReplayResult;
}

function readStoredLayout(): LayoutParseResult {
  try {
    if (typeof window !== 'undefined' && window.localStorage) {
      return parseLayoutState(readWithLegacyTakeover(window.localStorage, LAYOUT_STORAGE_KEY));
    }
  } catch {
    return { state: defaultLayoutState(), error: LAYOUT_STATE_INVALID };
  }
  return parseLayoutState(null);
}

function useMediaQuery(query: string): boolean {
  const [matches, setMatches] = useState(() => {
    if (typeof window === 'undefined' || typeof window.matchMedia !== 'function') {
      return false;
    }
    return window.matchMedia(query).matches;
  });
  useEffect(() => {
    if (typeof window === 'undefined' || typeof window.matchMedia !== 'function') {
      return;
    }
    const media = window.matchMedia(query);
    const onChange = () => setMatches(media.matches);
    onChange();
    media.addEventListener('change', onChange);
    return () => media.removeEventListener('change', onChange);
  }, [query]);
  return matches;
}

const FAMILY_LABELS: Record<PaletteFamily, string> = {
  relay: 'Relay',
  ion: 'Ion',
  pulsar: 'Pulsar',
  phosphor: 'Phosphor',
};

const APPEARANCE_LABELS: Record<Appearance | 'system', string> = {
  dark: 'Dark',
  light: 'Light',
  system: 'System',
};

export function Shell({ fixture, timeZone }: ShellProps) {
  const [layoutResult, setLayoutResult] = useState<LayoutParseResult>(() => readStoredLayout());
  const layout = layoutResult.state;
  const updateLayout = useCallback((next: ShellLayoutState) => {
    setLayoutResult({ state: next, error: null });
  }, []);

  useEffect(() => {
    try {
      window.localStorage.setItem(LAYOUT_STORAGE_KEY, serializeLayoutState(layout));
      removeLegacyStorageKey(window.localStorage, LAYOUT_STORAGE_KEY);
    } catch {
      // Persistence failure never changes shell state or authority.
    }
  }, [layout]);

  const firstScenario = fixture.scenarios[0];
  const [scenarioId, setScenarioId] = useState<string>(() => firstScenario?.id ?? '');
  const scenario =
    fixture.scenarios.find((candidate) => candidate.id === scenarioId) ?? firstScenario;
  const [selectedTaskId, setSelectedTaskId] = useState<string | null>(
    () => firstScenario?.tasks[0]?.id ?? null,
  );
  const selectedTask =
    scenario?.tasks.find((task) => task.id === selectedTaskId) ?? scenario?.tasks[0];

  const [taskView, setTaskView] = useState<TaskViewId>(DEFAULT_TASK_VIEW);
  const [viewMorph, setViewMorph] = useState<{
    status: ViewMorphStatus;
    reason: ViewMorphPlainReason | null;
  }>({ status: 'idle', reason: null });
  const [paletteOpen, setPaletteOpen] = useState(false);
  const [replayState, setReplayState] = useState<ShellReplayState | null>(null);
  const [officeReplaySeq, setOfficeReplaySeq] = useState<number | null>(null);
  const [officeMotionUserPaused, setOfficeMotionUserPaused] = useState(false);
  const [selectedOfficeWorkerId, setSelectedOfficeWorkerId] = useState<string | null>(null);
  const [searchQuery, setSearchQuery] = useState('');
  const [accentInput, setAccentInput] = useState<string>(
    () => layoutResult.state.customAccent ?? '#78B5FF',
  );
  const [searchFocusTick, setSearchFocusTick] = useState(0);
  const [shortcutDrafts, setShortcutDrafts] = useState<ShortcutMap>({ ...DEFAULT_SHORTCUTS });
  const [shortcutMessage, setShortcutMessage] = useState<string | null>(null);
  const [profileMenuOpen, setProfileMenuOpen] = useState(false);
  const [achievementsOpen, setAchievementsOpen] = useState(false);
  const [noticesSeen, setNoticesSeen] = useState(false);
  const [ownerInteractions, setOwnerInteractions] = useState<OwnerInteractionRecord[]>([]);
  const [approvalDetailsOpen, setApprovalDetailsOpen] = useState(false);
  const [simState, setSimState] = useState<ScenarioSimState>(() => initialScenarioSimState());
  const [activeModelAccountId, setActiveModelAccountId] = useState<string | null>(
    () => fixture.modelDisplay?.activeAccountId ?? null,
  );
  const [streamedChunkCount, setStreamedChunkCount] = useState(0);
  const [simStatus, setSimStatus] = useState('');
  const [reviewOpen, setReviewOpen] = useState(false);
  const [reviewFileIndex, setReviewFileIndex] = useState(0);

  const paletteTriggerRef = useRef<HTMLButtonElement | null>(null);
  const profileEntryRef = useRef<HTMLButtonElement | null>(null);
  const achievementsHeadingRef = useRef<HTMLHeadingElement | null>(null);
  const previousFocusRef = useRef<HTMLElement | null>(null);
  const searchRef = useRef<HTMLInputElement | null>(null);
  const mainRef = useRef<HTMLDivElement | null>(null);
  const pendingMorphRef = useRef<{
    taskId: string;
    from: ViewMorphRect;
    durationMs: number;
    easing: string;
  } | null>(null);
  const morphAnimationRef = useRef<{ cancel: () => void } | null>(null);
  const reviewTriggerRef = useRef<HTMLButtonElement | null>(null);
  const reviewDialogRef = useRef<HTMLDivElement | null>(null);
  const pendingApprovalCardRef = useRef<HTMLDivElement | null>(null);

  const systemDark = useMediaQuery('(prefers-color-scheme: dark)');
  const systemReducedMotion = useMediaQuery('(prefers-reduced-motion: reduce)');

  const resolvedAppearance = resolveAppearance(layout.appearance, systemDark);
  const baseTokens = resolveTheme(layout.family, resolvedAppearance, null).theme.tokens;
  const resolution = resolveTheme(layout.family, resolvedAppearance, layout.customAccent);
  const theme = themeStyle(resolution);
  const motion = resolveMotion(layout.motion, systemReducedMotion, layout.simulateReducedMotion);
  const officeMotionPaused = motion.reducedMotion || officeMotionUserPaused;

  const morphAnchorElement = (taskId: string): HTMLElement | null => {
    if (typeof document === 'undefined') {
      return null;
    }
    const anchors = document.querySelectorAll<HTMLElement>('[data-view-morph-anchor]');
    for (let index = 0; index < anchors.length; index += 1) {
      const anchor = anchors.item(index);
      if (anchor !== null && anchor.getAttribute('data-view-morph-anchor') === taskId) {
        return anchor;
      }
    }
    return null;
  };
  const measureMorphAnchor = (taskId: string): ViewMorphRect | null => {
    const anchor = morphAnchorElement(taskId);
    if (anchor === null) {
      return null;
    }
    const rect = anchor.getBoundingClientRect();
    return { left: rect.left, top: rect.top, width: rect.width, height: rect.height };
  };
  const resetViewMorph = useCallback(() => {
    pendingMorphRef.current = null;
    const current = morphAnimationRef.current;
    morphAnimationRef.current = null;
    if (current !== null) {
      current.cancel();
    }
    if (typeof document !== 'undefined') {
      const active = document.querySelectorAll<HTMLElement>('[data-morph-active]');
      for (let index = 0; index < active.length; index += 1) {
        active.item(index)?.removeAttribute('data-morph-active');
      }
    }
    setViewMorph({ status: 'idle', reason: null });
  }, []);
  const switchTaskView = (next: TaskViewId) => {
    if (next === taskView) {
      return;
    }
    const taskId = selectedTask?.id ?? null;
    const plan = resolveViewMorph(motion, taskId);
    if (plan.kind === 'plain') {
      pendingMorphRef.current = null;
      setViewMorph({ status: 'plain', reason: plan.reason });
      setTaskView(next);
      return;
    }
    const from = taskId === null ? null : measureMorphAnchor(taskId);
    if (taskId === null || from === null) {
      pendingMorphRef.current = null;
      setViewMorph({ status: 'plain', reason: VIEW_MORPH_NO_SHARED_ELEMENT });
    } else {
      pendingMorphRef.current = {
        taskId,
        from,
        durationMs: plan.durationMs,
        easing: plan.easing,
      };
    }
    setTaskView(next);
  };
  useLayoutEffect(() => {
    const pending = pendingMorphRef.current;
    pendingMorphRef.current = null;
    const previous = morphAnimationRef.current;
    morphAnimationRef.current = null;
    if (previous !== null) {
      previous.cancel();
    }
    if (pending === null) {
      return;
    }
    const anchor = morphAnchorElement(pending.taskId);
    if (anchor === null) {
      setViewMorph({ status: 'plain', reason: VIEW_MORPH_NO_SHARED_ELEMENT });
      return;
    }
    const rect = anchor.getBoundingClientRect();
    const keyframes = viewMorphKeyframes(pending.from, {
      left: rect.left,
      top: rect.top,
      width: rect.width,
      height: rect.height,
    });
    if (keyframes === null || typeof anchor.animate !== 'function') {
      setViewMorph({ status: 'plain', reason: VIEW_MORPH_NO_SHARED_ELEMENT });
      return;
    }
    let animation: Animation;
    try {
      const frames: Keyframe[] = keyframes.map((frame) => ({
        transform: frame.transform,
        transformOrigin: frame.transformOrigin,
      }));
      animation = anchor.animate(frames, {
        duration: pending.durationMs,
        easing: pending.easing,
        delay: 0,
        fill: 'none',
      });
    } catch {
      setViewMorph({ status: 'plain', reason: VIEW_MORPH_NO_SHARED_ELEMENT });
      return;
    }
    morphAnimationRef.current = animation;
    anchor.setAttribute('data-morph-active', 'true');
    setViewMorph({ status: 'morph', reason: null });
    const clearActive = () => {
      anchor.removeAttribute('data-morph-active');
      if (morphAnimationRef.current === animation) {
        morphAnimationRef.current = null;
      }
    };
    if (typeof animation.finished?.then === 'function') {
      animation.finished.then(clearActive, clearActive);
    } else {
      clearActive();
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [taskView]);

  const achievementParse = useMemo(() => {
    if (fixture.achievements === null || fixture.achievements === undefined) {
      return null;
    }
    return parseAchievementPage(fixture.achievements);
  }, [fixture.achievements]);
  const achievementPage = achievementParse?.ok ? achievementParse.value : null;
  const achievementError = achievementParse && !achievementParse.ok ? achievementParse.label : null;
  const unseenCount = achievementPage && !noticesSeen ? achievementPage.unseen_count : 0;

  const recordOwnerInteraction = useCallback((result: OwnerInteractionBuildResult) => {
    if (!result.ok) {
      return;
    }
    setOwnerInteractions((current) => {
      const next = appendOwnerInteraction(current, result.value);
      return next.ok ? next.value : current;
    });
  }, []);

  useEffect(() => {
    if (achievementsOpen) {
      achievementsHeadingRef.current?.focus();
    }
  }, [achievementsOpen]);

  const openProfileMenu = () => setProfileMenuOpen((open) => !open);
  const closeProfileMenu = () => {
    setProfileMenuOpen(false);
    profileEntryRef.current?.focus();
  };
  const openAchievements = () => {
    setProfileMenuOpen(false);
    setAchievementsOpen(true);
    if (achievementsOpen) {
      achievementsHeadingRef.current?.focus();
    }
  };
  const closeAchievements = () => {
    setAchievementsOpen(false);
    profileEntryRef.current?.focus();
  };
  const markNoticesSeen = () => setNoticesSeen(true);

  const rootStyle = {
    ...theme.variables,
    '--left-track': layout.panels.leftCollapsed ? '0px' : `${layout.panels.leftWidth}px`,
    '--right-track': layout.panels.rightCollapsed ? '0px' : `${layout.panels.rightWidth}px`,
  } as CSSProperties;

  useEffect(() => {
    const root = document.documentElement;
    root.setAttribute(THEME_ATTRIBUTES.family, theme.family);
    root.setAttribute(THEME_ATTRIBUTES.appearance, theme.appearance);
    root.setAttribute(THEME_ATTRIBUTES.layout, layout.preset);
    root.setAttribute(THEME_ATTRIBUTES.motion, motion.catalogue);
    root.setAttribute(THEME_ATTRIBUTES.reduceMotion, motion.reducedMotion ? 'true' : 'false');
    return () => {
      root.removeAttribute(THEME_ATTRIBUTES.family);
      root.removeAttribute(THEME_ATTRIBUTES.appearance);
      root.removeAttribute(THEME_ATTRIBUTES.layout);
      root.removeAttribute(THEME_ATTRIBUTES.motion);
      root.removeAttribute(THEME_ATTRIBUTES.reduceMotion);
    };
  }, [layout.preset, motion.catalogue, motion.reducedMotion, theme.appearance, theme.family]);

  useEffect(() => {
    if (searchFocusTick > 0 && !layout.panels.leftCollapsed) {
      searchRef.current?.focus();
    }
  }, [searchFocusTick, layout.panels.leftCollapsed]);

  const openPalette = useCallback(() => {
    const active = document.activeElement;
    previousFocusRef.current = active instanceof HTMLElement ? active : paletteTriggerRef.current;
    setPaletteOpen(true);
  }, []);

  const closePalette = useCallback(() => {
    setPaletteOpen(false);
    previousFocusRef.current?.focus();
  }, []);

  const closeReview = useCallback(() => {
    setReviewOpen(false);
    reviewTriggerRef.current?.focus();
  }, []);

  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      const action = matchShortcut(
        {
          key: event.key,
          ctrlKey: event.ctrlKey,
          metaKey: event.metaKey,
          shiftKey: event.shiftKey,
          altKey: event.altKey,
        },
        layout.shortcuts,
      );
      if (!action) {
        return;
      }
      if (action === 'dismiss') {
        if (paletteOpen) {
          event.preventDefault();
          closePalette();
        } else if (reviewOpen) {
          event.preventDefault();
          closeReview();
        }
        return;
      }
      if (reviewOpen) {
        return;
      }
      event.preventDefault();
      if (action === 'palette') {
        openPalette();
      } else if (action === 'toggleSidebar') {
        updateLayout(togglePanel(layout, 'left'));
      } else if (action === 'toggleInspector') {
        updateLayout(togglePanel(layout, 'right'));
      } else if (action === 'search') {
        if (layout.panels.leftCollapsed) {
          updateLayout(setPanelCollapsed(layout, 'left', false));
        }
        setSearchFocusTick((tick) => tick + 1);
      } else if (action === 'resetLayout') {
        resetViewMorph();
        updateLayout(defaultLayoutState());
      }
    };
    window.addEventListener('keydown', onKeyDown);
    return () => window.removeEventListener('keydown', onKeyDown);
  }, [
    closePalette,
    closeReview,
    layout,
    openPalette,
    paletteOpen,
    resetViewMorph,
    reviewOpen,
    updateLayout,
  ]);

  useEffect(() => {
    setShortcutDrafts(layout.shortcuts);
  }, [layout.shortcuts]);

  useEffect(() => {
    if (reviewOpen) {
      reviewDialogRef.current?.focus();
    }
  }, [reviewOpen]);

  const activityStream = useMemo(() => {
    const events: EventEnvelope[] = [];
    const failures: string[] = [];
    for (const task of scenario?.tasks ?? []) {
      const result = replayFixtureTask({
        cursorKey: fixture.replayCursorKey,
        projectId: fixture.projectId,
        taskId: task.id,
        events: task.events,
        retentionFloor: task.retentionFloor,
        cursor: null,
      });
      if (result.kind === 'events') {
        events.push(...result.page.events);
      } else {
        failures.push(result.reason);
      }
    }
    if (failures.length > 0) {
      return { events: [] as EventEnvelope[], failures: [...new Set(failures)] };
    }
    return { events, failures };
  }, [fixture, scenario]);
  const groups = useMemo(() => groupActivity(activityStream.events), [activityStream]);
  const questionAnswerChunks = useMemo(() => {
    if (scenario?.id !== 'question' || !selectedTask) {
      return null;
    }
    const answer = selectedTask.messages.find((message) => message.role === 'assistant');
    return scenarioAnswerChunks(answer?.text ?? null);
  }, [scenario, selectedTask]);

  useEffect(() => {
    if (simState.question !== 'streaming' || questionAnswerChunks === null) {
      return;
    }
    if (streamedChunkCount >= questionAnswerChunks.length) {
      return;
    }
    if (motion.reducedMotion) {
      // Toggling reduced motion mid-stream reveals the remaining chunks
      // immediately without scheduling another timer.
      setStreamedChunkCount(questionAnswerChunks.length);
      setSimState((previous) =>
        previous.question === 'streaming' ? { ...previous, question: 'answered' } : previous,
      );
      setSimStatus(QUESTION_STREAM_COMPLETE_LABEL);
      return;
    }
    const timer = setTimeout(() => {
      const next = streamedChunkCount + 1;
      setStreamedChunkCount(next);
      if (next >= questionAnswerChunks.length) {
        setSimState((previous) =>
          previous.question === 'streaming' ? { ...previous, question: 'answered' } : previous,
        );
        setSimStatus(QUESTION_STREAM_COMPLETE_LABEL);
      }
    }, chunkIntervalMs(motion.reducedMotion));
    return () => clearTimeout(timer);
  }, [simState.question, streamedChunkCount, questionAnswerChunks, motion.reducedMotion]);
  // Office facts: the same replay-validated recorded project stream, task
  // facts and recorded delegation slots the Office projector consumes.
  const officeFacts = useMemo<OfficeProjectionInput | null>(() => {
    if (!scenario) {
      return null;
    }
    // The replay client yields one validated page per task; merge them in
    // ascending recorded `seq` order so an interleaved project stream is not
    // rejected by the strictly-ascending projector (duplicates still fail).
    const orderedEvents = [...activityStream.events].sort((left, right) => left.seq - right.seq);
    return {
      project_id: fixture.projectId,
      events: orderedEvents,
      tasks: scenario.tasks.map((task) => ({ task_id: task.id, status: task.status })),
      slots: scenario.officeSlots.map((slot) => ({
        task_id: slot.taskId,
        slot: slot.slot,
        state: slot.state,
        started_at: slot.startedAt,
        finished_at: slot.finishedAt,
        receipts: slot.receipts,
      })),
    };
  }, [fixture.projectId, scenario, activityStream.events]);
  const officeReplayPointsResult = useMemo(
    () => (officeFacts ? officeReplayPoints(officeFacts) : null),
    [officeFacts],
  );
  const officeReplayPointList = officeReplayPointsResult?.ok ? officeReplayPointsResult.value : [];
  const officeReplayActive =
    officeReplaySeq !== null && officeReplayPointList.some((point) => point.seq === officeReplaySeq)
      ? officeReplaySeq
      : null;
  const officeProjectionResult = useMemo(
    () => (officeFacts ? officeReplayProjection(officeFacts, officeReplayActive) : null),
    [officeFacts, officeReplayActive],
  );
  // Fixture-backed countdown reference: the latest recorded event time of the
  // shown scenario plus elapsed client time. The start instant lives in state,
  // so a re-render never resets the countdown. No server event per second (Q254).
  const [etaStartedAtMs] = useState(() => Date.now());
  const etaContext = useMemo<EtaRenderContext>(
    () => ({
      referenceUnixSeconds: fixtureEtaReference(
        scenario ? scenario.tasks.map((task) => task.events) : [],
      ),
      startedAtMs: etaStartedAtMs,
      ...(timeZone ? { timeZone } : {}),
    }),
    [scenario, etaStartedAtMs, timeZone],
  );
  const taskRows = useMemo(
    () => (scenario ? buildTaskRows(scenario, searchQuery) : []),
    [scenario, searchQuery],
  );
  const selectedRow = useMemo(
    () => (scenario && selectedTask ? buildTaskRow(scenario, selectedTask) : null),
    [scenario, selectedTask],
  );
  const selectedOfficeWorker = useMemo<OfficeWorker | null>(() => {
    if (!officeProjectionResult?.ok || selectedOfficeWorkerId === null) {
      return null;
    }
    return (
      officeProjectionResult.value.workers.find(
        (worker) => worker.worker_id === selectedOfficeWorkerId,
      ) ?? null
    );
  }, [officeProjectionResult, selectedOfficeWorkerId]);
  const selectTask = (taskId: string) => {
    setSelectedOfficeWorkerId(null);
    if (taskId !== selectedTask?.id) {
      setSelectedTaskId(taskId);
      setReplayState(null);
    }
    const task = scenario?.tasks.find((candidate) => candidate.id === taskId);
    recordOwnerInteraction(inspectItem('task', taskId));
    if (task?.status === 'completed') {
      recordOwnerInteraction(openFinishedTaskDetails(taskId));
    }
  };
  const selectOfficeWorker = (worker: OfficeWorker) => {
    if (worker.task_id !== selectedTask?.id) {
      setSelectedTaskId(worker.task_id);
      setReplayState(null);
    }
    setSelectedOfficeWorkerId(worker.worker_id);
    const task = scenario?.tasks.find((candidate) => candidate.id === worker.task_id);
    recordOwnerInteraction(inspectItem('task', worker.task_id));
    if (task?.status === 'completed') {
      recordOwnerInteraction(openFinishedTaskDetails(worker.task_id));
    }
  };
  const selectOfficeReplayPoint = (seq: number | null) => {
    if (seq === null || officeReplayPointList.some((point) => point.seq === seq)) {
      setOfficeReplaySeq(seq);
      if (seq !== null) {
        const latestSeq =
          officeFacts && officeFacts.events.length > 0
            ? officeFacts.events[officeFacts.events.length - 1]!.seq
            : null;
        if (latestSeq !== null) {
          recordOwnerInteraction(replayActivityStream(seq, latestSeq));
        }
      }
    }
  };
  const toggleOfficeMotion = () => {
    if (!motion.reducedMotion) {
      setOfficeMotionUserPaused((current) => !current);
    }
  };

  const replayProbeBuild = useMemo(() => {
    if (!selectedTask) {
      return { ok: true as const, value: [] as ReplayProbe[] };
    }
    return buildReplayProbes({
      cursorKey: fixture.replayCursorKey,
      projectId: fixture.projectId,
      taskId: selectedTask.id,
      events: selectedTask.events,
      retentionFloor: selectedTask.retentionFloor,
      retentionProbe: fixture.retentionProbe,
    });
  }, [fixture, selectedTask]);
  const replayProbes = replayProbeBuild.ok ? replayProbeBuild.value : [];
  const replayProbeFailure = replayProbeBuild.ok ? null : replayProbeBuild.label;

  const runReplay = (probe: ReplayProbe) => {
    const result = replayFixtureTask({
      cursorKey: fixture.replayCursorKey,
      projectId: fixture.projectId,
      taskId: probe.taskId,
      events: probe.events,
      retentionFloor: probe.retentionFloor,
      cursor: probe.cursor,
    });
    setReplayState({ probeId: probe.id, taskId: probe.taskId, result });
  };

  const replayResync =
    replayState && replayState.result.kind === 'resync' ? replayState.result : null;
  const visibleResyncReason = replayResync?.reason ?? replayProbeFailure;

  const accentCheck = checkCustomAccent(baseTokens, accentInput);
  const minimumSurfaceRatio = accentCheck.ok
    ? Math.min(
        accentCheck.ratios.accent_on_bg ?? 0,
        accentCheck.ratios.accent_on_panel ?? 0,
        accentCheck.ratios.accent_on_panel2 ?? 0,
        accentCheck.ratios.accent_on_raised ?? 0,
      )
    : null;

  const resetSimulationForScenario = useCallback((id: string) => {
    setSimState((previous) => resetScenarioSimState(previous, id) ?? initialScenarioSimState());
    setStreamedChunkCount(0);
    setSimStatus('');
    setReviewOpen(false);
    setReviewFileIndex(0);
  }, []);

  const selectScenario = (nextId: string) => {
    const next = fixture.scenarios.find((candidate) => candidate.id === nextId);
    if (!next) {
      return;
    }
    resetViewMorph();
    setScenarioId(next.id);
    setSelectedTaskId(next.tasks[0]?.id ?? null);
    setReplayState(null);
    setOfficeReplaySeq(null);
    setSelectedOfficeWorkerId(null);
    setSearchQuery('');
    setProfileMenuOpen(false);
    setApprovalDetailsOpen(false);
    resetSimulationForScenario(next.id);
  };

  const resetScenario = () => {
    if (firstScenario) {
      setTaskView(DEFAULT_TASK_VIEW);
      setOfficeMotionUserPaused(false);
      setProfileMenuOpen(false);
      setAchievementsOpen(false);
      setApprovalDetailsOpen(false);
      setSimState(initialScenarioSimState());
      setActiveModelAccountId(fixture.modelDisplay?.activeAccountId ?? null);
      selectScenario(firstScenario.id);
    }
  };

  const toggleApprovalDetails = () => {
    const next = !approvalDetailsOpen;
    setApprovalDetailsOpen(next);
    if (next && scenario?.pendingApproval) {
      recordOwnerInteraction(openApprovalDetails(scenario.pendingApproval.id));
    }
  };

  const startQuestionStream = () => {
    if (simState.question === 'streaming' || questionAnswerChunks === null) {
      return;
    }
    if (motion.reducedMotion) {
      setStreamedChunkCount(questionAnswerChunks.length);
      setSimState((previous) => ({ ...previous, question: 'answered' }));
      setSimStatus(QUESTION_STREAM_COMPLETE_LABEL);
      return;
    }
    setStreamedChunkCount(0);
    setSimState((previous) => ({ ...previous, question: 'streaming' }));
    setSimStatus(QUESTION_STREAM_STARTED_LABEL);
  };

  const openReview = () => {
    if (!scenario?.pendingApproval || simState.coding !== 'pending') {
      return;
    }
    setReviewFileIndex(0);
    setReviewOpen(true);
  };

  const decideCoding = (action: 'deny' | 'approve') => {
    const next = nextCodingSimState(simState.coding, action);
    if (next === null) {
      return;
    }
    setSimState((previous) => ({ ...previous, coding: next }));
    setReviewOpen(false);
    setSimStatus(next === 'denied' ? CODING_DENIED_STATUS_LABEL : CODING_APPROVED_STATUS_LABEL);
    pendingApprovalCardRef.current?.focus();
  };

  const advanceGoal = (action: GoalSimAction) => {
    const next = nextGoalSimState(simState.goal, action);
    if (next === null) {
      return;
    }
    setSimState((previous) => ({ ...previous, goal: next }));
    setSimStatus(next === 'complete' ? GOAL_COMPLETE_STATUS_LABEL : GOAL_PREREQUISITE_STATUS_LABEL);
  };

  const commitShortcut = (action: ShortcutAction) => {
    const candidate: ShortcutMap = { ...layout.shortcuts, [action]: shortcutDrafts[action] };
    const validation = validateShortcutMap(candidate);
    if (!validation.ok) {
      setShortcutMessage(validation.errors[0] ?? 'interface_shortcut_invalid');
      setShortcutDrafts(layout.shortcuts);
      return;
    }
    setShortcutMessage(null);
    updateLayout({ ...layout, shortcuts: validation.shortcuts });
  };

  const filteredTasks = filterTasksByQuery(scenario?.tasks ?? [], searchQuery);
  const reviewFile = reviewOpen ? (scenario?.changedFiles[reviewFileIndex] ?? null) : null;

  const commands = useMemo<PaletteCommand[]>(() => {
    const list: PaletteCommand[] = [];
    for (const preset of LAYOUT_PRESETS) {
      list.push({
        id: `layout-${preset}`,
        group: 'Layout',
        label: `Switch layout to ${LAYOUT_PRESET_LABELS[preset]}`,
        run: () => updateLayout(setLayoutPreset(layout, preset)),
      });
    }
    for (const family of PALETTE_FAMILIES) {
      list.push({
        id: `family-${family}`,
        group: 'Palette',
        label: `Use ${FAMILY_LABELS[family]} palette`,
        run: () => updateLayout({ ...layout, family }),
      });
    }
    for (const appearance of [...APPEARANCES, 'system'] as const) {
      list.push({
        id: `appearance-${appearance}`,
        group: 'Appearance',
        label: `Use ${APPEARANCE_LABELS[appearance]} appearance`,
        run: () => updateLayout({ ...layout, appearance }),
      });
    }
    for (const catalogue of MOTION_CATALOGUES) {
      list.push({
        id: `motion-${catalogue}`,
        group: 'Motion',
        label: `Use ${catalogue === 'expressive' ? 'catalogue B (expressive)' : 'catalogue A (calm)'} motion`,
        run: () => updateLayout({ ...layout, motion: catalogue }),
      });
    }
    list.push(
      {
        id: 'toggle-sidebar',
        group: 'Panels',
        label: 'Toggle projects panel',
        hint: layout.shortcuts.toggleSidebar,
        run: () => updateLayout(togglePanel(layout, 'left')),
      },
      {
        id: 'toggle-inspector',
        group: 'Panels',
        label: 'Toggle inspector panel',
        hint: layout.shortcuts.toggleInspector,
        run: () => updateLayout(togglePanel(layout, 'right')),
      },
      {
        id: 'reset-layout',
        group: 'Layout',
        label: 'Reset layout state',
        hint: layout.shortcuts.resetLayout,
        run: () => {
          resetViewMorph();
          updateLayout(defaultLayoutState());
        },
      },
      {
        id: 'reset-scenario',
        group: 'Fixture',
        label: 'Reset fixture scenario',
        run: resetScenario,
      },
    );
    for (const candidate of fixture.scenarios) {
      list.push({
        id: `scenario-${candidate.id}`,
        group: 'Fixture',
        label: `Open scenario: ${candidate.title}`,
        run: () => selectScenario(candidate.id),
      });
    }
    return list;
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [fixture, layout, updateLayout]);

  const tasksForNav = filteredTasks;
  const simulationTag = fixture.label;

  return (
    <div
      className="sb-app"
      data-testid="shell-root"
      data-view-morph={viewMorph.status}
      data-view-morph-reason={viewMorph.reason ?? undefined}
      data-scenario-sim={
        scenario ? (scenarioSimToken(simState, scenario.id) ?? undefined) : undefined
      }
      {...{
        [THEME_ATTRIBUTES.family]: theme.family,
        [THEME_ATTRIBUTES.appearance]: theme.appearance,
        [THEME_ATTRIBUTES.layout]: layout.preset,
        [THEME_ATTRIBUTES.motion]: motion.catalogue,
        [THEME_ATTRIBUTES.reduceMotion]: motion.reducedMotion ? 'true' : 'false',
      }}
      style={rootStyle}
    >
      <a className="sb-skip-link" href="#conversation">
        Skip to conversation
      </a>
      <div className="sb-top-stack">
        <header className="sb-topbar">
          <div className="sb-brand">
            <span className="sb-brand-mark" aria-hidden="true">
              <svg viewBox="0 0 32 32" focusable="false" aria-hidden="true">
                <defs>
                  <linearGradient
                    id="sb-brand-line"
                    gradientUnits="userSpaceOnUse"
                    x1="0"
                    y1="14"
                    x2="0"
                    y2="28"
                  >
                    <stop offset="0" stopColor="#FF2E97" />
                    <stop offset="1" stopColor="#B84DFF" />
                  </linearGradient>
                </defs>
                <path
                  className="sb-brand-head"
                  d="M16 11H12.5L4.5 4 11 15 10.5 18 11.5 20 7.5 25 11 24.5 16 28.5 21 24.5 24.5 25 20.5 20 21.5 18 21 15 27.5 4 19.5 11Z"
                  fill="none"
                  stroke="url(#sb-brand-line)"
                  strokeWidth="2.2"
                  strokeLinecap="round"
                  strokeLinejoin="round"
                />
                <path
                  className="sb-brand-nose"
                  d="M14.8 16.7A2 2 0 1 0 17.2 16.7"
                  fill="none"
                  stroke="#FFFFFF"
                  strokeWidth="1.5"
                  strokeLinecap="round"
                />
              </svg>
            </span>
            <span className="sb-brand-name">ImpKeeper</span>
          </div>
          <button
            type="button"
            className="sb-icon-btn"
            data-testid="toggle-left"
            aria-controls="projects-panel"
            aria-expanded={!layout.panels.leftCollapsed}
            aria-label="Toggle projects panel"
            title={`Toggle projects (${layout.shortcuts.toggleSidebar})`}
            onClick={() => updateLayout(togglePanel(layout, 'left'))}
          >
            <span className="ph ph-sidebar-simple" aria-hidden="true" />
          </button>
          <div className="sb-crumbs" aria-label="Active project">
            <span className="sb-crumb-project">{fixture.projectName}</span>
            <span className="sb-crumb-branch">
              <span className="ph ph-git-branch" aria-hidden="true" />
              {fixture.branch}
            </span>
          </div>
          <span className="sb-tag" data-testid="simulation-tag">
            <span className="sb-tag-dot" aria-hidden="true" />
            {simulationTag}
          </span>
          <div className="sb-topbar-spacer" />

          <div className="sb-seg" role="group" aria-label="Layout preset">
            {LAYOUT_PRESETS.map((preset) => (
              <button
                key={preset}
                type="button"
                data-testid={`layout-preset-${preset}`}
                aria-pressed={layout.preset === preset}
                onClick={() => updateLayout(setLayoutPreset(layout, preset))}
              >
                {LAYOUT_PRESET_LABELS[preset]}
              </button>
            ))}
          </div>

          <div className="sb-palette-switch" role="group" aria-label="Palette">
            {PALETTE_FAMILIES.map((family) => (
              <button
                key={family}
                type="button"
                className="sb-pal-btn"
                data-testid={`family-${family}`}
                aria-pressed={layout.family === family}
                aria-label={`Use ${FAMILY_LABELS[family]} palette`}
                onClick={() => updateLayout({ ...layout, family })}
              >
                <span className={`sb-swatch sb-swatch-${family}`} aria-hidden="true" />
                <span>{FAMILY_LABELS[family]}</span>
              </button>
            ))}
          </div>

          <div className="sb-seg" role="group" aria-label="Appearance">
            {([...APPEARANCES, 'system'] as const).map((appearance) => (
              <button
                key={appearance}
                type="button"
                data-testid={`appearance-${appearance}`}
                aria-pressed={layout.appearance === appearance}
                onClick={() =>
                  updateLayout({ ...layout, appearance: appearance as AppearanceSetting })
                }
              >
                {APPEARANCE_LABELS[appearance]}
              </button>
            ))}
          </div>

          <button
            ref={paletteTriggerRef}
            type="button"
            className="sb-icon-btn"
            data-testid="open-palette"
            aria-label="Open command palette"
            title={`Command palette (${layout.shortcuts.palette})`}
            onClick={openPalette}
          >
            <span className="ph ph-command" aria-hidden="true" />
          </button>
          <ProfileEntry
            unseenCount={unseenCount}
            expanded={profileMenuOpen}
            onToggle={openProfileMenu}
            buttonRef={profileEntryRef}
          />
          <button
            type="button"
            className="sb-icon-btn sb-right-toggle"
            data-testid="toggle-right"
            aria-controls="inspector-panel"
            aria-expanded={!layout.panels.rightCollapsed}
            aria-label="Toggle inspector panel"
            title={`Toggle inspector (${layout.shortcuts.toggleInspector})`}
            onClick={() => updateLayout(togglePanel(layout, 'right'))}
          >
            <span className="ph ph-sidebar-simple sb-flip" aria-hidden="true" />
          </button>
        </header>

        {profileMenuOpen ? (
          <ProfileMenu
            page={achievementPage}
            error={achievementError}
            unseenCount={unseenCount}
            onOpenAchievements={openAchievements}
            onClose={closeProfileMenu}
          />
        ) : null}

        {layoutResult.error ? (
          <p className="sb-banner" role="alert" data-testid="layout-error">
            Stored layout state was invalid and reset to defaults ({layoutResult.error}).
          </p>
        ) : null}
        {resolution.accentRefusal ? (
          <p className="sb-banner" role="status" data-testid="accent-notice">
            Custom accent not applied ({resolution.accentRefusal.join(', ')}).
          </p>
        ) : null}
        {visibleResyncReason && activityStream.failures.length === 0 ? (
          <p
            className="sb-banner sb-banner--resync"
            role="alert"
            data-testid="resync-banner"
            data-resync-reason={visibleResyncReason}
          >
            <span className="ph ph-warning-circle" aria-hidden="true" /> Replay stopped: resync
            required ({visibleResyncReason}) — {resyncReasonLabel(visibleResyncReason)}. No events
            were skipped.
          </p>
        ) : null}
        {activityStream.failures.length > 0 ? (
          <p
            className="sb-banner sb-banner--resync"
            role="alert"
            data-testid="fixture-stream-resync"
            data-resync-reason={activityStream.failures[0]}
          >
            Recorded fixture stream requires resync ({activityStream.failures.join(', ')}). Activity
            is not rendered.
          </p>
        ) : null}
      </div>

      <div className="sb-main" ref={mainRef}>
        <nav
          id="projects-panel"
          className="sb-panel sb-nav"
          data-testid="project-nav"
          aria-label="Projects and conversations"
          hidden={layout.panels.leftCollapsed}
        >
          <div className="sb-panel-inner">
            <div className="sb-side-head">
              <h2>Projects</h2>
              <span className="sb-muted-note">Local</span>
            </div>
            <div className="sb-project-block">
              <div className="sb-project-name">
                <span className="ph ph-folder-simple" aria-hidden="true" />
                <span>{fixture.projectName}</span>
                <span className="sb-project-badge">Active</span>
              </div>
              <p className="sb-project-meta">
                {fixture.branch} · {fixture.scenarios.length} scenarios
              </p>
            </div>

            <label className="sb-search-label" htmlFor="project-search">
              Search tasks
            </label>
            <input
              ref={searchRef}
              id="project-search"
              className="sb-search"
              data-testid="search-input"
              type="search"
              value={searchQuery}
              placeholder={`Filter (${layout.shortcuts.search})`}
              autoComplete="off"
              onChange={(event) => setSearchQuery(event.target.value)}
            />

            <div className="sb-scenario-list" role="group" aria-label="Scenarios">
              {fixture.scenarios.map((candidate) => (
                <button
                  key={candidate.id}
                  type="button"
                  className="sb-scenario-btn"
                  data-testid={`scenario-${candidate.id}`}
                  aria-current={candidate.id === scenario?.id ? 'true' : undefined}
                  onClick={() => selectScenario(candidate.id)}
                >
                  <span className="sb-scenario-icon" aria-hidden="true">
                    <span
                      className={`ph ${
                        candidate.id === 'goal'
                          ? 'ph-tree-structure'
                          : candidate.id === 'coding'
                            ? 'ph-git-diff'
                            : 'ph-question'
                      }`}
                    />
                  </span>
                  <span className="sb-scenario-text">
                    <span className="sb-scenario-title">{candidate.title}</span>
                    <span className="sb-scenario-sub">{candidate.kicker}</span>
                  </span>
                </button>
              ))}
            </div>

            <div className="sb-task-list" role="group" aria-label="Tasks in scenario">
              <h3 className="sb-side-subhead">Tasks</h3>
              {tasksForNav.length === 0 ? (
                <p className="sb-empty">No matching tasks.</p>
              ) : (
                tasksForNav.map((task) => (
                  <button
                    key={task.id}
                    type="button"
                    className="sb-task-btn"
                    data-testid={`task-${task.id}`}
                    aria-current={task.id === selectedTask?.id ? 'true' : undefined}
                    onClick={() => selectTask(task.id)}
                  >
                    <span className="sb-task-title">{task.title}</span>
                    <StatusPill status={task.status} waitReason={task.waitReason} />
                  </button>
                ))
              )}
            </div>

            <div className="sb-side-foot">
              <button type="button" className="sb-ghost-btn" onClick={resetScenario}>
                <span className="ph ph-arrow-clockwise" aria-hidden="true" />
                Reset scenario
              </button>
              <p className="sb-fixture-note">Simulation · no files written</p>
            </div>
          </div>
          {layout.preset !== 'focus' ? (
            <Resizer
              side="left"
              edge={layout.preset === 'control-center' ? 'left' : 'right'}
              width={layout.panels.leftWidth}
              label="Resize projects panel"
              containerRef={mainRef}
              onResize={(width) => updateLayout(resizePanel(layout, 'left', width))}
            />
          ) : null}
        </nav>

        <section
          id="conversation"
          className="sb-panel sb-conversation"
          data-testid="conversation"
          aria-label="Conversation"
          tabIndex={-1}
        >
          {achievementsOpen ? (
            <AchievementsPage
              page={achievementPage}
              error={achievementError}
              unseenCount={unseenCount}
              onClose={closeAchievements}
              onMarkSeen={markNoticesSeen}
              interactions={ownerInteractions}
              headingRef={achievementsHeadingRef}
            />
          ) : (
            <>
              <div className="sb-conv-head">
                <div>
                  <p className="sb-conv-kicker">{scenario?.kicker ?? 'Fixture'}</p>
                  <h1 className="sb-conv-title">{scenario?.title ?? 'Unknown scenario'}</h1>
                </div>
                {selectedTask ? (
                  <StatusPill status={selectedTask.status} waitReason={selectedTask.waitReason} />
                ) : (
                  <StatusPill status="unknown" />
                )}
              </div>
              <ModelDisplay
                modelDisplay={fixture.modelDisplay ?? null}
                activeAccountId={activeModelAccountId}
                onSelectAccount={setActiveModelAccountId}
                placement="header"
              />
              <div className="sb-view-bar">
                <TaskViewSwitcher view={taskView} onChange={switchTaskView} />
              </div>
              <p
                className="sb-simulation-status"
                role="status"
                aria-live="polite"
                aria-atomic="true"
                data-testid="simulation-status"
              >
                {simStatus}
              </p>
              <div
                className="sb-conv-scroll"
                role="region"
                aria-label="Conversation content"
                tabIndex={0}
              >
                {activityStream.failures.length > 0 ? (
                  <div
                    className="sb-card sb-card--resync"
                    data-testid="fixture-stream-resync-card"
                    data-resync-reason={activityStream.failures[0]}
                  >
                    <strong>Resync required · {activityStream.failures.join(', ')}</strong>
                    <p>{activityStream.failures.map(resyncReasonLabel).join('; ')}</p>
                    <p className="sb-muted-note">
                      Activity is not rendered because the recorded fixture stream failed closed.
                    </p>
                  </div>
                ) : taskView === 'conversation' ? (
                  <>
                    <div className="sb-thread" data-testid="thread">
                      {(selectedTask?.messages ?? []).map((message, index) => (
                        <article
                          key={`${selectedTask?.id ?? 'task'}-${index}`}
                          className={`sb-message sb-message--${message.role}`}
                          data-role={message.role}
                        >
                          <span className="sb-message-role">
                            {message.role === 'user' ? 'Owner request' : 'Fixture answer'}
                          </span>
                          <p>{message.text}</p>
                        </article>
                      ))}
                    </div>
                    {scenario?.id === 'question' ? (
                      <section
                        className="sb-card sb-endstate"
                        aria-label="Fixture answer stream"
                        data-testid="question-end-state"
                      >
                        <div className="sb-section-head">
                          <h3>Fixture answer stream</h3>
                          <span className="sb-muted-note">Local simulation · no model call</span>
                        </div>
                        <p className="sb-muted-note">
                          Replays the recorded fixture answer in three chunks; nothing is generated.
                        </p>
                        <button
                          type="button"
                          className="sb-primary-btn"
                          data-simulation-control="true"
                          data-testid="ask-sample-question"
                          disabled={
                            simState.question === 'streaming' || questionAnswerChunks === null
                          }
                          onClick={startQuestionStream}
                        >
                          {simState.question === 'answered'
                            ? 'Replay answer'
                            : 'Ask sample question'}
                        </button>
                        <div
                          className="sb-streamed-answer"
                          data-testid="simulated-answer"
                          data-stream-state={simState.question}
                          aria-label="Simulated streamed answer"
                        >
                          {streamedChunkCount === 0 ? (
                            <p className="sb-empty">No simulated answer yet.</p>
                          ) : (
                            (questionAnswerChunks ?? [])
                              .slice(0, streamedChunkCount)
                              .map((chunk, index) => (
                                <span key={index} className="sb-stream-chunk">
                                  <span data-testid={`answer-chunk-${index}`}>{chunk}</span>
                                  {index < streamedChunkCount - 1 ? ' ' : null}
                                </span>
                              ))
                          )}
                        </div>
                      </section>
                    ) : null}
                    {scenario?.id === 'goal' ? (
                      <section
                        className="sb-card sb-endstate"
                        aria-label="Goal end state"
                        data-testid="goal-end-state"
                      >
                        <div className="sb-section-head">
                          <h3>Dependency gate</h3>
                          <span className="sb-muted-note">Local simulation</span>
                        </div>
                        <p data-testid="goal-gate" data-gate-state={simState.goal}>
                          {goalGateLabel(simState.goal) ?? 'Unknown'}
                        </p>
                        <ul className="sb-dep-list">
                          {scenario.dependencies.map((dependency) => {
                            const satisfied = simState.goal !== 'blocked';
                            return (
                              <li key={`${dependency.fromTaskId}-${dependency.toTaskId}`}>
                                <code>{dependency.fromTaskId}</code>
                                <span aria-hidden="true">→</span>
                                <code>{dependency.toTaskId}</code>
                                <span
                                  className="sb-dep-state"
                                  data-satisfied={satisfied}
                                  data-testid={`goal-gate-${dependency.fromTaskId}-${dependency.toTaskId}`}
                                >
                                  <span
                                    className={`ph ${
                                      satisfied ? 'ph-check-circle' : 'ph-warning-circle'
                                    }`}
                                    aria-hidden="true"
                                  />
                                  {satisfied ? 'Satisfied (simulation)' : 'Blocked by prerequisite'}
                                </span>
                              </li>
                            );
                          })}
                        </ul>
                        <div className="sb-endstate-actions">
                          <button
                            type="button"
                            className="sb-ghost-btn"
                            data-simulation-control="true"
                            data-testid="complete-prerequisite"
                            disabled={simState.goal !== 'blocked'}
                            onClick={() => advanceGoal('complete-prerequisite')}
                          >
                            Complete prerequisite (simulation)
                          </button>
                          <button
                            type="button"
                            className="sb-ghost-btn"
                            data-simulation-control="true"
                            data-testid="run-verification"
                            disabled={!goalVerificationEnabled(simState.goal)}
                            onClick={() => advanceGoal('verify')}
                          >
                            Run verification (simulation)
                          </button>
                        </div>
                      </section>
                    ) : null}
                    <ActivityPanel groups={groups} />
                    <ModelDisplay
                      modelDisplay={fixture.modelDisplay ?? null}
                      activeAccountId={activeModelAccountId}
                      onSelectAccount={setActiveModelAccountId}
                      placement="composer"
                    />
                  </>
                ) : taskView === 'list' ? (
                  <ListTaskView
                    rows={taskRows}
                    etaContext={etaContext}
                    selectedTaskId={selectedTask?.id ?? null}
                    onSelectTask={selectTask}
                  />
                ) : taskView === 'board' ? (
                  <BoardTaskView
                    rows={taskRows}
                    etaContext={etaContext}
                    selectedTaskId={selectedTask?.id ?? null}
                    onSelectTask={selectTask}
                  />
                ) : taskView === 'timeline' ? (
                  <TimelineTaskView
                    rows={taskRows}
                    etaContext={etaContext}
                    selectedTaskId={selectedTask?.id ?? null}
                    onSelectTask={selectTask}
                  />
                ) : taskView === 'knowledge' ? (
                  <KnowledgeView model={fixture.knowledge} />
                ) : taskView === 'vault' ? (
                  <VaultView model={fixture.vault} />
                ) : taskView === 'extensions' ? (
                  <ExtensionView model={fixture.extensions} />
                ) : taskView === 'security' ? (
                  <SecurityView model={fixture.security} />
                ) : taskView === 'analytics' ? (
                  <AnalyticsView model={fixture.analytics} />
                ) : taskView === 'scheduler' ? (
                  <SchedulerView model={fixture.scheduler} />
                ) : taskView === 'optimization' ? (
                  <OptimizationView model={fixture.optimization} />
                ) : taskView === 'office' ? (
                  scenario && officeProjectionResult ? (
                    <OfficeView
                      projection={officeProjectionResult}
                      projectName={fixture.projectName}
                      replay={{
                        points: officeReplayPointList,
                        activeSeq: officeReplayActive,
                        onSelect: selectOfficeReplayPoint,
                      }}
                      motion={{
                        paused: officeMotionPaused,
                        reducedMotion: motion.reducedMotion,
                        onToggle: toggleOfficeMotion,
                      }}
                      selectedTaskId={selectedTask?.id ?? null}
                      selectedWorkerId={selectedOfficeWorkerId}
                      onSelectWorker={selectOfficeWorker}
                    />
                  ) : null
                ) : scenario ? (
                  taskView === 'graph' ? (
                    <GraphTaskView
                      scenario={scenario}
                      rows={taskRows}
                      selectedTaskId={selectedTask?.id ?? null}
                      onSelectTask={selectTask}
                    />
                  ) : taskView === 'agents' ? (
                    <AgentsTaskView
                      scenario={scenario}
                      rows={taskRows}
                      selectedTaskId={selectedTask?.id ?? null}
                      onSelectTask={selectTask}
                    />
                  ) : (
                    <GoalsTaskView
                      scenario={scenario}
                      rows={taskRows}
                      selectedTaskId={selectedTask?.id ?? null}
                      onSelectTask={selectTask}
                    />
                  )
                ) : null}
                <p className="sb-readonly-note" data-testid="readonly-note">
                  Fixture conversation only · no model call · the shell renders events and never
                  authorizes actions.
                </p>
              </div>
            </>
          )}
        </section>

        <aside
          id="inspector-panel"
          className="sb-panel sb-inspector"
          data-testid="inspector"
          aria-label="Task details"
          hidden={layout.panels.rightCollapsed}
        >
          <div className="sb-panel-inner">
            <div className="sb-side-head">
              <h2>Inspector</h2>
              <span className="sb-muted-note">Read-only</span>
            </div>

            <TaskDetailSection row={selectedRow} resync={activityStream.failures.length > 0} />
            <EtaDetailSection
              row={selectedRow}
              context={etaContext}
              resync={activityStream.failures.length > 0 || visibleResyncReason !== null}
            />
            <ModelQuotaDetailSection
              modelDisplay={fixture.modelDisplay ?? null}
              activeAccountId={activeModelAccountId}
            />
            {taskView === 'office' && scenario && officeProjectionResult ? (
              <OfficeWorkerSection
                worker={selectedOfficeWorker}
                workerSelected={selectedOfficeWorkerId !== null}
                projectionOk={officeProjectionResult.ok}
              />
            ) : null}

            <section className="sb-inspector-section" aria-label="Pending approval">
              <h3>Pending approval</h3>
              {scenario?.pendingApproval ? (
                <div
                  className="sb-card"
                  data-testid="pending-approval"
                  ref={pendingApprovalCardRef}
                  tabIndex={-1}
                >
                  <div className="sb-card-head">
                    <span className="ph ph-hand-palm" aria-hidden="true" />
                    <strong>Pending approval</strong>
                  </div>
                  <p>{scenario.pendingApproval.summary}</p>
                  <code className="sb-task-id">{scenario.pendingApproval.id}</code>
                  <p className="sb-muted-note">Reading a request never approves it.</p>
                  <p
                    className="sb-muted-note"
                    data-testid="coding-simulation-state"
                    data-coding-state={simState.coding}
                  >
                    {codingOutcomeLabel(simState.coding) ?? 'Unknown simulation state'}
                  </p>
                  {simState.coding === 'pending' ? (
                    <button
                      ref={reviewTriggerRef}
                      type="button"
                      className="sb-primary-btn"
                      data-simulation-control="true"
                      data-testid="review-request-open"
                      onClick={openReview}
                    >
                      Review request
                    </button>
                  ) : null}
                  <button
                    type="button"
                    className="sb-ghost-btn"
                    data-testid="approval-details-toggle"
                    aria-expanded={approvalDetailsOpen}
                    aria-controls="approval-details"
                    onClick={toggleApprovalDetails}
                  >
                    {approvalDetailsOpen ? 'Hide approval details' : 'Approval details'}
                  </button>
                  {approvalDetailsOpen ? (
                    <div
                      id="approval-details"
                      className="sb-approval-details"
                      data-testid="approval-details"
                    >
                      <p>
                        Approval <code>{scenario.pendingApproval.id}</code> for task{' '}
                        <code>{scenario.pendingApproval.taskId}</code> · state{' '}
                        {scenario.pendingApproval.state}
                      </p>
                      <p className="sb-muted-note">
                        Reading approval details never approves or denies it.
                      </p>
                    </div>
                  ) : null}
                </div>
              ) : (
                <p className="sb-empty">No pending approval in this fixture.</p>
              )}
            </section>

            <section className="sb-inspector-section" aria-label="Changed files">
              <h3>Changed files</h3>
              {scenario && scenario.changedFiles.length > 0 ? (
                <ul className="sb-file-list" data-testid="changed-files">
                  {scenario.changedFiles.map((file) => (
                    <li key={file.path}>
                      <code>{file.path}</code>
                      <span className="sb-diff-count">
                        <span className="sb-add">+{file.additions}</span>{' '}
                        <span className="sb-del">−{file.deletions}</span>
                      </span>
                    </li>
                  ))}
                </ul>
              ) : (
                <p className="sb-empty">No file changes in this fixture.</p>
              )}
            </section>

            <section className="sb-inspector-section" aria-label="Dependencies">
              <h3>Dependencies</h3>
              {scenario && scenario.dependencies.length > 0 ? (
                <ul className="sb-dep-list" data-testid="dependencies">
                  {scenario.dependencies.map((dependency) => (
                    <li key={`${dependency.fromTaskId}-${dependency.toTaskId}`}>
                      <code>{dependency.fromTaskId}</code>
                      <span aria-hidden="true">→</span>
                      <code>{dependency.toTaskId}</code>
                      <span className="sb-dep-state" data-satisfied={dependency.satisfied}>
                        <span
                          className={`ph ${
                            dependency.satisfied ? 'ph-check-circle' : 'ph-warning-circle'
                          }`}
                          aria-hidden="true"
                        />
                        {dependency.satisfied ? 'Satisfied' : 'Blocked'}
                      </span>
                    </li>
                  ))}
                </ul>
              ) : (
                <p className="sb-empty">No dependencies in this fixture.</p>
              )}
            </section>

            <section className="sb-inspector-section" aria-label="Replay from cursor">
              <h3>Replay from cursor</h3>
              <p className="sb-muted-note" data-testid="replay-note">
                Local simulation · HMAC-SHA256 signed fixture cursors · read-only
              </p>
              <div className="sb-replay-buttons">
                {replayProbes.map((probe) => (
                  <button
                    key={probe.id}
                    type="button"
                    className="sb-ghost-btn"
                    data-testid={`replay-probe-${probe.id}`}
                    aria-pressed={replayState?.probeId === probe.id}
                    onClick={() => runReplay(probe)}
                  >
                    {probe.label}
                  </button>
                ))}
              </div>
              <div data-testid="replay-result" aria-live="polite" aria-atomic="true">
                {replayState ? (
                  replayState.result.kind === 'events' ? (
                    <div className="sb-card" data-testid="replay-success">
                      <strong>Replay ok</strong>
                      <p>
                        {replayState.result.page.events.length} events · seq{' '}
                        <span data-testid="replay-seq-list">
                          {replayState.result.page.events.map((event) => event.seq).join(', ') ||
                            'none'}
                        </span>
                      </p>
                      <p className="sb-muted-note">
                        {replayState.result.page.events.length === 0
                          ? replayState.result.page.nextCursor
                            ? 'Empty page; the supplied cursor was preserved.'
                            : 'No recorded events.'
                          : `No gaps or duplicates. Next cursor signed for seq ${replayState.result.page.events.at(-1)?.seq}.`}
                      </p>
                    </div>
                  ) : (
                    <div
                      className="sb-card sb-card--resync"
                      data-testid="replay-resync"
                      data-resync-reason={replayState.result.reason}
                    >
                      <strong>Resync required · {replayState.result.reason}</strong>
                      <p>{resyncReasonLabel(replayState.result.reason)}</p>
                      <p className="sb-muted-note">
                        Replay stopped; events were not skipped or partially rendered.
                      </p>
                    </div>
                  )
                ) : replayProbeFailure ? (
                  <div
                    className="sb-card sb-card--resync"
                    data-testid="replay-resync"
                    data-resync-reason={replayProbeFailure}
                  >
                    <strong>Resync required · {replayProbeFailure}</strong>
                    <p>{resyncReasonLabel(replayProbeFailure)}</p>
                    <p className="sb-muted-note">
                      Recorded replay probes could not be built; no probe was applied.
                    </p>
                  </div>
                ) : (
                  <p className="sb-empty">Choose a recorded cursor probe.</p>
                )}
              </div>
            </section>

            <section className="sb-inspector-section" aria-label="Appearance and motion">
              <h3>Appearance and motion</h3>
              <div className="sb-field-row">
                <span className="sb-field-label">Motion</span>
                <div className="sb-seg" role="group" aria-label="Motion catalogue">
                  {MOTION_CATALOGUES.map((catalogue) => (
                    <button
                      key={catalogue}
                      type="button"
                      data-testid={`motion-${catalogue}`}
                      aria-pressed={layout.motion === catalogue}
                      onClick={() => updateLayout({ ...layout, motion: catalogue })}
                    >
                      {catalogue === 'expressive' ? 'Expressive (B)' : 'Calm (A)'}
                    </button>
                  ))}
                </div>
              </div>
              <label className="sb-check">
                <input
                  type="checkbox"
                  data-testid="reduce-motion-sim"
                  checked={layout.simulateReducedMotion}
                  onChange={(event) =>
                    updateLayout({ ...layout, simulateReducedMotion: event.target.checked })
                  }
                />
                Simulate reduced motion
              </label>
              <p className="sb-muted-note" data-testid="motion-state">
                {motion.reducedMotion
                  ? 'Reduced motion active: non-essential motion disabled.'
                  : motion.catalogue === 'expressive'
                    ? 'Catalogue B: spring transitions.'
                    : 'Catalogue A: calm timing, no springs.'}
              </p>
            </section>

            <section className="sb-inspector-section" aria-label="Custom interactive accent">
              <h3>Custom interactive accent</h3>
              <label className="sb-field-label" htmlFor="custom-accent">
                Hex colour
              </label>
              <div className="sb-accent-row">
                <input
                  id="custom-accent"
                  className="sb-input"
                  data-testid="accent-input"
                  type="text"
                  value={accentInput}
                  placeholder="#78B5FF"
                  maxLength={7}
                  onChange={(event) => setAccentInput(event.target.value)}
                />
                <span
                  className="sb-accent-preview"
                  data-testid="accent-preview"
                  aria-hidden="true"
                  style={{
                    backgroundColor: accentCheck.ok
                      ? (accentCheck.accent ?? undefined)
                      : 'transparent',
                  }}
                />
              </div>
              <p className="sb-muted-note" data-testid="accent-message">
                {accentCheck.ok
                  ? `AA check passed · min surface contrast ${minimumSurfaceRatio?.toFixed(2)}:1`
                  : `Refused: ${accentCheck.failures.join(', ')}`}
              </p>
              <div className="sb-button-row">
                <button
                  type="button"
                  className="sb-primary-btn"
                  data-testid="accent-apply"
                  disabled={!accentCheck.ok}
                  onClick={() =>
                    updateLayout({ ...layout, customAccent: accentCheck.accent ?? null })
                  }
                >
                  Apply accent
                </button>
                <button
                  type="button"
                  className="sb-ghost-btn"
                  data-testid="accent-clear"
                  onClick={() => {
                    setAccentInput(baseTokens.accent);
                    updateLayout({ ...layout, customAccent: null });
                  }}
                >
                  Clear
                </button>
              </div>
              <p className="sb-muted-note">
                Only the interactive colour changes; live colours stay unchanged.
              </p>
            </section>

            <section className="sb-inspector-section" aria-label="Shortcuts">
              <h3>Shortcuts</h3>
              {SHORTCUT_ACTIONS.map((action) => (
                <label key={action} className="sb-shortcut-row">
                  <span className="sb-field-label">{SHORTCUT_ACTION_LABELS[action]}</span>
                  <input
                    className="sb-input"
                    data-testid={`shortcut-input-${action}`}
                    type="text"
                    value={shortcutDrafts[action]}
                    onChange={(event) =>
                      setShortcutDrafts({ ...shortcutDrafts, [action]: event.target.value })
                    }
                    onBlur={() => commitShortcut(action)}
                    onKeyDown={(event: ReactKeyboardEvent<HTMLInputElement>) => {
                      if (event.key === 'Enter') {
                        event.preventDefault();
                        commitShortcut(action);
                        event.currentTarget.blur();
                      }
                    }}
                  />
                </label>
              ))}
              {shortcutMessage ? (
                <p className="sb-error-note" role="alert" data-testid="shortcut-message">
                  Shortcut refused: {shortcutMessage}
                </p>
              ) : null}
              <button
                type="button"
                className="sb-ghost-btn"
                onClick={() => {
                  setShortcutMessage(null);
                  updateLayout({ ...layout, shortcuts: { ...DEFAULT_SHORTCUTS } });
                }}
              >
                Restore default shortcuts
              </button>
              <p className="sb-muted-note">
                Esc always dismisses transient UI; it never cancels a task.
              </p>
            </section>

            <section className="sb-inspector-section" aria-label="Panel sizes">
              <h3>Panel sizes</h3>
              <p className="sb-muted-note" data-testid="panel-sizes">
                Projects {layout.panels.leftWidth}px ({PANEL_BOUNDS.left.min}–
                {PANEL_BOUNDS.left.max}){' · '}Inspector {layout.panels.rightWidth}px (
                {PANEL_BOUNDS.right.min}–{PANEL_BOUNDS.right.max})
              </p>
            </section>
          </div>
          {layout.preset !== 'focus' ? (
            <Resizer
              side="right"
              edge={layout.preset === 'control-center' ? 'right' : 'left'}
              width={layout.panels.rightWidth}
              label="Resize inspector panel"
              containerRef={mainRef}
              onResize={(width) => updateLayout(resizePanel(layout, 'right', width))}
            />
          ) : null}
        </aside>
      </div>

      <footer className="sb-statusbar" data-testid="status-bar" aria-label="Status bar">
        <span className="sb-sb-item">
          <span className="ph ph-folder-simple" aria-hidden="true" />
          {fixture.projectName}
        </span>
        <span className="sb-sb-item">
          <span className="ph ph-git-branch" aria-hidden="true" />
          {fixture.branch}
        </span>
        <span className="sb-sb-item">
          <span className="ph ph-sliders-horizontal" aria-hidden="true" />
          {LAYOUT_PRESET_LABELS[layout.preset]} · {FAMILY_LABELS[layout.family]} ·{' '}
          {APPEARANCE_LABELS[layout.appearance]}
        </span>
        <span className="sb-sb-spacer" />
        {selectedTask ? (
          <StatusPill status={selectedTask.status} waitReason={selectedTask.waitReason} />
        ) : null}
        <span className="sb-sb-item sb-sb-sim">{simulationTag}</span>
      </footer>

      {achievementPage ? (
        <AchievementToast
          page={achievementPage}
          unseenCount={unseenCount}
          onMarkSeen={markNoticesSeen}
        />
      ) : null}

      {reviewOpen && scenario?.pendingApproval && simState.coding === 'pending' ? (
        <div className="sb-palette-backdrop" onMouseDown={closeReview}>
          <div
            className="sb-review-dialog"
            role="dialog"
            aria-modal="true"
            aria-labelledby="approval-review-title"
            aria-describedby="approval-review-summary"
            data-testid="approval-review-dialog"
            ref={reviewDialogRef}
            tabIndex={-1}
            onMouseDown={(event) => event.stopPropagation()}
            onKeyDown={(event) => {
              if (event.key === 'Escape') {
                event.preventDefault();
                event.stopPropagation();
                closeReview();
                return;
              }
              if (event.key !== 'Tab' || !reviewDialogRef.current) {
                return;
              }
              const focusables = Array.from(
                reviewDialogRef.current.querySelectorAll<HTMLElement>(
                  'button:not([disabled]), [href], input, select, textarea, [tabindex]:not([tabindex="-1"])',
                ),
              );
              if (focusables.length === 0) {
                return;
              }
              const first = focusables[0];
              const last = focusables[focusables.length - 1];
              const active = document.activeElement;
              if (event.shiftKey) {
                if (active === first || active === reviewDialogRef.current) {
                  event.preventDefault();
                  last?.focus();
                }
              } else if (active === last) {
                event.preventDefault();
                first?.focus();
              }
            }}
          >
            <h2 id="approval-review-title">Review fixture request (simulation)</h2>
            <p id="approval-review-summary">{scenario.pendingApproval.summary}</p>
            <div className="sb-seg" role="group" aria-label="Proposed fixture diffs">
              {scenario.changedFiles.map((file, index) => (
                <button
                  key={file.path}
                  type="button"
                  data-testid={`review-file-${index}`}
                  aria-pressed={reviewFileIndex === index}
                  onClick={() => setReviewFileIndex(index)}
                >
                  {file.path}
                </button>
              ))}
            </div>
            {reviewFile ? (
              <pre className="sb-review-diff" data-testid="review-diff" data-file={reviewFile.path}>
                <span className="sb-del" data-testid="review-removed">
                  {`- ${reviewFile.removedLine}`}
                </span>
                {'\n'}
                <span className="sb-add" data-testid="review-added">
                  {`+ ${reviewFile.addedLine}`}
                </span>
              </pre>
            ) : null}
            <p className="sb-muted-note">
              Simulation only: no file is written and no real approval exists. Reading or dismissing
              never approves.
            </p>
            <div className="sb-review-actions">
              <button
                type="button"
                className="sb-ghost-btn"
                data-testid="review-dismiss"
                onClick={closeReview}
              >
                Dismiss
              </button>
              <button
                type="button"
                className="sb-ghost-btn"
                data-simulation-control="true"
                data-testid="review-deny"
                onClick={() => decideCoding('deny')}
              >
                Deny
              </button>
              <button
                type="button"
                className="sb-primary-btn"
                data-simulation-control="true"
                data-testid="review-approve"
                onClick={() => decideCoding('approve')}
              >
                Approve once
              </button>
            </div>
          </div>
        </div>
      ) : null}

      <CommandPalette open={paletteOpen} commands={commands} onClose={closePalette} />
    </div>
  );
}
