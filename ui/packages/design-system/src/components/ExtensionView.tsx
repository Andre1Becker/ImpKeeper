import {
  buildExtensionView,
  parseExtensionReadModel,
  type ExtensionRow,
  type ExtensionView as ExtensionViewModel,
} from '../extensions';

function EffectiveTrust({ row, testId }: { row: ExtensionRow; testId: string }) {
  const classId =
    row.provenance?.effectiveTrustClass ?? (row.revocationMatched ? 'quarantined' : null);
  const label =
    row.provenance?.effectiveTrustClassLabel ?? (row.revocationMatched ? 'Quarantined' : null);
  const icon =
    row.provenance?.effectiveTrustClassIcon ?? (row.revocationMatched ? 'ph-prohibit' : null);
  if (classId === null || label === null || icon === null) {
    return null;
  }
  const forced = row.provenance?.effectiveTrustForced ?? row.revocationMatched;
  return (
    <p
      className="sb-ext-provenance-line"
      data-testid={testId}
      data-effective-trust={classId}
      data-trust-forced={forced ? 'true' : 'false'}
    >
      Effective trust:{' '}
      <span className="sb-ext-pill" data-trust-class={classId}>
        <span className={`ph ${icon}`} aria-hidden="true" />
        {label}
      </span>
      {forced ? <span className="sb-muted-note"> · forced by revocation</span> : null}
    </p>
  );
}

