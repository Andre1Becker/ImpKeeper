import { formatRecordedUtc, formatRecordedUtcDateTime } from '../views';
import {
  ANALYTICS_MAX_BREAKDOWN_ROWS,
  buildAnalyticsView,
  parseAnalyticsReadModel,
  type AnalyticsView as AnalyticsViewModel,
} from '../analytics-view';

function AnalyticsModel({ view }: { view: AnalyticsViewModel }) {
  return (
    <>
      <section
        className="sb-an-section"
        aria-label="Analytics summary"
        data-testid="analytics-summary"
      >
        <h4>Analytics summary</h4>
        <p className="sb-muted-note" data-testid="analytics-captured">
          Captured at {formatRecordedUtc(view.capturedAt)} UTC
        </p>
        <p className="sb-muted-note" data-testid="analytics-window">
          {`Window: ${formatRecordedUtcDateTime(view.window.startAt)}–${formatRecordedUtcDateTime(view.window.endAt)} UTC`}
        </p>
        <p className="sb-muted-note" data-testid="analytics-comparison">
          {view.comparison === null
            ? 'No comparison period recorded.'
            : `Comparison: ${formatRecordedUtcDateTime(view.comparison.startAt)}–${formatRecordedUtcDateTime(view.comparison.endAt)} UTC`}
        </p>
        <h5 className="sb-an-filters-label">Filters</h5>
        {view.filters.length === 0 ? (
          <p className="sb-empty" data-testid="analytics-filters-empty">
            No filters recorded.
          </p>
        ) : (
          <ul className="sb-an-filter-list" data-testid="analytics-filters">
            {view.filters.map((filter) => (
              <li
                key={filter.text}
                className="sb-an-filter"
                data-testid="analytics-filter"
                data-dimension={filter.dimension}
              >
                {filter.text}
              </li>
            ))}
          </ul>
        )}
      </section>

      <section
        className="sb-an-section"
        aria-label="Analytics categories"
        data-testid="analytics-categories"
      >
        <h4>Categories ({view.categories.length})</h4>
        <p className="sb-muted-note" data-testid="analytics-evidence-legend">
          Values are labelled Measured / Provider reported / Calculated / Estimated / Unknown;
          Unknown is never rendered as 0.
        </p>
        <ul className="sb-an-category-list" data-testid="analytics-category-list">
          {view.categories.map((category) => (
            <li
              key={category.id}
              className="sb-an-category"
              data-testid={`analytics-category-${category.id}`}
              data-category={category.id}
            >
              <h5 className="sb-an-category-label">{category.label}</h5>
              {category.metrics.length === 0 ? (
                <span
                  className="sb-empty"
                  data-testid={`analytics-category-metrics-empty-${category.id}`}
                >
                  No recorded metrics in this category.
                </span>
              ) : (
                <ul
                  className="sb-an-metric-list"
                  data-testid={`analytics-category-metrics-${category.id}`}
                >
                  {category.metrics.map((metric) => (
                    <li
                      key={metric.id}
                      className="sb-an-metric"
                      data-testid={`analytics-metric-${category.id}-${metric.id}`}
                      data-metric={metric.id}
                      data-label={metric.label}
                    >
                      <span className="sb-task-title">{metric.metricLabel}</span>
                      <span className="sb-an-pill" data-label={metric.label}>
                        <span className={`ph ${metric.labelIcon}`} aria-hidden="true" />
                        {metric.labelText}
                      </span>
                      <span
                        className="sb-an-value"
                        data-testid={`analytics-metric-value-${category.id}-${metric.id}`}
                      >
                        {metric.valueText}
                      </span>
                      {metric.comparisonText !== null ? (
                        <span
                          className="sb-muted-note sb-an-comparison"
                          data-testid={`analytics-metric-comparison-${category.id}-${metric.id}`}
                        >
                          Comparison: {metric.comparisonText}
                        </span>
                      ) : null}
                    </li>
                  ))}
                </ul>
              )}
              {category.breakdown.length === 0 ? (
                <span
                  className="sb-empty"
                  data-testid={`analytics-category-breakdown-empty-${category.id}`}
                >
                  No recorded breakdown rows in this category.
                </span>
              ) : (
                <ul
                  className="sb-an-breakdown-list"
                  data-testid={`analytics-category-breakdown-${category.id}`}
                >
                  {category.breakdown.map((row) => (
                    <li
                      key={row.key}
                      className="sb-an-breakdown"
                      data-testid={`analytics-breakdown-${category.id}-${row.key}`}
                      data-key={row.key}
                      data-label={row.label}
                    >
                      <span className="sb-task-title">{row.key}</span>
                      <span className="sb-an-pill" data-label={row.label}>
                        <span className={`ph ${row.labelIcon}`} aria-hidden="true" />
                        {row.labelText}
                      </span>
                      <span className="sb-an-value">{row.valueText}</span>
                    </li>
                  ))}
                </ul>
              )}
              <p
                className="sb-an-status"
                data-testid={`analytics-category-truncated-${category.id}`}
                data-truncated={category.truncated ? 'true' : 'false'}
              >
                <span
                  className={`ph ${category.truncated ? 'ph-warning-circle' : 'ph-check-circle'}`}
                  aria-hidden="true"
                />
                <span>
                  {category.truncated
                    ? `Showing the first ${ANALYTICS_MAX_BREAKDOWN_ROWS} breakdown rows; further rows are not included.`
                    : 'Not truncated: all recorded breakdown rows are included.'}
                </span>
              </p>
            </li>
          ))}
        </ul>
      </section>

      <p className="sb-readonly-note" data-testid="analytics-readonly-note">
        Read-only analytics view · opening this view makes no model or network request · analytics
        filters, comparison controls and export controls and live product API routes are carried
        forward · no interactive filter, export, edit or delete control exists · Local simulation
      </p>
    </>
  );
}

/**
 * Project-scoped read-only analytics dashboard management view. A malformed
 * read model fails closed with the fixed reason label and renders no summary,
 * window, comparison, filter, category, metric or breakdown partial data.
 */
export function AnalyticsView({ model }: { model: unknown }) {
  if (model === null || model === undefined) {
    return (
      <section
        className="sb-view-panel sb-an"
        aria-label="Analytics management view"
        data-testid="analytics-view"
      >
        <p className="sb-empty" data-testid="analytics-absent">
          No analytics read model in this fixture.
        </p>
      </section>
    );
  }
  const parsed = parseAnalyticsReadModel(model);
  if (!parsed.ok) {
    return (
      <section
        className="sb-view-panel sb-an"
        aria-label="Analytics management view"
        data-testid="analytics-view"
      >
        <div
          className="sb-card sb-card--resync"
          role="alert"
          data-testid="analytics-unavailable"
          data-analytics-reason={parsed.label}
        >
          <strong>Analytics view unavailable · {parsed.label}</strong>
          <p>
            The recorded analytics read model failed closed. No partial analytics data is rendered.
          </p>
        </div>
      </section>
    );
  }
  const view = buildAnalyticsView(parsed.value);
  return (
    <section
      className="sb-view-panel sb-an"
      aria-label="Analytics management view"
      data-testid="analytics-view"
    >
      <div className="sb-section-head">
        <h3>Analytics ({view.categories.length})</h3>
        <span className="sb-muted-note">Local simulation · Read-only fixture</span>
      </div>
      <AnalyticsModel view={view} />
    </section>
  );
}
