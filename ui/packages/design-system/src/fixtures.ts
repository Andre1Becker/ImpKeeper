/**
 * WP12 fixture model shared by every layout preset. Fixtures are explicitly
 * labelled simulation data and never carry real credentials, live events or
 * authority.
 */

import { parseAchievementPage, type AchievementPage } from './achievements';
import { ETA_MAX_DISPLAY_SECONDS, parseEtaEvent } from './eta';
import { parseEventEnvelope, type EventEnvelope, type ParseResult } from './events';
import { parseExtensionReadModel, type ExtensionReadModel } from './extensions';
import { parseSecurityReadModel, type SecurityReadModel } from './security-view';
import { parseAnalyticsReadModel, type AnalyticsReadModel } from './analytics-view';
import { parseSchedulerReadModel, type SchedulerReadModel } from './scheduler-view';
import { parseOptimizationReadModel, type OptimizationReadModel } from './optimization-view';
import { parseKnowledgeReadModel, type KnowledgeReadModel } from './knowledge';
import { parseVaultReadModel, type VaultReadModel } from './vault';
import {
  isOfficeToken,
  OFFICE_MAX_RECEIPTS,
  OFFICE_SLOT_STATES,
  type OfficeSlotState,
} from './office';
import { parseModelDisplay, type ModelDisplayFixture } from './quota-usage';

export const FIXTURE_INVALID = 'interface_fixture_invalid';
export const FIXTURE_EVENT_INVALID = 'interface_fixture_event';
export const FIXTURE_ETA_INVALID = 'interface_fixture_eta';
export const FIXTURE_KNOWLEDGE_INVALID = 'interface_fixture_knowledge';
export const FIXTURE_VAULT_INVALID = 'interface_fixture_vault';
export const FIXTURE_EXTENSION_INVALID = 'interface_fixture_extension';
export const FIXTURE_SECURITY_INVALID = 'interface_fixture_security';
export const FIXTURE_ANALYTICS_INVALID = 'interface_fixture_analytics';
export const FIXTURE_SCHEDULER_INVALID = 'interface_fixture_scheduler';
export const FIXTURE_OPTIMIZATION_INVALID = 'interface_fixture_optimization';
export const FIXTURE_ACHIEVEMENTS_INVALID = 'interface_fixture_achievements';
export const FIXTURE_MODEL_DISPLAY_INVALID = 'interface_fixture_model_display';

export const SIMULATION_LABEL = 'Local simulation' as const;

export interface FixtureMessage {
  role: 'user' | 'assistant';
  text: string;
}

export interface FixtureTask {
  id: string;
  title: string;
  status: string;
  waitReason: string | null;
  messages: FixtureMessage[];
  events: EventEnvelope[];
  retentionFloor: number | null;
  /** Recorded known reset or next eligible time (unix seconds); never an ETA. */
  nextEligibleAt: number | null;
}

export interface FixtureApproval {
  id: string;
  taskId: string;
  summary: string;
  state: 'pending';
}

export interface FixtureChangedFile {
  path: string;
  additions: number;
  deletions: number;
  /** Recorded removed line of the proposed fixture diff (simulation text only). */
  removedLine: string;
  /** Recorded added line of the proposed fixture diff (simulation text only). */
  addedLine: string;
}

export const FIXTURE_DIFF_LINE_MAX = 240;

export interface FixtureDependency {
  fromTaskId: string;
  toTaskId: string;
  satisfied: boolean;
}

/**
 * Recorded fixture agent assignment for the read-only Agents view. This is
 * simulation data only; it grants no authority and starts no agent process.
 */
export interface FixtureAgent {
  id: string;
  name: string;
  taskIds: string[];
}

export const FIXTURE_AGENT_ID_MAX = 64;
export const FIXTURE_AGENT_NAME_MAX = 120;
export const FIXTURE_AGENT_TASK_IDS_MAX = 64;
export const FIXTURE_AGENTS_MAX = 32;

/**
 * Recorded fixture delegation-slot fact for the read-only Office view. It is
 * simulation data only and grants no authority.
 */
export interface FixtureOfficeSlot {
  taskId: string;
  slot: string;
  state: OfficeSlotState;
  startedAt: number;
  finishedAt: number | null;
  receipts: number;
}

export const FIXTURE_OFFICE_SLOTS_MAX = 64;

