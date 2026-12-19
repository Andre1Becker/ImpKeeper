import { formatRecordedUtc } from '../views';
import {
  buildKnowledgeView,
  parseKnowledgeReadModel,
  type KnowledgeView as KnowledgeViewModel,
} from '../knowledge';

const FRESHNESS_ICONS: Record<string, string> = {
  fresh: 'ph-check-circle',
  stale: 'ph-clock',
  index_missing: 'ph-folder-dashed',
};

function KnowledgeModel({ view }: { view: KnowledgeViewModel }) {
  return (
    <>
      <section className="sb-kn-section" aria-label="Index status" data-testid="knowledge-index">
        <h4>Index status</h4>
        <p
          className="sb-kn-status"
          data-testid="knowledge-freshness"
          data-freshness={view.freshnessStatus}
        >
          <span
            className={`ph ${FRESHNESS_ICONS[view.freshnessStatus] ?? 'ph-question'}`}
            aria-hidden="true"
          />
          <span>{view.freshnessLabel}</span>
        </p>
        <p className="sb-muted-note" data-testid="knowledge-checked">
          Checked at {formatRecordedUtc(view.checkedAt)} UTC
        </p>
        <p className="sb-muted-note" data-testid="knowledge-active-scope">
          Active scope: {view.activeScopeText}
        </p>
        {view.scopeRows.length === 0 ? (
          <p className="sb-empty" data-testid="knowledge-scopes-empty">
            No indexed scopes.
          </p>
        ) : (
          <ul className="sb-kn-scope-list" data-testid="knowledge-scopes">
            {view.scopeRows.map((scope, index) => (
              <li
                key={`${scope.branch}-${scope.worktree}-${index}`}
                data-testid={`knowledge-scope-${index}`}
              >
                <code>{scope.branch}</code> · <code>{scope.worktree}</code> · revision{' '}
                <code>{scope.revision}</code> · {scope.countsText}
              </li>
            ))}
          </ul>
        )}
      </section>

      <div data-testid="knowledge-layers">
        {view.layers.map((group) => (
          <section
            key={group.layer}
            className="sb-kn-layer"
            aria-label={`${group.label} entries`}
            data-testid={`knowledge-layer-${group.layer}`}
          >
            <h4>
              {group.label} ({group.entries.length})
            </h4>
            {group.entries.length === 0 ? (
              <p className="sb-empty">No entries.</p>
            ) : (
              <ul className="sb-kn-entry-list">
                {group.entries.map((row) => (
                  <li
                    key={row.id}
                    className="sb-kn-entry"
                    data-testid={`knowledge-entry-${row.id}`}
                  >
                    <span className="sb-kn-entry-head">
                      <span className="sb-task-title">{row.title}</span>
                      {row.quarantined ? (
                        <span className="sb-kn-pill sb-kn-quarantine" data-quarantined="true">
                          <span className="ph ph-prohibit" aria-hidden="true" />
                          Quarantined · not retrievable
                        </span>
                      ) : null}
                    </span>
                    <span className="sb-muted-note sb-kn-meta">
                      Kind: {row.kindLabel} · Origin: {row.originLabel} · Verification:{' '}
                      {row.verificationLabel} · Confidence {row.confidencePercent}% · Revision{' '}
                      {row.revision} · {row.sourceCount}{' '}
                      {row.sourceCount === 1 ? 'source' : 'sources'}
                    </span>
                    <span className="sb-muted-note sb-kn-meta">
                      Sensitivity: {row.sensitivityLabel} · Retention: {row.retentionLabel}
                    </span>
                    {row.flags.length > 0 ? (
                      <span className="sb-kn-flags" data-testid={`knowledge-entry-flags-${row.id}`}>
                        {row.flags.map((flag) => (
                          <span key={flag.flag} className="sb-kn-pill" data-flag={flag.flag}>
                            <span className={`ph ${flag.icon}`} aria-hidden="true" />
                            {flag.label}
                          </span>
                        ))}
                      </span>
                    ) : null}
                    <span
                      className="sb-muted-note sb-kn-meta"
                      data-testid={`knowledge-deletion-${row.id}`}
                    >
                      {row.deletionText}
                    </span>
                  </li>
                ))}
              </ul>
            )}
          </section>
        ))}
      </div>

      <section
        className="sb-kn-section"
        aria-label="Pending preference approvals"
        data-testid="knowledge-preferences"
      >
        <h4>Pending preference approvals ({view.pendingPreferences.length})</h4>
        {view.pendingPreferences.length === 0 ? (
          <p className="sb-empty">No pending preference approvals.</p>
        ) : (
          <ul className="sb-kn-pref-list" data-testid="knowledge-preference-list">
            {view.pendingPreferences.map((preference) => (
              <li key={preference.id} data-testid={`knowledge-preference-${preference.id}`}>
                <strong>{preference.text}</strong>
                <span className="sb-muted-note sb-kn-meta">
                  Origin: {preference.originLabel} · Repetitions {preference.repetitions}
                </span>
                <ul className="sb-kn-choices" data-testid={`knowledge-choices-${preference.id}`}>
                  {preference.choices.map((choice) => (
                    <li
                      key={choice.action}
                      data-action={choice.action}
                      data-default={choice.isDefault}
                    >
                      <span className="ph ph-circle" aria-hidden="true" />
                      {choice.label}
                      {choice.isDefault ? ' (default)' : ''}
                    </li>
                  ))}
                </ul>
                <p className="sb-muted-note">
                  Reading a preference request never approves it. Global promotion requires an
                  explicit approval token.
                </p>
              </li>
            ))}
          </ul>
        )}
      </section>

      <section className="sb-kn-section" aria-label="Exclusions" data-testid="knowledge-exclusions">
        <h4>Exclusions ({view.exclusionCount})</h4>
        {view.exclusions.length === 0 ? (
          <p className="sb-empty">No recorded exclusions.</p>
        ) : (
          <ul className="sb-kn-exclusion-list" data-testid="knowledge-exclusion-list">
            {view.exclusions.map((exclusion) => (
              <li key={exclusion.path}>
                <code>{exclusion.path}</code> · Reason: {exclusion.reasonLabel}
              </li>
            ))}
          </ul>
        )}
      </section>

      <p className="sb-readonly-note" data-testid="knowledge-readonly-note">
        Read-only knowledge view · no delete, approve, ignore, save or promote control · Local
        simulation
      </p>
    </>
  );
}

