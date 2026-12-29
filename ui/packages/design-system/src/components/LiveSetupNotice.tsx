/**
 * First-run setup state of the live view. It reads once per connection and on
 * request, offers the wizard while setup is missing or unfinished, shows the
 * doctor report once it is activated and writes nothing by itself.
 */

import { useCallback, useEffect, useRef, useState } from 'react';
import {
  fetchLiveSetup,
  LIVE_SETUP_STEP_NAMES,
  type LiveSetupProgress,
  type LiveSetupResult,
} from '../live-setup';
import { LiveDoctorReport } from './LiveDoctorReport';
import { LiveSetupWizard } from './LiveSetupWizard';

export interface LiveSetupNoticeProps {
  apiBase: string;
  fetchImpl?: typeof fetch;
  /** Without it the view only reports and cannot run setup. */
  csrfToken?: string;
  /** The project this view is connected to. */
  project?: string;
  onFirstTask?: () => void;
}

export function LiveSetupNotice({
  apiBase,
  fetchImpl,
  csrfToken,
  project,
  onFirstTask,
}: LiveSetupNoticeProps) {
  const [result, setResult] = useState<LiveSetupResult | null>(null);

  const [checkFailed, setCheckFailed] = useState(false);

  const [open, setOpen] = useState(false);
  // While the wizard is open a failed read never replaces the progress it shows.
  const openRef = useRef(false);
  const openButtonRef = useRef<HTMLButtonElement | null>(null);
  const closedRef = useRef(false);
  const doneHeadingRef = useRef<HTMLHeadingElement | null>(null);
  const statusRef = useRef<HTMLParagraphElement | null>(null);
  useEffect(() => {
    openRef.current = open;
    if (!open && closedRef.current) {
      closedRef.current = false;
      openButtonRef.current?.focus();
    }
  }, [open]);
  // Set by this view's own activation: the project ids it set up.
  const [activated, setActivated] = useState<string[] | null>(null);
  const [auditMissed, setAuditMissed] = useState(false);

  const load = useCallback(
    () =>
      fetchLiveSetup({ apiBase, fetchImpl }).then((next) => {
        // A failed check must not hide a notice as if setup were done.
        const keep = openRef.current;
        const answered =
          next.ok ||
          (!keep && (next.label === 'source_unavailable' || next.label === 'payload_invalid'));
        setCheckFailed(!answered);
        setResult((previous) => (answered ? next : (previous ?? next)));
        return next;
      }),
    [apiBase, fetchImpl],
  );
  useEffect(() => {
    void load();
  }, [load]);

  const progress = result?.ok ? result.value : null;
  const unfinished = progress?.phase === 'partial' || progress?.phase === 'awaiting_activation';
  const offered = progress?.phase === 'not_started' && csrfToken !== undefined;
  // Other failures (refused session, unreachable service) are reported elsewhere.
  const unreadable =
    result?.ok === false &&
    (result.label === 'source_unavailable' || result.label === 'payload_invalid');
  const onProgress = (value: LiveSetupProgress) => {
    setCheckFailed(false);
    setResult({ ok: true, value });
  };
  // The wizard goes away with the control that had the focus.
  const finished = progress?.phase === 'activated';
  useEffect(() => {
    if (activated !== null) {
      doneHeadingRef.current?.focus();
    } else if (finished && openRef.current) {
      statusRef.current?.focus();
    }
  }, [activated, finished]);

  // The live region exists before its content, so the notice is announced.
  // The report stays outside the live region: only its summary is announced.
  return (
    <div>
      <div aria-live="polite">
        {activated !== null ? (
          <section
            className="sb-live-setup"
            aria-labelledby="live-setup-heading"
            data-testid="live-setup-done"
          >
            <span className="ph ph-check-circle" aria-hidden="true" />
            <div>
              <h2 id="live-setup-heading" ref={doneHeadingRef} tabIndex={-1}>
                Setup is activated
              </h2>
              {auditMissed ? <p>The audit log missed the activation.</p> : null}
              {project !== undefined && activated.includes(project) && onFirstTask ? (
                <button type="button" className="sb-live-button" onClick={onFirstTask}>
                  Submit a first task (optional)
                </button>
              ) : (
                <p>
                  A first task is optional. Connect to one of these projects to submit it:{' '}
                  {activated.join(', ')}.
                </p>
              )}{' '}
              <button type="button" className="sb-live-button" onClick={() => setActivated(null)}>
                Dismiss
              </button>
            </div>
          </section>
        ) : unfinished || offered || unreadable ? (
          <section
            className="sb-live-setup"
            aria-labelledby="live-setup-heading"
            data-testid="live-setup-notice"
          >
            <span className="ph ph-warning-circle" aria-hidden="true" />
            <div>
              <h2 id="live-setup-heading">
                {unreadable
                  ? 'Setup state unavailable'
                  : offered
                    ? 'First-run setup has not run'
                    : 'Setup is not finished'}
              </h2>
              {unreadable ? (
                <p>
                  The setup record could not be read. Run{' '}
                  <code>impkeeper doctor --db &lt;state database&gt;</code> on the service host.
                </p>
              ) : (
                <>
                  <p>
                    {offered
                      ? 'Once the first step is written, tasks and new projects wait until setup is activated.'
                      : 'Tasks do not run until setup is finished.'}
                  </p>
                  {progress!.missingSteps.length > 0 ? (
                    <>
                      <p>Missing steps:</p>
                      <ul>
                        {progress!.missingSteps.map((step) => (
                          <li key={step}>{LIVE_SETUP_STEP_NAMES[step]}</li>
                        ))}
                      </ul>
                    </>
                  ) : (
                    <p>All steps are recorded. Only the final review and activation are missing.</p>
                  )}
                  <p>
                    {csrfToken === undefined ? 'Finish it' : 'You can also run it'} in a terminal on
                    the service host with{' '}
                    <code>
                      impkeeper setup --db &lt;state database&gt; --audit-db &lt;audit database&gt;
                    </code>
                    , naming the same files this service uses. If they are{' '}
                    <code>service.sqlite</code> and <code>audit.db</code> in the default data
                    directory, running <code>impkeeper</code> alone does the same.
                  </p>
                </>
              )}
              {checkFailed ? <p>The last check failed. This is the previous answer.</p> : null}
              <button type="button" className="sb-live-button" onClick={() => void load()}>
                Check again
              </button>{' '}
              {csrfToken !== undefined && progress !== null && !open ? (
                <button
                  type="button"
                  className="sb-live-primary"
                  ref={openButtonRef}
                  onClick={() => setOpen(true)}
                >
                  {offered ? 'Set up this installation' : 'Resume setup'}
                </button>
              ) : null}
              {csrfToken !== undefined && progress !== null && open ? (
                <LiveSetupWizard
                  apiBase={apiBase}
                  csrfToken={csrfToken}
                  progress={progress}
                  stale={checkFailed}
                  onClose={() => {
                    closedRef.current = true;
                    setOpen(false);
                  }}
                  reload={load}
                  onProgress={onProgress}
                  onActivated={(projects, missed) => {
                    setAuditMissed(missed);
                    setActivated(projects);
                  }}
                  fetchImpl={fetchImpl}
                />
              ) : null}
            </div>
          </section>
        ) : progress?.phase === 'activated' ? (
          <p className="sb-live-hint" data-testid="live-setup-status" ref={statusRef} tabIndex={-1}>
            Setup is activated.
          </p>
        ) : null}
      </div>
      {activated !== null || finished ? (
        <LiveDoctorReport apiBase={apiBase} fetchImpl={fetchImpl} />
      ) : null}
    </div>
  );
}