function ExtensionModel({ view }: { view: ExtensionViewModel }) {
  return (
    <>
      <section
        className="sb-ext-section"
        aria-label="Installed extensions"
        data-testid="extension-list-section"
      >
        <h4>Installed extensions ({view.extensionCount})</h4>
        {view.extensions.length === 0 ? (
          <p className="sb-empty" data-testid="extensions-empty">
            No extensions installed in this project.
          </p>
        ) : (
          <ul className="sb-extension-list" data-testid="extension-list">
            {view.extensions.map((row) => (
              <li
                key={`${row.id}@${row.version}`}
                className="sb-extension"
                data-testid={`extension-row-${row.id}-${row.version}`}
                data-extension-id={row.id}
                data-extension-version={row.version}
              >
                <span className="sb-extension-head">
                  <span className="sb-task-title">{row.name}</span>
                  <span
                    className="sb-ext-pill"
                    data-install-state={row.installState}
                    data-testid={`extension-install-state-${row.id}-${row.version}`}
                  >
                    <span className={`ph ${row.installStateIcon}`} aria-hidden="true" />
                    {row.installStateLabel}
                  </span>
                </span>
                <span className="sb-muted-note sb-ext-meta">
                  Id: <code>{row.id}</code> · Version: <code>{row.version}</code> · Type:{' '}
                  {row.typeLabel}
                </span>
                <span className="sb-muted-note sb-ext-meta">
                  Origin: {row.originLabel} · Install scope: {row.installScopeLabel}
                </span>
                <span className="sb-muted-note sb-ext-meta">{row.description}</span>

                <span
                  className="sb-ext-status"
                  data-testid={`extension-activation-${row.id}-${row.version}`}
                  data-activation-summary={row.activationSummary}
                >
                  <span className={`ph ${row.activationSummaryIcon}`} aria-hidden="true" />
                  <span>Activation: {row.activationSummaryLabel}</span>
                </span>
                {row.activations.length === 0 ? (
                  <span
                    className="sb-empty"
                    data-testid={`extension-activations-empty-${row.id}-${row.version}`}
                  >
                    No recorded activation scopes.
                  </span>
                ) : (
                  <ul
                    className="sb-ext-activations"
                    data-testid={`extension-activations-${row.id}-${row.version}`}
                  >
                    {row.activations.map((activation) => (
                      <li
                        key={`${activation.scopeKind}:${activation.scopeId}`}
                        className="sb-ext-activation"
                        data-testid={`extension-scope-${row.id}-${row.version}-${activation.scopeKind}-${activation.scopeId}`}
                      >
                        <span className="sb-ext-scope">
                          {activation.scopeKindLabel} · <code>{activation.scopeId}</code>
                        </span>
                        <span className="sb-ext-pill" data-state={activation.state}>
                          <span className={`ph ${activation.stateIcon}`} aria-hidden="true" />
                          {activation.stateLabel}
                        </span>
                      </li>
                    ))}
                  </ul>
                )}

                <span
                  className="sb-ext-review"
                  data-testid={`extension-review-${row.id}-${row.version}`}
                >
                  <span className="sb-muted-note">Permission review:</span>
                  <span className="sb-ext-pill" data-review={row.permissionReview}>
                    <span className={`ph ${row.permissionReviewIcon}`} aria-hidden="true" />
                    {row.permissionReviewLabel}
                  </span>
                </span>
                {row.permissions.length === 0 ? (
                  <span
                    className="sb-empty"
                    data-testid={`extension-permission-summary-${row.id}-${row.version}`}
                  >
                    No permission requests recorded.
                  </span>
                ) : (
                  <>
                    <span
                      className="sb-muted-note sb-ext-meta"
                      data-testid={`extension-permission-summary-${row.id}-${row.version}`}
                    >
                      Permissions ({row.permissionCount}):{' '}
                      {row.permissionKindCounts
                        .map((entry) => `${entry.kindLabel} × ${entry.count}`)
                        .join(', ')}
                    </span>
                    <ul
                      className="sb-ext-permissions"
                      data-testid={`extension-permissions-${row.id}-${row.version}`}
                    >
                      {row.permissions.map((permission) => (
                        <li
                          key={`${permission.kind}:${permission.target}`}
                          className="sb-ext-permission"
                        >
                          <span className="sb-ext-permission-kind">{permission.kindLabel}</span>:{' '}
                          <code>{permission.target}</code>
                        </li>
                      ))}
                    </ul>
                  </>
                )}

                {row.provenance === null ? (
                  <span
                    className="sb-empty"
                    data-testid={`extension-provenance-empty-${row.id}-${row.version}`}
                  >
                    No recorded provenance.
                  </span>
                ) : (
                  <div
                    className="sb-ext-provenance"
                    data-testid={`extension-provenance-${row.id}-${row.version}`}
                  >
                    <span className="sb-ext-provenance-line">
                      Trust class:{' '}
                      <span className="sb-ext-pill" data-trust-class={row.provenance.trustClass}>
                        <span
                          className={`ph ${row.provenance.trustClassIcon}`}
                          aria-hidden="true"
                        />
                        {row.provenance.trustClassLabel}
                      </span>
                    </span>
                    <EffectiveTrust
                      row={row}
                      testId={`extension-effective-trust-${row.id}-${row.version}`}
                    />
                    <span className="sb-muted-note sb-ext-meta">
                      Source: {row.provenance.sourceKindLabel} · Publisher:{' '}
                      {row.provenance.publisher ?? 'Not recorded'}
                    </span>
                    <span className="sb-muted-note sb-ext-meta">
                      Signers:{' '}
                      {row.provenance.signers.length > 0
                        ? row.provenance.signers.join(', ')
                        : 'Not recorded'}
                    </span>
                    <span className="sb-muted-note sb-ext-meta">
                      License: {row.provenance.license} · Integrity digest:{' '}
                      {row.provenance.integrityDigestPresent ? 'Recorded' : 'Not recorded'} · Local
                      edited: {row.provenance.localEdited ? 'Yes' : 'No'}
                    </span>
                  </div>
                )}
                {row.provenance === null && row.revocationMatched ? (
                  <EffectiveTrust
                    row={row}
                    testId={`extension-effective-trust-${row.id}-${row.version}`}
                  />
                ) : null}

                {row.compatibilityLabels.length === 0 ? (
                  <span
                    className="sb-empty"
                    data-testid={`extension-compatibility-empty-${row.id}-${row.version}`}
                  >
                    No recorded compatibility labels.
                  </span>
                ) : (
                  <div className="sb-ext-compatibility-row">
                    <span className="sb-muted-note">Compatibility:</span>
                    <div
                      className="sb-ext-compatibility"
                      data-testid={`extension-compatibility-${row.id}-${row.version}`}
                    >
                      {row.compatibilityLabels.map((entry) => (
                        <span key={entry.id} className="sb-ext-pill" data-compatibility={entry.id}>
                          <span className={`ph ${entry.icon}`} aria-hidden="true" />
                          {entry.label}
                        </span>
                      ))}
                    </div>
                  </div>
                )}

                {row.advisories.length === 0 ? (
                  <span
                    className="sb-empty"
                    data-testid={`extension-advisories-empty-${row.id}-${row.version}`}
                  >
                    No matching advisories.
                  </span>
                ) : (
                  <div
                    className="sb-ext-matching-advisories"
                    data-testid={`extension-advisories-${row.id}-${row.version}`}
                  >
                    {row.advisories.map((advisory) => (
                      <span
                        key={advisory.id}
                        className="sb-ext-advisory-line"
                        data-testid={`extension-advisory-match-${row.id}-${row.version}-${advisory.id}`}
                      >
                        <span className="sb-ext-pill" data-advisory-kind={advisory.kind}>
                          <span className={`ph ${advisory.kindIcon}`} aria-hidden="true" />
                          {advisory.kindLabel}
                        </span>
                        <span className="sb-ext-pill" data-severity={advisory.severity}>
                          <span className={`ph ${advisory.severityIcon}`} aria-hidden="true" />
                          {advisory.severityLabel}
                        </span>
                        <span className="sb-muted-note sb-ext-meta">
                          {advisory.reason} · Issued by {advisory.issuer}
                        </span>
                      </span>
                    ))}
                  </div>
                )}
              </li>
            ))}
          </ul>
        )}
      </section>

      <section
        className="sb-ext-section"
        aria-label="Advisories and revocations"
        data-testid="extension-advisory-section"
      >
        <h4>Advisories and revocations ({view.advisoryCount})</h4>
        {view.advisories.length === 0 ? (
          <p className="sb-empty" data-testid="extension-advisories-empty">
            No recorded advisories.
          </p>
        ) : (
          <ul className="sb-ext-advisory-list" data-testid="extension-advisory-list">
            {view.advisories.map((advisory) => (
              <li
                key={advisory.id}
                className="sb-ext-advisory"
                data-testid={`extension-advisory-${advisory.id}`}
              >
                <span className="sb-ext-advisory-head">
                  <span className="sb-task-title">{advisory.id}</span>
                  <span className="sb-ext-pill" data-advisory-kind={advisory.kind}>
                    <span className={`ph ${advisory.kindIcon}`} aria-hidden="true" />
                    {advisory.kindLabel}
                  </span>
                  <span className="sb-ext-pill" data-severity={advisory.severity}>
                    <span className={`ph ${advisory.severityIcon}`} aria-hidden="true" />
                    {advisory.severityLabel}
                  </span>
                </span>
                <span className="sb-muted-note sb-ext-meta">
                  Target: <code>{advisory.target}</code>
                </span>
                <span className="sb-muted-note sb-ext-meta">
                  Reason: {advisory.reason} · Issuer: {advisory.issuer}
                </span>
              </li>
            ))}
          </ul>
        )}
      </section>

      <p className="sb-readonly-note" data-testid="extension-readonly-note">
        Read-only extension view · no install, activate, deactivate, revoke, edit, delete or load
        control · extension management actions and live product API routes are carried forward ·
        Local simulation
      </p>
    </>
  );
}

