import { useEffect, useRef, useState, type RefObject } from 'react';
import {
  ACHIEVEMENT_STATE_ICONS,
  ACHIEVEMENT_STATE_LABELS,
  OWNER_INTERACTION_LABELS,
  achievementSummaryText,
  achievementUnseenGoals,
  formatAchievementUnlockedAt,
  ownerInteractionDetail,
  type AchievementPage,
  type OwnerInteractionRecord,
} from '../achievements';

export interface ProfileEntryProps {
  unseenCount: number;
  expanded: boolean;
  onToggle: () => void;
  buttonRef?: RefObject<HTMLButtonElement | null>;
}

/** App-shell profile/account entry in the topbar with the unseen marker. */
export function ProfileEntry({ unseenCount, expanded, onToggle, buttonRef }: ProfileEntryProps) {
  return (
    <button
      ref={buttonRef}
      type="button"
      className="sb-profile-btn"
      data-testid="profile-entry"
      aria-haspopup="true"
      aria-expanded={expanded}
      aria-controls={expanded ? 'profile-menu' : undefined}
      onClick={onToggle}
    >
      <span className="ph ph-user-circle" aria-hidden="true" />
      <span className="sb-profile-label">Profile</span>
      {unseenCount > 0 ? (
        <span className="sb-profile-unseen" data-testid="profile-unseen-marker">
          <span className="ph ph-trophy" aria-hidden="true" />
          <span>{unseenCount} unseen</span>
        </span>
      ) : null}
    </button>
  );
}

export interface ProfileMenuProps {
  page: AchievementPage | null;
  error: string | null;
  unseenCount: number;
  onOpenAchievements: () => void;
  onClose: () => void;
}

/** App-shell profile menu with the profile-wide summary and Achievements entry. */
export function ProfileMenu({
  page,
  error,
  unseenCount,
  onOpenAchievements,
  onClose,
}: ProfileMenuProps) {
  return (
    <div
      id="profile-menu"
      className="sb-profile-menu"
      data-testid="profile-menu"
      role="region"
      aria-label="Profile menu"
    >
      <div className="sb-profile-menu-head">
        <h2>Profile</h2>
        <button
          type="button"
          className="sb-ghost-btn"
          data-testid="close-profile-menu"
          onClick={onClose}
        >
          Close profile menu
        </button>
      </div>
      {page ? (
        <>
          <p className="sb-profile-id" data-testid="profile-id">
            Profile {page.profile_id}
          </p>
          <p className="sb-profile-summary" data-testid="profile-summary">
            {achievementSummaryText(page)}
          </p>
          <p className="sb-muted-note" data-testid="profile-menu-unseen">
            Unseen achievements: {unseenCount}
          </p>
        </>
      ) : error ? (
        <p className="sb-error-note" role="alert" data-testid="profile-menu-error">
          Achievements unavailable ({error}).
        </p>
      ) : (
        <p className="sb-empty" data-testid="profile-menu-absent">
          No achievements read model in this fixture.
        </p>
      )}
      <button
        type="button"
        className="sb-primary-btn"
        data-testid="open-achievements"
        onClick={onOpenAchievements}
      >
        Achievements
      </button>
    </div>
  );
}

export interface AchievementsPageProps {
  page: AchievementPage | null;
  error: string | null;
  unseenCount: number;
  onClose: () => void;
  onMarkSeen: () => void;
  interactions: readonly OwnerInteractionRecord[];
  headingRef?: RefObject<HTMLHeadingElement | null>;
}

