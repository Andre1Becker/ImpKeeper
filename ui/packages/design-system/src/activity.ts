/**
 * Grouped live activity rendered only from typed WP01 event envelopes.
 *
 * Detail text is built from a fixed whitelist per event type. Payload free
 * text and any hidden-reasoning fields are never read, so they can never
 * reach the DOM, tests or announcements.
 */

import type { EventEnvelope, EventType } from './events';
import { taskStatusPresentation, waitReasonLabel } from './events';
import { parseLiveFileChangeEvent } from './live';

export interface ActivityItem {
  seq: number;
  type: EventType;
  icon: string;
  label: string;
  detail: string | null;
}

export interface ActivityGroup {
  taskId: string;
  items: ActivityItem[];
  latestLabel: string;
}

const EVENT_PRESENTATION: Record<EventType, { label: string; icon: string }> = {
  task_created: { label: 'Task created', icon: 'ph-file-plus' },
  task_status_changed: { label: 'Status changed', icon: 'ph-arrows-clockwise' },
  task_steered: { label: 'Task steered', icon: 'ph-compass' },
  task_strategy_changed: { label: 'Strategy changed', icon: 'ph-tree-structure' },
  task_goal_recorded: { label: 'Goal recorded', icon: 'ph-target' },
  resource_lease_changed: { label: 'Resource lease changed', icon: 'ph-lock' },
  impact_budget_changed: { label: 'Impact budget changed', icon: 'ph-gauge' },
  task_handover_recorded: { label: 'Handover recorded', icon: 'ph-arrow-left' },
  eta_updated: { label: 'ETA updated', icon: 'ph-clock' },
  failover_decision_recorded: { label: 'Failover decision recorded', icon: 'ph-warning-circle' },
  route_selection_explained: { label: 'Route selection explained', icon: 'ph-shield-check' },
  cost_evidence_recorded: { label: 'Cost evidence recorded', icon: 'ph-gauge' },
  context_rotated: { label: 'Context rotated', icon: 'ph-arrows-clockwise' },
  checkpoint_saved: { label: 'Checkpoint saved', icon: 'ph-floppy-disk' },
  effect_prepared: { label: 'Effect prepared', icon: 'ph-seal-check' },
  effect_dispatched: { label: 'Effect dispatched', icon: 'ph-paper-plane-right' },
  effect_confirmed: { label: 'Effect confirmed', icon: 'ph-check-circle' },
  effect_rejected: { label: 'Effect rejected', icon: 'ph-x-circle' },
  effect_uncertain: { label: 'Effect uncertain', icon: 'ph-question' },
  effect_reconciled: { label: 'Effect reconciled', icon: 'ph-arrows-clockwise' },
  effect_compensated: { label: 'Effect compensated', icon: 'ph-arrow-left' },
  owner_interaction_recorded: { label: 'Owner interaction recorded', icon: 'ph-user' },
  restart_recovery_recorded: {
    label: 'Restart recovery recorded',
    icon: 'ph-arrow-counter-clockwise',
  },
  achievement_unlocked: { label: 'Achievement unlocked', icon: 'ph-trophy' },
  file_change_applied: { label: 'File change applied', icon: 'ph-file-plus' },
};

/** Fixed label for an event type; never reads payload text. */
export function eventTypeLabel(type: EventType): string {
  return EVENT_PRESENTATION[type].label;
}

function detailFor(event: EventEnvelope): string | null {
  switch (event.type) {
    case 'task_status_changed': {
      // Canonical WP01 payloads carry `to` and `reason`; the recorded fixture
      // events additionally carry the `status` and `wait_reason` aliases.
      const status =
        typeof event.payload.to === 'string'
          ? event.payload.to
          : typeof event.payload.status === 'string'
            ? event.payload.status
            : '';
      const presentation = taskStatusPresentation(status);
      if (presentation.status === 'waiting') {
        const rawReason =
          typeof event.payload.reason === 'string'
            ? event.payload.reason
            : event.payload.wait_reason;
        const reason = typeof rawReason === 'string' ? waitReasonLabel(rawReason) : null;
        return reason
          ? `Status: Waiting for ${reason.toLowerCase()}`
          : 'Status: Waiting for unknown reason';
      }
      return `Status: ${presentation.label}`;
    }
    default:
      return null;
  }
}

