import type { ActivityGroup } from '../activity';
import { groupAnnouncement } from '../activity';

export interface ActivityPanelProps {
  groups: ActivityGroup[];
}

/**
 * Grouped activity rendered from typed event envelopes only. One polite
 * status region announces a grouped summary, never per-token updates.
 */
export function ActivityPanel({ groups }: ActivityPanelProps) {
  const total = groups.reduce((count, group) => count + group.items.length, 0);
  return (
    <section className="sb-activity" aria-label="Grouped activity">
      <div className="sb-section-head">
        <h3>Activity ({total})</h3>
        <span className="sb-muted-note">Typed events only</span>
      </div>
      {groups.length === 0 ? (
        <p className="sb-empty">No recorded activity.</p>
      ) : (
        <div className="sb-activity-groups">
          {groups.map((group) => (
            <section
              className="sb-activity-group"
              key={group.taskId}
              aria-label={`Activity for ${group.taskId}`}
            >
              <h4 className="sb-group-head">
                <code className="sb-task-id">{group.taskId}</code>
                <span className="sb-group-latest">{group.latestLabel}</span>
              </h4>
              <ul className="sb-activity-list">
                {group.items.map((item) => (
                  <li key={item.seq} className="sb-activity-item" data-event-type={item.type}>
                    <span className={`ph ${item.icon} sb-activity-icon`} aria-hidden="true" />
                    <span className="sb-activity-text">
                      <span className="sb-activity-label">{item.label}</span>
                      {item.detail ? (
                        <span className="sb-activity-detail">{item.detail}</span>
                      ) : null}
                    </span>
                  </li>
                ))}
              </ul>
            </section>
          ))}
        </div>
      )}
      <div
        className="sb-sr-only"
        role="status"
        aria-live="polite"
        aria-atomic="true"
        data-testid="activity-announcement"
      >
        {groupAnnouncement(groups)}
      </div>
    </section>
  );
}