/** App-shell Achievements page: profile-wide summary, goals and interactions. */
export function AchievementsPage({
  page,
  error,
  unseenCount,
  onClose,
  onMarkSeen,
  interactions,
  headingRef,
}: AchievementsPageProps) {
  return (
    <div
      className="sb-achievements"
      data-testid="achievements-page"
      role="region"
      aria-label="Achievements"
    >
      <div className="sb-panel-inner sb-achievements-inner">
        <div className="sb-side-head">
          <h2 ref={headingRef} tabIndex={-1} data-testid="achievements-heading">
            Achievements
          </h2>
          <button
            type="button"
            className="sb-ghost-btn"
            data-testid="close-achievements"
            onClick={onClose}
          >
            Back to workspace
          </button>
        </div>
        {error ? (
          <div className="sb-card sb-card--resync" role="alert" data-testid="achievements-error">
            <strong>Achievements unavailable · {error}</strong>
            <p className="sb-muted-note">
              The recorded profile achievements read model failed closed.
            </p>
          </div>
        ) : page ? (
          <>
            <p className="sb-achievements-summary" data-testid="achievements-summary">
              {achievementSummaryText(page)} · profile {page.profile_id}
            </p>
            <p className="sb-muted-note" data-testid="achievements-unseen">
              Unseen achievements: {unseenCount}
            </p>
            <div className="sb-button-row">
              <button
                type="button"
                className="sb-ghost-btn"
                data-testid="achievements-mark-seen"
                disabled={unseenCount === 0}
                onClick={onMarkSeen}
              >
                Mark notices seen
              </button>
            </div>
            <ul className="sb-achievement-list" data-testid="achievement-goals">
              {page.goals.map((goal) => (
                <li
                  key={goal.slot}
                  className="sb-achievement"
                  data-testid={`achievement-goal-${goal.slot}`}
                  data-kind={goal.kind}
                  data-unlocked={goal.unlocked}
                >
                  <div className="sb-achievement-head">
                    <span className="sb-achievement-name">{goal.name}</span>
                    <span className="sb-achievement-state">
                      <span
                        className={`ph ${
                          ACHIEVEMENT_STATE_ICONS[goal.unlocked ? 'unlocked' : 'locked']
                        }`}
                        aria-hidden="true"
                      />
                      {ACHIEVEMENT_STATE_LABELS[goal.unlocked ? 'unlocked' : 'locked']}
                    </span>
                  </div>
                  {goal.unlocked && goal.unlocked_at !== null ? (
                    <p
                      className="sb-achievement-meta"
                      data-testid={`achievement-unlocked-at-${goal.slot}`}
                    >
                      Unlocked at {formatAchievementUnlockedAt(goal.unlocked_at)}
                    </p>
                  ) : null}
                  {goal.progress !== null ? (
                    <p
                      className="sb-achievement-progress"
                      data-testid={`achievement-progress-${goal.slot}`}
                    >
                      Progress {goal.progress.current} of {goal.progress.target}
                    </p>
                  ) : null}
                </li>
              ))}
            </ul>
          </>
        ) : (
          <p className="sb-empty" data-testid="achievements-absent">
            No achievements read model in this fixture.
          </p>
        )}
        <section className="sb-achievements-interactions" aria-label="Recorded owner interactions">
          <h3>Recorded owner interactions</h3>
          {interactions.length === 0 ? (
            <p className="sb-empty" data-testid="owner-interactions-empty">
              No owner interactions recorded in this session.
            </p>
          ) : (
            <ol className="sb-interaction-list" data-testid="owner-interactions">
              {interactions.map((record) => (
                <li key={record.seq} data-testid={`owner-interaction-${record.seq}`}>
                  <span className="sb-interaction-seq">#{record.seq}</span>{' '}
                  <span className="sb-interaction-kind">
                    {OWNER_INTERACTION_LABELS[record.payload.kind]}
                  </span>{' '}
                  <span className="sb-interaction-detail">
                    {ownerInteractionDetail(record.payload)}
                  </span>
                </li>
              ))}
            </ol>
          )}
          <p className="sb-muted-note">
            Fixture session only · recorded interactions are not persisted and never decide
            authority.
          </p>
        </section>
      </div>
    </div>
  );
}

export interface AchievementToastProps {
  page: AchievementPage;
  unseenCount: number;
  onMarkSeen: () => void;
}

const TOAST_VISIBLE_MS = 6000;
/** Matches the `sb-toast-out` animation duration. */
const TOAST_EXIT_MS = 300;

/**
 * Non-blocking app-wide unlock toast (polite status, no focus capture). It
 * slides away on its own without marking notices seen; a changed set of unseen
 * goals shows it again.
 */
export function AchievementToast({ page, unseenCount, onMarkSeen }: AchievementToastProps) {
  const unseen = unseenCount > 0 ? achievementUnseenGoals(page) : [];
  if (unseen.length === 0) {
    return null;
  }
  return (
    <TransientToast
      key={unseen.map((goal) => goal.slot).join(' ')}
      unseen={unseen}
      onMarkSeen={onMarkSeen}
    />
  );
}

function TransientToast({
  unseen,
  onMarkSeen,
}: {
  unseen: ReturnType<typeof achievementUnseenGoals>;
  onMarkSeen: () => void;
}) {
  const [phase, setPhase] = useState<'shown' | 'leaving' | 'gone'>('shown');
  const [hovered, setHovered] = useState(false);
  const [focused, setFocused] = useState(false);
  const remainingMs = useRef(TOAST_VISIBLE_MS);
  const paused = hovered || focused;

  useEffect(() => {
    // Once the exit slide has started it is not reversed under the pointer.
    if (paused) {
      return;
    }
    const startedAt = Date.now();
    const timer = setTimeout(() => setPhase('leaving'), remainingMs.current);
    return () => {
      clearTimeout(timer);
      // Never resume with less than a second left to read.
      remainingMs.current = Math.max(remainingMs.current - (Date.now() - startedAt), 1000);
    };
  }, [paused]);

  useEffect(() => {
    if (phase !== 'leaving') {
      return;
    }
    const timer = setTimeout(() => setPhase('gone'), TOAST_EXIT_MS);
    return () => clearTimeout(timer);
  }, [phase]);

  if (phase === 'gone') {
    return null;
  }
  return (
    <div
      className="sb-toast"
      role="status"
      aria-live="polite"
      data-testid="achievement-toast"
      data-state={phase}
      onMouseEnter={() => setHovered(true)}
      onMouseLeave={() => setHovered(false)}
      onFocus={() => setFocused(true)}
      onBlur={() => setFocused(false)}
    >
      <span className="ph ph-trophy" aria-hidden="true" />
      <div className="sb-toast-body">
        <strong>Achievement unlocked</strong>
        <ul className="sb-toast-list">
          {unseen.map((goal) => (
            <li key={goal.slot}>{goal.name}</li>
          ))}
        </ul>
      </div>
      <button
        type="button"
        className="sb-ghost-btn"
        data-testid="achievement-toast-mark-seen"
        onClick={onMarkSeen}
      >
        Mark notices seen
      </button>
    </div>
  );
}