export function activityItem(event: EventEnvelope): ActivityItem {
  const presentation = EVENT_PRESENTATION[event.type];
  return {
    seq: event.seq,
    type: event.type,
    icon: presentation.icon,
    label: presentation.label,
    detail: detailFor(event),
  };
}

/** One row of the live list: a single event, the events of one effect, or one applied file change. */
export type LiveEntry =
  | { kind: 'event'; item: ActivityItem }
  | { kind: 'effect'; seq: number; items: ActivityItem[] }
  | { kind: 'file_change'; seq: number; changeId: string; item: ActivityItem };

// Longer than any identifier the runner or conflict promotion derives.
const EFFECT_ID_MAX_CHARS = 1024;

/** An id usable for matching. A redacted id could make distinct effects look equal. */
function isEffectId(value: unknown): value is string {
  return (
    typeof value === 'string' &&
    value.length > 0 &&
    value.length <= EFFECT_ID_MAX_CHARS &&
    !/\p{Cc}/u.test(value) &&
    !value.includes('[REDACTED]')
  );
}

/**
 * Collects the effect events of one task and effect into one entry, placed at its
 * first event. The ids are only compared and are never part of the result.
 */
export function liveEntries(events: readonly EventEnvelope[]): LiveEntry[] {
  const entries: LiveEntry[] = [];
  const effects = new Map<string, ActivityItem[]>();
  for (const event of [...events].sort((a, b) => a.seq - b.seq)) {
    const item = activityItem(event);
    if (event.type === 'file_change_applied') {
      const change = parseLiveFileChangeEvent(event.payload);
      if (change !== null) {
        entries.push({ kind: 'file_change', seq: event.seq, changeId: change.change_id, item });
        continue;
      }
      entries.push({ kind: 'event', item });
      continue;
    }
    const { idem_key: idemKey, effect_id: effectId } = event.payload;
    if (!event.type.startsWith('effect_') || !isEffectId(idemKey) || !isEffectId(effectId)) {
      entries.push({ kind: 'event', item });
      continue;
    }
    const key = JSON.stringify([event.task_id, idemKey, effectId]);
    const known = effects.get(key);
    if (known) {
      known.push(item);
    } else {
      const items = [item];
      effects.set(key, items);
      entries.push({ kind: 'effect', seq: event.seq, items });
    }
  }
  return entries;
}

/**
 * Groups events per task in deterministic sequence order. No ordering or
 * content depends on wall-clock time, iteration order of object keys or
 * payload text.
 */
export function groupActivity(events: readonly EventEnvelope[]): ActivityGroup[] {
  const sorted = [...events].sort((a, b) => a.seq - b.seq);
  const groups = new Map<string, ActivityItem[]>();
  for (const event of sorted) {
    const items = groups.get(event.task_id) ?? [];
    items.push(activityItem(event));
    groups.set(event.task_id, items);
  }
  const result: ActivityGroup[] = [];
  for (const [taskId, items] of groups) {
    const latest = items[items.length - 1];
    result.push({
      taskId,
      items,
      latestLabel: latest ? (latest.detail ?? latest.label) : 'No activity',
    });
  }
  return result;
}

/** One grouped announcement per rendered change, never per token or event. */
export function groupAnnouncement(groups: readonly ActivityGroup[]): string {
  if (groups.length === 0) {
    return 'No recorded activity.';
  }
  let eventCount = 0;
  let latestSeq = -1;
  let latestLabel = 'Unknown';
  for (const group of groups) {
    for (const item of group.items) {
      eventCount += 1;
      if (item.seq > latestSeq) {
        latestSeq = item.seq;
        latestLabel = item.detail ?? item.label;
      }
    }
  }
  return `Activity updated: ${eventCount} recorded events in ${groups.length} tasks. Latest: ${latestLabel}.`;
}