const FIXTURE_OFFICE_SLOT_KEYS = [
  'taskId',
  'slot',
  'state',
  'startedAt',
  'finishedAt',
  'receipts',
] as const;

export interface FixtureScenario {
  id: string;
  kicker: string;
  title: string;
  tasks: FixtureTask[];
  pendingApproval: FixtureApproval | null;
  changedFiles: FixtureChangedFile[];
  dependencies: FixtureDependency[];
  /** Optional recorded agent assignments; normalized to an empty list when absent. */
  agents: FixtureAgent[];
  /** Optional recorded delegation-slot facts; normalized to an empty list when absent. */
  officeSlots: FixtureOfficeSlot[];
}

export interface FixtureRetentionProbe {
  taskId: string;
  retentionFloor: number;
  events: EventEnvelope[];
}

export interface ShellFixture {
  label: typeof SIMULATION_LABEL;
  projectId: string;
  projectName: string;
  branch: string;
  replayCursorKey: string;
  retentionProbe: FixtureRetentionProbe;
  scenarios: FixtureScenario[];
  /** Optional WP08/WP12 knowledge read model for the Knowledge view. */
  knowledge?: KnowledgeReadModel | null;
  /** Optional WP02/WP12 vault read model for the Vault view. */
  vault?: VaultReadModel | null;
  /** Optional WP09/WP12 extension registry read model for the Extensions view. */
  extensions?: ExtensionReadModel | null;
  /** Optional WP02/WP12 security dashboard read model for the Security view. */
  security?: SecurityReadModel | null;
  /** Optional WP10/WP12 analytics dashboard read model for the Analytics view. */
  analytics?: AnalyticsReadModel | null;
  /** Optional WP05/WP12 scheduler read model for the Scheduler view. */
  scheduler?: SchedulerReadModel | null;
  /** Optional WP12/WP14 optimization read model for the Optimization view. */
  optimization?: OptimizationReadModel | null;
  /** Optional profile-wide WP17 achievements read model for the Achievements page. */
  achievements?: AchievementPage | null;
  /** Optional fixture model display with recorded plan-quota usage and price. */
  modelDisplay?: ModelDisplayFixture | null;
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null && !Array.isArray(value);
}

function isString(value: unknown): value is string {
  return typeof value === 'string' && value.length > 0;
}

function hasControlCharacters(value: string): boolean {
  for (const character of value) {
    const code = character.codePointAt(0) ?? 0;
    if (code <= 0x1f || (code >= 0x7f && code <= 0x9f)) {
      return true;
    }
  }
  return false;
}

function isBoundedAgentText(value: unknown, max: number): value is string {
  if (typeof value !== 'string' || hasControlCharacters(value)) {
    return false;
  }
  const points = Array.from(value).length;
  return points > 0 && points <= max;
}