/**
 * Project-scoped read-only extension registry and provenance management view.
 * A malformed read model fails closed with the fixed reason label and renders
 * no partial extension, provenance or advisory data.
 */
export function ExtensionView({ model }: { model: unknown }) {
  if (model === null || model === undefined) {
    return (
      <section
        className="sb-view-panel sb-ext"
        aria-label="Extension management view"
        data-testid="extension-view"
      >
        <p className="sb-empty" data-testid="extension-empty">
          No extension read model in this fixture.
        </p>
      </section>
    );
  }
  const parsed = parseExtensionReadModel(model);
  if (!parsed.ok) {
    return (
      <section
        className="sb-view-panel sb-ext"
        aria-label="Extension management view"
        data-testid="extension-view"
      >
        <div
          className="sb-card sb-card--resync"
          role="alert"
          data-testid="extension-unavailable"
          data-extension-reason={parsed.label}
        >
          <strong>Extension view unavailable · {parsed.label}</strong>
          <p>
            The recorded extension read model failed closed. No partial extension data is rendered.
          </p>
        </div>
      </section>
    );
  }
  const view = buildExtensionView(parsed.value);
  return (
    <section
      className="sb-view-panel sb-ext"
      aria-label="Extension management view"
      data-testid="extension-view"
    >
      <div className="sb-section-head">
        <h3>Extensions ({view.extensionCount})</h3>
        <span className="sb-muted-note">Read-only fixture</span>
      </div>
      <ExtensionModel view={view} />
    </section>
  );
}
