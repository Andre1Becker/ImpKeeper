/**
 * Shared WP12 model display: the compact plan-quota usage chip for a
 * subscription route, the fixture price display for an API-key route, the
 * fixture composer model selector, the task/session header surface and the
 * read-only inspector detail.
 *
 * A subscription route never renders a price field. A malformed model-display
 * or quota-usage payload fails closed with one visible alert card and renders
 * no partial chip, price or window data. Nothing here makes a network or model
 * call or changes task state, approvals, configuration or authority.
 */

import { type ReactNode } from 'react';
import {
  MODEL_DISPLAY_ROUTE_CLASS_LABELS,
  QUOTA_USAGE_IMPRECISE_NOTE,
  QUOTA_USAGE_TONE_ICONS,
  QUOTA_USAGE_UNKNOWN_TEXT,
  parseModelDisplay,
  quotaSnapshotsForAccount,
  quotaUsageSummary,
  type ModelDisplayAccount,
  type ModelDisplayFixture,
  type QuotaUsageSummary,
} from '../quota-usage';

export interface QuotaUsageChipProps {
  summary: QuotaUsageSummary;
  testId?: string;
}

/** Compact usage chip: icon plus text, with the imprecise note on hover. */
export function QuotaUsageChip({ summary, testId = 'quota-usage-chip' }: QuotaUsageChipProps) {
  const tone = summary.highestTone;
  const icon =
    summary.state === 'usage'
      ? tone === null
        ? 'ph-gauge'
        : QUOTA_USAGE_TONE_ICONS[tone]
      : summary.state === 'stale'
        ? 'ph-clock'
        : summary.state === 'expired'
          ? 'ph-arrow-counter-clockwise'
          : 'ph-question';
  return (
    <span
      className="sb-quota-chip"
      role="img"
      aria-label={summary.accessibleLabel}
      title={QUOTA_USAGE_IMPRECISE_NOTE}
      data-testid={testId}
      data-quota-state={summary.state}
      data-quota-tone={summary.state === 'usage' && tone !== null ? tone : 'neutral'}
    >
      <span className={`ph ${icon} sb-quota-chip-icon`} aria-hidden="true" />
      <span className="sb-quota-text">{summary.compactText}</span>
    </span>
  );
}

function ModelPrice({ priceLabel, testId }: { priceLabel: string; testId: string }) {
  return (
    <span className="sb-model-price" data-testid={testId}>
      <span className="ph ph-currency-dollar" aria-hidden="true" />
      <span>{priceLabel}</span>
    </span>
  );
}

function ModelIdentity({ account }: { account: ModelDisplayAccount }) {
  return (
    <span className="sb-model-identity">
      <span className="ph ph-cpu sb-model-icon" aria-hidden="true" />
      <span className="sb-model-provider">{account.provider}</span>
      <code className="sb-model-name">{account.model}</code>
      <span className="sb-model-account">{account.label}</span>
      <span className="sb-model-route-class">
        {MODEL_DISPLAY_ROUTE_CLASS_LABELS[account.routeClass]}
      </span>
    </span>
  );
}

function ModelDisplayError({ label }: { label: string }) {
  return (
    <div
      className="sb-card sb-card--resync sb-model-error"
      role="alert"
      data-testid="model-display-error"
      data-model-error={label}
    >
      <strong>Model display unavailable · {label}</strong>
      <p>
        The recorded model-display or quota-usage payload failed closed. No partial quota or price
        data is rendered.
      </p>
    </div>
  );
}

interface ResolvedModelDisplay {
  display: ModelDisplayFixture;
  account: ModelDisplayAccount;
  summary: QuotaUsageSummary | null;
}