export function validateShellFixture(input: unknown): ParseResult<ShellFixture> {
  if (!isRecord(input)) {
    return { ok: false, label: FIXTURE_INVALID };
  }
  if (
    input.label !== SIMULATION_LABEL ||
    !isString(input.projectId) ||
    !isString(input.projectName) ||
    !isString(input.branch) ||
    !isString(input.replayCursorKey) ||
    !Array.isArray(input.scenarios) ||
    input.scenarios.length === 0
  ) {
    return { ok: false, label: FIXTURE_INVALID };
  }
  const scenarios: FixtureScenario[] = [];
  for (const rawScenario of input.scenarios) {
    if (!isRecord(rawScenario)) {
      return { ok: false, label: FIXTURE_INVALID };
    }
    if (
      !isString(rawScenario.id) ||
      !isString(rawScenario.kicker) ||
      !isString(rawScenario.title) ||
      !Array.isArray(rawScenario.tasks) ||
      rawScenario.tasks.length === 0 ||
      !Array.isArray(rawScenario.changedFiles) ||
      !Array.isArray(rawScenario.dependencies)
    ) {
      return { ok: false, label: FIXTURE_INVALID };
    }
    if (rawScenario.pendingApproval !== null) {
      if (!isRecord(rawScenario.pendingApproval)) {
        return { ok: false, label: FIXTURE_INVALID };
      }
      const approval = rawScenario.pendingApproval;
      if (
        !isString(approval.id) ||
        !isString(approval.taskId) ||
        !isString(approval.summary) ||
        approval.state !== 'pending'
      ) {
        return { ok: false, label: FIXTURE_INVALID };
      }
    }
    const tasks: FixtureTask[] = [];
    for (const rawTask of rawScenario.tasks) {
      if (!isRecord(rawTask)) {
        return { ok: false, label: FIXTURE_INVALID };
      }
      if (
        !isString(rawTask.id) ||
        !isString(rawTask.title) ||
        !isString(rawTask.status) ||
        !Array.isArray(rawTask.messages) ||
        !Array.isArray(rawTask.events)
      ) {
        return { ok: false, label: FIXTURE_INVALID };
      }
      if (
        rawTask.waitReason !== null &&
        rawTask.waitReason !== undefined &&
        !isString(rawTask.waitReason)
      ) {
        return { ok: false, label: FIXTURE_INVALID };
      }
      const messages: FixtureMessage[] = [];
      for (const rawMessage of rawTask.messages) {
        if (
          !isRecord(rawMessage) ||
          (rawMessage.role !== 'user' && rawMessage.role !== 'assistant') ||
          !isString(rawMessage.text)
        ) {
          return { ok: false, label: FIXTURE_INVALID };
        }
        messages.push({ role: rawMessage.role, text: rawMessage.text });
      }
      const events: EventEnvelope[] = [];
      let previousSeq = -1;
      for (const rawEvent of rawTask.events) {
        const parsed = parseEventEnvelope(rawEvent);
        if (!parsed.ok) {
          return { ok: false, label: FIXTURE_EVENT_INVALID };
        }
        if (parsed.value.project_id !== input.projectId || parsed.value.task_id !== rawTask.id) {
          return { ok: false, label: FIXTURE_EVENT_INVALID };
        }
        if (parsed.value.seq <= previousSeq) {
          return { ok: false, label: FIXTURE_EVENT_INVALID };
        }
        if (parsed.value.type === 'eta_updated' && !parseEtaEvent(parsed.value).ok) {
          return { ok: false, label: FIXTURE_ETA_INVALID };
        }
        previousSeq = parsed.value.seq;
        events.push(parsed.value);
      }
      let nextEligibleAt: number | null = null;
      if (rawTask.nextEligibleAt !== null && rawTask.nextEligibleAt !== undefined) {
        if (
          typeof rawTask.nextEligibleAt !== 'number' ||
          !Number.isSafeInteger(rawTask.nextEligibleAt) ||
          rawTask.nextEligibleAt < 0 ||
          rawTask.nextEligibleAt > ETA_MAX_DISPLAY_SECONDS
        ) {
          return { ok: false, label: FIXTURE_INVALID };
        }
        nextEligibleAt = rawTask.nextEligibleAt;
      }
      let retentionFloor: number | null = null;
      if (rawTask.retentionFloor !== null && rawTask.retentionFloor !== undefined) {
        if (
          typeof rawTask.retentionFloor !== 'number' ||
          !Number.isInteger(rawTask.retentionFloor) ||
          rawTask.retentionFloor < 1
        ) {
          return { ok: false, label: FIXTURE_INVALID };
        }
        retentionFloor = rawTask.retentionFloor;
      }
      if (retentionFloor !== null && events.some((event) => event.seq < retentionFloor)) {
        return { ok: false, label: FIXTURE_EVENT_INVALID };
      }
      tasks.push({
        id: rawTask.id,
        title: rawTask.title,
        status: rawTask.status,
        waitReason: typeof rawTask.waitReason === 'string' ? rawTask.waitReason : null,
        messages,
        events,
        retentionFloor,
        nextEligibleAt,
      });
    }
    if (new Set(tasks.map((task) => task.id)).size !== tasks.length) {
      return { ok: false, label: FIXTURE_INVALID };
    }
    const changedFiles: FixtureChangedFile[] = [];
    for (const rawFile of rawScenario.changedFiles) {
      if (
        !isRecord(rawFile) ||
        !isString(rawFile.path) ||
        typeof rawFile.additions !== 'number' ||
        typeof rawFile.deletions !== 'number' ||
        !Number.isInteger(rawFile.additions) ||
        !Number.isInteger(rawFile.deletions) ||
        rawFile.additions < 0 ||
        rawFile.deletions < 0
      ) {
        return { ok: false, label: FIXTURE_INVALID };
      }
      if (
        !isBoundedAgentText(rawFile.removedLine, FIXTURE_DIFF_LINE_MAX) ||
        !isBoundedAgentText(rawFile.addedLine, FIXTURE_DIFF_LINE_MAX)
      ) {
        return { ok: false, label: FIXTURE_INVALID };
      }
      changedFiles.push({
        path: rawFile.path,
        additions: rawFile.additions,
        deletions: rawFile.deletions,
        removedLine: rawFile.removedLine,
        addedLine: rawFile.addedLine,
      });
    }
    const dependencies: FixtureDependency[] = [];
    for (const rawDependency of rawScenario.dependencies) {
      if (
        !isRecord(rawDependency) ||
        !isString(rawDependency.fromTaskId) ||
        !isString(rawDependency.toTaskId) ||
        typeof rawDependency.satisfied !== 'boolean'
      ) {
        return { ok: false, label: FIXTURE_INVALID };
      }
      dependencies.push({
        fromTaskId: rawDependency.fromTaskId,
        toTaskId: rawDependency.toTaskId,
        satisfied: rawDependency.satisfied,
      });
    }
    const taskIds = new Set(tasks.map((task) => task.id));
    if (
      rawScenario.pendingApproval !== null &&
      !taskIds.has((rawScenario.pendingApproval as unknown as FixtureApproval).taskId)
    ) {
      return { ok: false, label: FIXTURE_INVALID };
    }
    for (const dependency of dependencies) {
      if (!taskIds.has(dependency.fromTaskId) || !taskIds.has(dependency.toTaskId)) {
        return { ok: false, label: FIXTURE_INVALID };
      }
    }
    const agents: FixtureAgent[] = [];
    const rawAgents = rawScenario.agents;
    if (rawAgents !== undefined) {
      if (!Array.isArray(rawAgents) || rawAgents.length > FIXTURE_AGENTS_MAX) {
        return { ok: false, label: FIXTURE_INVALID };
      }
      const agentIds = new Set<string>();
      const assignedTaskIds = new Set<string>();
      for (const rawAgent of rawAgents) {
        if (!isRecord(rawAgent)) {
          return { ok: false, label: FIXTURE_INVALID };
        }
        const agentKeys = Object.keys(rawAgent);
        if (
          agentKeys.length !== 3 ||
          !agentKeys.includes('id') ||
          !agentKeys.includes('name') ||
          !agentKeys.includes('taskIds')
        ) {
          return { ok: false, label: FIXTURE_INVALID };
        }
        if (
          !isBoundedAgentText(rawAgent.id, FIXTURE_AGENT_ID_MAX) ||
          agentIds.has(rawAgent.id) ||
          !isBoundedAgentText(rawAgent.name, FIXTURE_AGENT_NAME_MAX) ||
          !Array.isArray(rawAgent.taskIds) ||
          rawAgent.taskIds.length === 0 ||
          rawAgent.taskIds.length > FIXTURE_AGENT_TASK_IDS_MAX
        ) {
          return { ok: false, label: FIXTURE_INVALID };
        }
        agentIds.add(rawAgent.id);
        const agentTaskIds: string[] = [];
        for (const rawTaskId of rawAgent.taskIds) {
          if (
            typeof rawTaskId !== 'string' ||
            !taskIds.has(rawTaskId) ||
            assignedTaskIds.has(rawTaskId) ||
            agentTaskIds.includes(rawTaskId)
          ) {
            return { ok: false, label: FIXTURE_INVALID };
          }
          assignedTaskIds.add(rawTaskId);
          agentTaskIds.push(rawTaskId);
        }
        agents.push({ id: rawAgent.id, name: rawAgent.name, taskIds: agentTaskIds });
      }
    }
    const officeSlots: FixtureOfficeSlot[] = [];
    const rawOfficeSlots = rawScenario.officeSlots;
    if (rawOfficeSlots !== undefined) {
      if (!Array.isArray(rawOfficeSlots) || rawOfficeSlots.length > FIXTURE_OFFICE_SLOTS_MAX) {
        return { ok: false, label: FIXTURE_INVALID };
      }
      const seenSlots = new Set<string>();
      for (const rawSlot of rawOfficeSlots) {
        if (!isRecord(rawSlot)) {
          return { ok: false, label: FIXTURE_INVALID };
        }
        const slotKeys = Object.keys(rawSlot);
        if (
          slotKeys.length !== FIXTURE_OFFICE_SLOT_KEYS.length ||
          !FIXTURE_OFFICE_SLOT_KEYS.every((key) => slotKeys.includes(key))
        ) {
          return { ok: false, label: FIXTURE_INVALID };
        }
        if (
          !isOfficeToken(rawSlot.taskId) ||
          !taskIds.has(rawSlot.taskId) ||
          !isOfficeToken(rawSlot.slot) ||
          typeof rawSlot.state !== 'string' ||
          !(OFFICE_SLOT_STATES as readonly string[]).includes(rawSlot.state) ||
          typeof rawSlot.startedAt !== 'number' ||
          !Number.isSafeInteger(rawSlot.startedAt) ||
          rawSlot.startedAt < 0 ||
          typeof rawSlot.receipts !== 'number' ||
          !Number.isSafeInteger(rawSlot.receipts) ||
          rawSlot.receipts < 0 ||
          rawSlot.receipts > OFFICE_MAX_RECEIPTS
        ) {
          return { ok: false, label: FIXTURE_INVALID };
        }
        const slotKey = `${rawSlot.taskId}\u0000${rawSlot.slot}`;
        if (seenSlots.has(slotKey)) {
          return { ok: false, label: FIXTURE_INVALID };
        }
        seenSlots.add(slotKey);
        let finishedAt: number | null = null;
        if (rawSlot.state === 'started') {
          if (rawSlot.finishedAt !== null) {
            return { ok: false, label: FIXTURE_INVALID };
          }
        } else {
          if (
            typeof rawSlot.finishedAt !== 'number' ||
            !Number.isSafeInteger(rawSlot.finishedAt) ||
            rawSlot.finishedAt < rawSlot.startedAt
          ) {
            return { ok: false, label: FIXTURE_INVALID };
          }
          finishedAt = rawSlot.finishedAt;
        }
        officeSlots.push({
          taskId: rawSlot.taskId,
          slot: rawSlot.slot,
          state: rawSlot.state as OfficeSlotState,
          startedAt: rawSlot.startedAt,
          finishedAt,
          receipts: rawSlot.receipts,
        });
      }
    }
    scenarios.push({
      id: rawScenario.id,
      kicker: rawScenario.kicker,
      title: rawScenario.title,
      tasks,
      pendingApproval: rawScenario.pendingApproval as unknown as FixtureApproval | null,
      changedFiles,
      dependencies,
      agents,
      officeSlots,
    });
  }
  const rawProbe = input.retentionProbe;
  if (
    !isRecord(rawProbe) ||
    !isString(rawProbe.taskId) ||
    typeof rawProbe.retentionFloor !== 'number' ||
    !Number.isInteger(rawProbe.retentionFloor) ||
    rawProbe.retentionFloor < 2 ||
    !Array.isArray(rawProbe.events) ||
    rawProbe.events.length === 0
  ) {
    return { ok: false, label: FIXTURE_INVALID };
  }
  const probeEvents: EventEnvelope[] = [];
  let probePreviousSeq = -1;
  for (const rawEvent of rawProbe.events) {
    const parsed = parseEventEnvelope(rawEvent);
    if (!parsed.ok) {
      return { ok: false, label: FIXTURE_EVENT_INVALID };
    }
    if (
      parsed.value.project_id !== input.projectId ||
      parsed.value.task_id !== rawProbe.taskId ||
      parsed.value.seq < rawProbe.retentionFloor ||
      parsed.value.seq <= probePreviousSeq
    ) {
      return { ok: false, label: FIXTURE_EVENT_INVALID };
    }
    probePreviousSeq = parsed.value.seq;
    probeEvents.push(parsed.value);
  }
  let knowledge: KnowledgeReadModel | null = null;
  if (input.knowledge !== null && input.knowledge !== undefined) {
    const parsedKnowledge = parseKnowledgeReadModel(input.knowledge);
    if (!parsedKnowledge.ok) {
      return { ok: false, label: FIXTURE_KNOWLEDGE_INVALID };
    }
    if (parsedKnowledge.value.project_id !== input.projectId) {
      return { ok: false, label: FIXTURE_KNOWLEDGE_INVALID };
    }
    knowledge = parsedKnowledge.value;
  }
  let vault: VaultReadModel | null = null;
  if (input.vault !== null && input.vault !== undefined) {
    const parsedVault = parseVaultReadModel(input.vault);
    if (!parsedVault.ok) {
      return { ok: false, label: FIXTURE_VAULT_INVALID };
    }
    if (parsedVault.value.project_id !== input.projectId) {
      return { ok: false, label: FIXTURE_VAULT_INVALID };
    }
    vault = parsedVault.value;
  }
  let extensions: ExtensionReadModel | null = null;
  if (input.extensions !== null && input.extensions !== undefined) {
    const parsedExtensions = parseExtensionReadModel(input.extensions);
    if (!parsedExtensions.ok) {
      return { ok: false, label: FIXTURE_EXTENSION_INVALID };
    }
    if (parsedExtensions.value.project_id !== input.projectId) {
      return { ok: false, label: FIXTURE_EXTENSION_INVALID };
    }
    extensions = parsedExtensions.value;
  }
  let security: SecurityReadModel | null = null;
  if (input.security !== null && input.security !== undefined) {
    const parsedSecurity = parseSecurityReadModel(input.security);
    if (!parsedSecurity.ok) {
      return { ok: false, label: FIXTURE_SECURITY_INVALID };
    }
    if (parsedSecurity.value.project_id !== input.projectId) {
      return { ok: false, label: FIXTURE_SECURITY_INVALID };
    }
    security = parsedSecurity.value;
  }
  let analytics: AnalyticsReadModel | null = null;
  if (input.analytics !== null && input.analytics !== undefined) {
    const parsedAnalytics = parseAnalyticsReadModel(input.analytics);
    if (!parsedAnalytics.ok) {
      return { ok: false, label: FIXTURE_ANALYTICS_INVALID };
    }
    if (parsedAnalytics.value.project_id !== input.projectId) {
      return { ok: false, label: FIXTURE_ANALYTICS_INVALID };
    }
    analytics = parsedAnalytics.value;
  }
  let scheduler: SchedulerReadModel | null = null;
  if (input.scheduler !== null && input.scheduler !== undefined) {
    const parsedScheduler = parseSchedulerReadModel(input.scheduler);
    if (!parsedScheduler.ok) {
      return { ok: false, label: FIXTURE_SCHEDULER_INVALID };
    }
    if (parsedScheduler.value.project_id !== input.projectId) {
      return { ok: false, label: FIXTURE_SCHEDULER_INVALID };
    }
    scheduler = parsedScheduler.value;
  }
  let optimization: OptimizationReadModel | null = null;
  if (input.optimization !== null && input.optimization !== undefined) {
    const parsedOptimization = parseOptimizationReadModel(input.optimization);
    if (!parsedOptimization.ok) {
      return { ok: false, label: FIXTURE_OPTIMIZATION_INVALID };
    }
    if (parsedOptimization.value.project_id !== input.projectId) {
      return { ok: false, label: FIXTURE_OPTIMIZATION_INVALID };
    }
    optimization = parsedOptimization.value;
  }
  let achievements: AchievementPage | null = null;
  if (input.achievements !== null && input.achievements !== undefined) {
    const parsedAchievements = parseAchievementPage(input.achievements);
    if (!parsedAchievements.ok) {
      return { ok: false, label: FIXTURE_ACHIEVEMENTS_INVALID };
    }
    achievements = parsedAchievements.value;
  }
  let modelDisplay: ModelDisplayFixture | null = null;
  if (input.modelDisplay !== null && input.modelDisplay !== undefined) {
    const parsedModelDisplay = parseModelDisplay(input.modelDisplay);
    if (!parsedModelDisplay.ok) {
      return { ok: false, label: FIXTURE_MODEL_DISPLAY_INVALID };
    }
    if (
      parsedModelDisplay.value.quotaUsage !== null &&
      parsedModelDisplay.value.quotaUsage.project_id !== input.projectId
    ) {
      return { ok: false, label: FIXTURE_MODEL_DISPLAY_INVALID };
    }
    modelDisplay = parsedModelDisplay.value;
  }
  return {
    ok: true,
    value: {
      label: SIMULATION_LABEL,
      projectId: input.projectId,
      projectName: input.projectName,
      branch: input.branch,
      replayCursorKey: input.replayCursorKey,
      retentionProbe: {
        taskId: rawProbe.taskId,
        retentionFloor: rawProbe.retentionFloor,
        events: probeEvents,
      },
      scenarios,
      knowledge,
      vault,
      extensions,
      security,
      analytics,
      scheduler,
      optimization,
      achievements,
      modelDisplay,
    },
  };
}
