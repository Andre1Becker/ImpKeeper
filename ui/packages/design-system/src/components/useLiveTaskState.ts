/**
 * Private task-state boundary for the live workspace.
 *
 * Holds the task list and selection, list-load ordering and submission
 * reconciliation, the owner submission form and confirmation, and the goal and
 * per-task drafts kept on this device. Session lifetime, session-epoch
 * validation, streaming and presentation stay with the workspace component.
 */

import { useCallback, useEffect, useRef, useState } from 'react';
import {
  LIVE_GOAL_MAX_CHARS,
  fetchLiveTaskList,
  isLiveGoal,
  isLiveTaskToken,
  mergeLiveTask,
  readLiveDraft,
  readLiveGoalDraft,
  submitLiveTask,
  writeLiveDraft,
  writeLiveGoalDraft,
  type LiveDraftStorage,
  type LiveTaskList,
  type LiveTaskSummary,
} from '../live';

export type TaskMergeOutcome = 'unavailable' | 'selected' | 'beyond-window';

interface UseLiveTaskStateOptions {
  apiBase: string;
  storage: LiveDraftStorage | null;
  connectedProject: string | null;
  csrfToken: string | null;
  sessionFetch: typeof fetch;
  getSessionEpoch: () => number;
  setBusy: (busy: boolean) => void;
  setError: (message: string | null) => void;
  formatListError: (label: string) => string;
  formatWriteError: (label: string) => string;
}