function resolveModelDisplay(
  modelDisplay: unknown,
  activeAccountId: string | null | undefined,
): { ok: true; value: ResolvedModelDisplay } | { ok: false; label: string } {
  const parsed = parseModelDisplay(modelDisplay);
  if (!parsed.ok) {
    return parsed;
  }
  const display = parsed.value;
  const account =
    display.accounts.find((candidate) => candidate.id === activeAccountId) ??
    display.accounts.find((candidate) => candidate.id === display.activeAccountId) ??
    display.accounts[0]!;
  if (account.routeClass === 'api_key') {
    return { ok: true, value: { display, account, summary: null } };
  }
  const snapshots = display.quotaUsage
    ? quotaSnapshotsForAccount(display.quotaUsage.snapshots, account.id)
    : [];
  const summary = quotaUsageSummary(snapshots, display.referenceUnixSeconds);
  if (!summary.ok) {
    return summary;
  }
  return { ok: true, value: { display, account, summary: summary.value } };
}

export interface ModelDisplayProps {
  modelDisplay: unknown;
  activeAccountId?: string | null;
  onSelectAccount?: (accountId: string) => void;
  placement: 'header' | 'composer';
}

/**
 * Task/session header surface or fixture composer model selector. The
 * subscription route shows the compact quota chip and no price; the API-key
 * route shows its price and no quota chip.
 */
export function ModelDisplay({
  modelDisplay,
  activeAccountId = null,
  onSelectAccount,
  placement,
}: ModelDisplayProps) {
  if (modelDisplay === null || modelDisplay === undefined) {
    if (placement === 'header') {
      return null;
    }
    return (
      <section
        className="sb-card sb-composer-model"
        aria-label="Composer model selector"
        data-testid="composer-model-selector"
      >
        <p className="sb-empty" data-testid="composer-model-empty">
          No model display in this fixture.
        </p>
      </section>
    );
  }
  const resolved = resolveModelDisplay(modelDisplay, activeAccountId);
  if (!resolved.ok) {
    return (
      <div
        className={placement === 'header' ? 'sb-session-model' : 'sb-composer-model-wrap'}
        data-testid={placement === 'header' ? 'session-model-header' : 'composer-model-selector'}
      >
        <ModelDisplayError label={resolved.label} />
      </div>
    );
  }
  const { display, account, summary } = resolved.value;
  if (placement === 'header') {
    return (
      <div
        className="sb-session-model"
        data-testid="session-model-header"
        aria-label="Session model"
      >
        <ModelIdentity account={account} />
        {summary !== null ? (
          <QuotaUsageChip summary={summary} testId="session-quota-chip" />
        ) : (
          <ModelPrice priceLabel={account.priceLabel ?? ''} testId="session-model-price" />
        )}
      </div>
    );
  }
  return (
    <section
      className="sb-card sb-composer-model"
      aria-label="Composer model selector"
      data-testid="composer-model-selector"
    >
      <div className="sb-section-head">
        <h3>Composer model</h3>
        <span className="sb-muted-note">Local simulation · no model call</span>
      </div>
      <label className="sb-field-label" htmlFor="composer-model-select">
        Model and account
      </label>
      <select
        id="composer-model-select"
        className="sb-model-select"
        data-testid="composer-model-select"
        value={account.id}
        disabled={display.accounts.length < 2}
        onChange={(event) => onSelectAccount?.(event.target.value)}
      >
        {display.accounts.map((candidate) => (
          <option key={candidate.id} value={candidate.id}>
            {`${candidate.provider} ${candidate.model} · ${candidate.label} (${MODEL_DISPLAY_ROUTE_CLASS_LABELS[candidate.routeClass]})`}
          </option>
        ))}
      </select>
      <div className="sb-composer-model-row">
        <ModelIdentity account={account} />
        {summary !== null ? (
          <QuotaUsageChip summary={summary} testId="composer-quota-chip" />
        ) : (
          <ModelPrice priceLabel={account.priceLabel ?? ''} testId="composer-model-price" />
        )}
      </div>
      <p className="sb-muted-note">
        Fixture model route display only; no model call, request or authority change.
      </p>
    </section>
  );
}

export interface ModelQuotaDetailSectionProps {
  modelDisplay: unknown;
  activeAccountId?: string | null;
}