/**
 * Project-scoped read-only Knowledge management view. A malformed read model
 * fails closed with the fixed reason label and renders no partial data.
 */
export function KnowledgeView({ model }: { model: unknown }) {
  if (model === null || model === undefined) {
    return (
      <section
        className="sb-view-panel sb-knowledge"
        aria-label="Knowledge management view"
        data-testid="knowledge-view"
      >
        <p className="sb-empty" data-testid="knowledge-empty">
          No knowledge read model in this fixture.
        </p>
      </section>
    );
  }
  const parsed = parseKnowledgeReadModel(model);
  if (!parsed.ok) {
    return (
      <section
        className="sb-view-panel sb-knowledge"
        aria-label="Knowledge management view"
        data-testid="knowledge-view"
      >
        <div
          className="sb-card sb-card--resync"
          role="alert"
          data-testid="knowledge-unavailable"
          data-knowledge-reason={parsed.label}
        >
          <strong>Knowledge view unavailable · {parsed.label}</strong>
          <p>
            The recorded knowledge read model failed closed. No partial knowledge data is rendered.
          </p>
        </div>
      </section>
    );
  }
  const view = buildKnowledgeView(parsed.value);
  return (
    <section
      className="sb-view-panel sb-knowledge"
      aria-label="Knowledge management view"
      data-testid="knowledge-view"
    >
      <div className="sb-section-head">
        <h3>Knowledge ({view.entryCount})</h3>
        <span className="sb-muted-note">Read-only fixture</span>
      </div>
      <KnowledgeModel view={view} />
    </section>
  );
}
