import { formatRecordedUtc } from '../views';
import {
  buildSecurityView,
  parseSecurityReadModel,
  SECURITY_MAX_CATEGORY_ENTRIES,
  SECURITY_MAX_ENTRIES,
  type SecurityView as SecurityViewModel,
} from '../security-view';

function SecurityModel({ view }: { view: SecurityViewModel }) {
  return (
    <>
      <section
        className="sb-sec-section"
        aria-label="Security audit summary"
        data-testid="security-summary"
      >
        <h4>Audit summary</h4>
        <p className="sb-muted-note" data-testid="security-captured">
          Captured at {formatRecordedUtc(view.capturedAt)} UTC
        </p>
        <p className="sb-muted-note" data-testid="security-entry-count">
          Recorded entries: {view.entryCount}
        </p>
        <p
          className="sb-sec-status"
          data-testid="security-truncated-state"
          data-truncated={view.truncated ? 'true' : 'false'}
        >
          <span
            className={`ph ${view.truncated ? 'ph-warning-circle' : 'ph-check-circle'}`}
            aria-hidden="true"
          />
          <span>
            {view.truncated
              ? `Truncated: showing the most recent ${SECURITY_MAX_ENTRIES} entries; older entries are not included.`
              : 'Not truncated: all recorded entries are included.'}
          </span>
        </p>
        <p className="sb-muted-note" data-testid="security-redaction-note">
          Audit detail payloads are not included in this read model.
        </p>
      </section>

      <section
        className="sb-sec-section"
        aria-label="Security categories"
        data-testid="security-categories"
      >
        <h4>Categories ({view.categories.length})</h4>
        {view.entryCount === 0 ? (
          <p className="sb-empty" data-testid="security-empty">
            No recorded security audit entries.
          </p>
        ) : null}
        <ul className="sb-sec-category-list" data-testid="security-category-list">
          {view.categories.map((category) => (
            <li
              key={category.id}
              className="sb-sec-category"
              data-testid={`security-category-${category.id}`}
              data-category={category.id}
              data-count={category.count}
            >
              <h5 className="sb-sec-category-label">
                {category.label} ({category.count})
              </h5>
              {category.count === 0 ? (
                <span className="sb-empty" data-testid={`security-category-empty-${category.id}`}>
                  No recorded entries in this category.
                </span>
              ) : (
                <>
                  {category.truncated ? (
                    <span
                      className="sb-muted-note"
                      data-testid={`security-category-truncated-${category.id}`}
                    >
                      Showing the {SECURITY_MAX_CATEGORY_ENTRIES} most recent of {category.count}{' '}
                      entries.
                    </span>
                  ) : null}
                  <ul
                    className="sb-sec-entry-list"
                    data-testid={`security-category-entries-${category.id}`}
                  >
                    {category.entries.map((entry) => (
                      <li
                        key={entry.seq}
                        className="sb-sec-entry"
                        data-testid={`security-entry-${entry.seq}`}
                        data-action={entry.action}
                        data-outcome={entry.outcome}
                      >
                        <span className="sb-sec-entry-head">
                          <span className="sb-task-title">
                            #{entry.seq} · {entry.actionLabel}
                          </span>
                          <span className="sb-sec-pill" data-outcome={entry.outcome}>
                            <span className={`ph ${entry.outcomeIcon}`} aria-hidden="true" />
                            {entry.outcomeLabel}
                          </span>
                        </span>
                        <span className="sb-muted-note sb-sec-meta">
                          Actor: {entry.actor} · Target: {entry.target}
                        </span>
                        <span className="sb-muted-note sb-sec-meta">
                          Recorded {formatRecordedUtc(entry.createdAt)} UTC
                        </span>
                      </li>
                    ))}
                  </ul>
                </>
              )}
            </li>
          ))}
        </ul>
      </section>

      <p className="sb-readonly-note" data-testid="security-readonly-note">
        Read-only security view · no revoke, unlock, lock, export, edit or delete control · direct
        revocation from the view and live product API routes are carried forward · Local simulation
      </p>
    </>
  );
}

/**
 * Project-scoped read-only security dashboard management view. A malformed
 * read model fails closed with the fixed reason label and renders no summary,
 * category or entry partial data.
 */
export function SecurityView({ model }: { model: unknown }) {
  if (model === null || model === undefined) {
    return (
      <section
        className="sb-view-panel sb-sec"
        aria-label="Security management view"
        data-testid="security-view"
      >
        <p className="sb-empty" data-testid="security-absent">
          No security read model in this fixture.
        </p>
      </section>
    );
  }
  const parsed = parseSecurityReadModel(model);
  if (!parsed.ok) {
    return (
      <section
        className="sb-view-panel sb-sec"
        aria-label="Security management view"
        data-testid="security-view"
      >
        <div
          className="sb-card sb-card--resync"
          role="alert"
          data-testid="security-unavailable"
          data-security-reason={parsed.label}
        >
          <strong>Security view unavailable · {parsed.label}</strong>
          <p>
            The recorded security read model failed closed. No partial security data is rendered.
          </p>
        </div>
      </section>
    );
  }
  const view = buildSecurityView(parsed.value);
  return (
    <section
      className="sb-view-panel sb-sec"
      aria-label="Security management view"
      data-testid="security-view"
    >
      <div className="sb-section-head">
        <h3>Security ({view.entryCount})</h3>
        <span className="sb-muted-note">Read-only fixture</span>
      </div>
      <SecurityModel view={view} />
    </section>
  );
}