/** Read-only inspector detail: source, recorded time, reset and per-window rows. */
export function ModelQuotaDetailSection({
  modelDisplay,
  activeAccountId = null,
}: ModelQuotaDetailSectionProps) {
  let content: ReactNode;
  let heading = 'Model quota usage';
  if (modelDisplay === null || modelDisplay === undefined) {
    content = (
      <p className="sb-empty" data-testid="model-quota-empty">
        No model display in this fixture.
      </p>
    );
  } else {
    const resolved = resolveModelDisplay(modelDisplay, activeAccountId);
    if (!resolved.ok) {
      content = <ModelDisplayError label={resolved.label} />;
    } else {
      const { display, account, summary } = resolved.value;
      if (account.routeClass === 'api_key') {
        heading = 'Model route and price';
      }
      content = (
        <>
          <dl className="sb-quota-facts" data-testid="model-quota-facts">
            <div>
              <dt>Model</dt>
              <dd>
                <code>{account.model}</code> · {account.provider}
              </dd>
            </div>
            <div>
              <dt>Account</dt>
              <dd>{account.label}</dd>
            </div>
            <div>
              <dt>Route</dt>
              <dd>{MODEL_DISPLAY_ROUTE_CLASS_LABELS[account.routeClass]}</dd>
            </div>
          </dl>
          {account.routeClass === 'api_key' ? (
            <>
              <p className="sb-model-price-line" data-testid="model-detail-price">
                Price: {account.priceLabel}
              </p>
              <p className="sb-muted-note">
                API key route · price shown instead of plan quota usage.
              </p>
            </>
          ) : summary !== null ? (
            <>
              <div className="sb-quota-detail-chip">
                <QuotaUsageChip summary={summary} testId="detail-quota-chip" />
              </div>
              <p className="sb-muted-note" data-testid="quota-imprecise-note">
                {summary.impreciseNote}
              </p>
              {summary.windows.length === 0 ? (
                <p className="sb-empty" data-testid="quota-windows-empty">
                  No plan quota windows recorded.
                </p>
              ) : (
                <ul className="sb-quota-window-list" data-testid="quota-window-list">
                  {summary.windows.map((window) => (
                    <li
                      key={`${window.snapshot.scope_ref}-${window.snapshot.window}-${window.snapshot.window_label ?? 'none'}`}
                      className={`sb-quota-window sb-quota-window--${window.status}`}
                      data-testid={`quota-window-${window.snapshot.window}`}
                      data-quota-status={window.status}
                      data-quota-tone={window.tone ?? 'neutral'}
                    >
                      <div className="sb-quota-window-head">
                        <strong className="sb-quota-window-value">
                          {window.status === 'unknown'
                            ? QUOTA_USAGE_UNKNOWN_TEXT
                            : window.percentText !== null
                              ? `${window.percentText}% ${window.windowText} used`
                              : window.windowText}
                        </strong>
                        <span className="sb-quota-window-status">{window.statusLabel}</span>
                      </div>
                      <dl className="sb-quota-facts">
                        <div>
                          <dt>Window</dt>
                          <dd>{window.windowText}</dd>
                        </div>
                        <div>
                          <dt>Source</dt>
                          <dd>
                            {window.sourceLabel} · {window.sourceDescription}
                          </dd>
                        </div>
                        <div>
                          <dt>Recorded</dt>
                          <dd>{window.recordedAtText}</dd>
                        </div>
                        <div>
                          <dt>Reset</dt>
                          <dd>
                            {window.resetAtText === null
                              ? 'No reset recorded'
                              : window.resetState === 'passed'
                                ? `Reset passed ${window.resetAtText}`
                                : `Reset at ${window.resetAtText}`}
                          </dd>
                        </div>
                        <div>
                          <dt>Stage</dt>
                          <dd>{window.toneLabel ?? 'Unknown'}</dd>
                        </div>
                      </dl>
                    </li>
                  ))}
                </ul>
              )}
            </>
          ) : null}
          {display.quotaUsage?.truncated ? (
            <p className="sb-muted-note" data-testid="quota-truncated-note">
              The recorded quota-usage listing was truncated at{' '}
              {display.quotaUsage.snapshots.length} snapshots; only the returned snapshots are
              shown.
            </p>
          ) : null}
        </>
      );
    }
  }
  return (
    <section className="sb-inspector-section" aria-label={heading} data-testid="model-quota-detail">
      <h3>{heading}</h3>
      {content}
    </section>
  );
}