export function useLiveTaskState({
  apiBase,
  storage,
  connectedProject,
  csrfToken,
  sessionFetch,
  getSessionEpoch,
  setBusy,
  setError,
  formatListError,
  formatWriteError,
}: UseLiveTaskStateOptions) {
  const [taskList, setTaskList] = useState<LiveTaskList | null>(null);
  const [selectedTaskId, setSelectedTaskId] = useState<string | null>(null);
  const [draft, setDraft] = useState('');
  const [draftLabel, setDraftLabel] = useState<string | null>(null);
  const [taskIdInput, setTaskIdInput] = useState('');
  const [goalInput, setGoalInput] = useState('');
  const taskIdInputRef = useRef('');
  const goalInputRef = useRef('');
  const [goalDraftLabel, setGoalDraftLabel] = useState<string | null>(null);
  const [pendingSubmit, setPendingSubmit] = useState<{ taskId: string; goal: string } | null>(null);
  const [writeError, setWriteError] = useState<string | null>(null);
  const [writeStatus, setWriteStatus] = useState<string | null>(null);
  const [writeBusy, setWriteBusy] = useState(false);
  const writeBusyRef = useRef(false);
  const taskListRef = useRef<LiveTaskList | null>(null);
  const taskListLoadRef = useRef(0);
  const taskListRevisionRef = useRef(0);

  useEffect(() => {
    taskListRef.current = taskList;
  }, [taskList]);

  const resetSubmission = useCallback(() => {
    writeBusyRef.current = false;
    setWriteBusy(false);
    taskIdInputRef.current = '';
    setTaskIdInput('');
    goalInputRef.current = '';
    setGoalInput('');
    setGoalDraftLabel(null);
    setPendingSubmit(null);
    setWriteError(null);
    setWriteStatus(null);
  }, []);

  const resetTaskList = useCallback(() => {
    setTaskList(null);
    setSelectedTaskId(null);
  }, []);

  const clearDraft = useCallback(() => {
    setDraft('');
    setDraftLabel(null);
  }, []);

  const loadTasks = useCallback(
    async (project: string): Promise<LiveTaskList | null> => {
      setBusy(true);
      const epoch = getSessionEpoch();
      const load = taskListLoadRef.current + 1;
      taskListLoadRef.current = load;
      const revision = taskListRevisionRef.current;
      const result = await fetchLiveTaskList({
        apiBase,
        projectId: project,
        fetchImpl: sessionFetch,
      });
      if (getSessionEpoch() !== epoch) {
        return null;
      }
      if (taskListLoadRef.current === load) {
        setBusy(false);
      }
      // An older load or any load started before a confirmed submission
      // must not replace the current list, selection, error or busy state.
      if (taskListLoadRef.current !== load || taskListRevisionRef.current !== revision) {
        return null;
      }
      if (!result.ok) {
        setTaskList(null);
        setSelectedTaskId(null);
        setError(formatListError(result.label));
        return null;
      }
      setTaskList(result.value);
      setError(null);
      setSelectedTaskId((current) => {
        if (current !== null && result.value.tasks.some((task) => task.task_id === current)) {
          return current;
        }
        return result.value.tasks[0]?.task_id ?? null;
      });
      return result.value;
    },
    [apiBase, formatListError, getSessionEpoch, sessionFetch, setBusy, setError],
  );

  const restoreGoalDraft = useCallback(
    (project: string) => {
      const stored = readLiveGoalDraft(storage, project);
      if (stored.ok) {
        goalInputRef.current = stored.value;
        setGoalInput(stored.value);
        setGoalDraftLabel(null);
      } else {
        goalInputRef.current = '';
        setGoalInput('');
        setGoalDraftLabel(stored.label);
      }
    },
    [storage],
  );

  const clearStoredGoalDraft = useCallback(
    (project: string) => writeLiveGoalDraft(storage, project, ''),
    [storage],
  );

  const changeTaskId = (text: string) => {
    taskIdInputRef.current = text;
    setTaskIdInput(text);
  };

  const changeGoal = (text: string) => {
    goalInputRef.current = text;
    setGoalInput(text);
    if (connectedProject === null) {
      return;
    }
    const written = writeLiveGoalDraft(storage, connectedProject, text);
    setGoalDraftLabel(written.ok ? null : written.label);
  };

  const reviewSubmit = () => {
    if (!isLiveTaskToken(taskIdInput)) {
      setPendingSubmit(null);
      setWriteError('Enter a task id of 1-64 letters, digits, underscores or hyphens.');
      return;
    }
    if (goalInput.trim().length === 0) {
      setPendingSubmit(null);
      setWriteError(
        `Enter a goal of 1-${LIVE_GOAL_MAX_CHARS} characters without control characters.`,
      );
      return;
    }
    if (Array.from(goalInput).length > LIVE_GOAL_MAX_CHARS) {
      setPendingSubmit(null);
      setWriteError(`Goal must be 1-${LIVE_GOAL_MAX_CHARS} characters.`);
      return;
    }
    if (!isLiveGoal(goalInput)) {
      setPendingSubmit(null);
      setWriteError('Goal must not contain control characters or line/paragraph separators.');
      return;
    }
    setWriteError(null);
    setWriteStatus(null);
    setPendingSubmit({ taskId: taskIdInput, goal: goalInput });
  };

  const closeSubmitConfirm = () => {
    setPendingSubmit(null);
    setWriteError(null);
  };

  const confirmSubmit = async () => {
    if (
      csrfToken === null ||
      connectedProject === null ||
      pendingSubmit === null ||
      writeBusyRef.current
    ) {
      return;
    }
    const project = connectedProject;
    const epoch = getSessionEpoch();
    const taskId = pendingSubmit.taskId;
    const goal = pendingSubmit.goal;
    writeBusyRef.current = true;
    setWriteBusy(true);
    setWriteError(null);
    setWriteStatus(null);
    const result = await submitLiveTask({
      apiBase,
      projectId: project,
      taskId,
      goal,
      csrfToken,
      fetchImpl: sessionFetch,
    });
    if (getSessionEpoch() !== epoch) {
      return;
    }
    writeBusyRef.current = false;
    setWriteBusy(false);
    setPendingSubmit(null);
    if (!result.ok) {
      setWriteError(formatWriteError(result.label));
      return;
    }
    const created = result.value;
    if (taskIdInputRef.current === taskId) {
      taskIdInputRef.current = '';
      setTaskIdInput('');
    }
    if (goalInputRef.current === goal) {
      goalInputRef.current = '';
      setGoalInput('');
      const cleared = clearStoredGoalDraft(project);
      setGoalDraftLabel(cleared.ok ? null : cleared.label);
    }
    // A confirmed submission updates the list; list reads started before it
    // are obsolete even if they arrive after the merge or refresh.
    taskListRevisionRef.current += 1;
    const current = taskListRef.current;
    if (current === null || current.project_id !== project) {
      // The list was never loaded or belongs to another scope: refresh it
      // authoritatively instead of inventing a truncated view.
      const refreshed = await loadTasks(project);
      if (getSessionEpoch() !== epoch) {
        return;
      }
      if (refreshed !== null && refreshed.tasks.some((task) => task.task_id === created.task_id)) {
        setSelectedTaskId(created.task_id);
        setWriteStatus(`Task ${created.task_id} submitted (${created.status}).`);
      } else {
        setWriteStatus(
          `Task ${created.task_id} submitted (${created.status}); reload the task list to view it.`,
        );
      }
      return;
    }
    const merged = mergeLiveTask(current, created);
    setTaskList(merged);
    if (merged.tasks.some((task) => task.task_id === created.task_id)) {
      setSelectedTaskId(created.task_id);
      setWriteStatus(`Task ${created.task_id} submitted (${created.status}).`);
    } else {
      setWriteStatus(
        `Task ${created.task_id} submitted (${created.status}); it lies beyond the 256-entry list window.`,
      );
    }
  };

  useEffect(() => {
    if (connectedProject === null || selectedTaskId === null) {
      setDraft('');
      setDraftLabel(null);
      return;
    }
    const stored = readLiveDraft(storage, connectedProject, selectedTaskId);
    if (stored.ok) {
      setDraft(stored.value);
      setDraftLabel(null);
    } else {
      setDraft('');
      setDraftLabel(stored.label);
    }
  }, [connectedProject, selectedTaskId, storage]);

  const changeDraft = (text: string) => {
    setDraft(text);
    if (connectedProject === null || selectedTaskId === null) {
      return;
    }
    const written = writeLiveDraft(storage, connectedProject, selectedTaskId, text);
    setDraftLabel(written.ok ? null : written.label);
  };

  const selectTask = (taskId: string) => {
    setSelectedTaskId(taskId);
    if (connectedProject !== null) {
      const stored = readLiveDraft(storage, connectedProject, taskId);
      setDraft(stored.ok ? stored.value : '');
      setDraftLabel(stored.ok ? null : stored.label);
    }
  };

  const mergeTaskIntoList = (project: string, task: LiveTaskSummary): TaskMergeOutcome => {
    const current = taskListRef.current;
    if (current === null || current.project_id !== project) {
      return 'unavailable';
    }
    const merged = mergeLiveTask(current, task);
    setTaskList(merged);
    if (merged.tasks.some((entry) => entry.task_id === task.task_id)) {
      setSelectedTaskId(task.task_id);
      return 'selected';
    }
    return 'beyond-window';
  };

  return {
    taskList,
    selectedTaskId,
    draft,
    draftLabel,
    taskIdInput,
    goalInput,
    goalDraftLabel,
    pendingSubmit,
    writeError,
    writeStatus,
    writeBusy,
    loadTasks,
    resetTaskList,
    resetSubmission,
    clearDraft,
    restoreGoalDraft,
    clearStoredGoalDraft,
    changeTaskId,
    changeGoal,
    changeDraft,
    selectTask,
    reviewSubmit,
    closeSubmitConfirm,
    confirmSubmit,
    mergeTaskIntoList,
  };
}
