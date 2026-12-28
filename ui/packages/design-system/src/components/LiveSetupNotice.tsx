/**
 * Notice of the live view while first-run setup is unfinished. It reads once
 * per connection and on request; setup itself happens in a terminal.
 */

import { useCallback, useEffect, useState } from 'react';
import { fetchLiveSetup, type LiveSetupResult, type LiveSetupStep } from '../live-setup';

export interface LiveSetupNoticeProps {
  apiBase: string;
  fetchImpl?: typeof fetch;
}

const STEP_NAMES: Record<LiveSetupStep, string> = {
  deployment_mode: 'Deployment mode',
  owner_authentication: 'Owner authentication',
  vault: 'Vault',
  agent_profiles: 'Agent profiles',
  projects: 'Projects',
};

export function LiveSetupNotice({ apiBase, fetchImpl }: LiveSetupNoticeProps) {
  const [result, setResult] = useState<LiveSetupResult | null>(null);

  const [checkFailed, setCheckFailed] = useState(false);

  const load = useCallback(
    () =>
      fetchLiveSetup({ apiBase, fetchImpl }).then((next) => {
        // A failed check must not hide a notice as if setup were done.
        const answered =
          next.ok || next.label === 'source_unavailable' || next.label === 'payload_invalid';
        setCheckFailed(!answered);
        setResult((previous) => (answered ? next : (previous ?? next)));
      }),
    [apiBase, fetchImpl],
  );
  useEffect(() => {
    void load();
  }, [load]);

  const progress = result?.ok ? result.value : null;
  const unfinished = progress?.phase === 'partial' || progress?.phase === 'awaiting_activation';
  // Other failures (refused session, unreachable service) are reported elsewhere.
  const unreadable =
    result?.ok === false &&
    (result.label === 'source_unavailable' || result.label === 'payload_invalid');

  // The live region exists before its content, so the notice is announced.
  return (
    <div aria-live="polite">
      {unfinished || unreadable ? (
        <section
          className="sb-live-setup"
          aria-labelledby="live-setup-heading"
          data-testid="live-setup-notice"
        >
          <span className="ph ph-warning-circle" aria-hidden="true" />
          <div>
            <h2 id="live-setup-heading">
              {unreadable ? 'Setup state unavailable' : 'Setup is not finished'}
            </h2>
            {unreadable ? (
              <p>
                The setup record could not be read. Run{' '}
                <code>impkeeper doctor --db &lt;state database&gt;</code> on the service host.
              </p>
            ) : (
              <>
                <p>Tasks do not run until setup is finished.</p>
                {progress!.missingSteps.length > 0 ? (
                  <>
                    <p>Missing steps:</p>
                    <ul>
                      {progress!.missingSteps.map((step) => (
                        <li key={step}>{STEP_NAMES[step]}</li>
                      ))}
                    </ul>
                  </>
                ) : (
                  <p>All steps are recorded. Only the final review and activation are missing.</p>
                )}
                <p>
                  Finish it in a terminal on the service host with{' '}
                  <code>
                    impkeeper setup --db &lt;state database&gt; --audit-db &lt;audit database&gt;
                  </code>
                  , naming the same files this service uses. If they are <code>service.sqlite</code>{' '}
                  and <code>audit.db</code> in the default data directory, running{' '}
                  <code>impkeeper</code> alone does the same.
                </p>
              </>
            )}
            {checkFailed ? <p>The last check failed. This is the previous answer.</p> : null}
            <button type="button" className="sb-live-button" onClick={() => void load()}>
              Check again
            </button>
          </div>
        </section>
      ) : null}
    </div>
  );
}
