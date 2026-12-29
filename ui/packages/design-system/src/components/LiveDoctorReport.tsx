/**
 * Doctor report of an activated install. It reads once per mount, on
 * `Retry doctor report` and on `Read doctor report again`; it never writes.
 */

import { useCallback, useEffect, useRef, useState } from 'react';
import { fetchLiveDoctor, type LiveDoctorResult, type LiveDoctorSeverity } from '../live-doctor';

/** A read during a service write can fail these although the database is intact. */
const DATABASE_CHECKS = [
  'doctor.schema_migrations',
  'doctor.sqlite_integrity',
  'doctor.audit_chain',
];

const STATES: Record<LiveDoctorSeverity, string> = {
  ok: 'OK',
  info: 'Info',
  warn: 'Warning',
  fail: 'Failed',
};

export function LiveDoctorReport({
  apiBase,
  fetchImpl,
}: {
  apiBase: string;
  fetchImpl?: typeof fetch;
}) {
  const [result, setResult] = useState<LiveDoctorResult | null>(null);
  const headingRef = useRef<HTMLHeadingElement | null>(null);
  const load = useCallback(
    () => fetchLiveDoctor({ apiBase, fetchImpl }).then(setResult),
    [apiBase, fetchImpl],
  );
  useEffect(() => {
    void load();
  }, [load]);
  const report = result?.ok ? result.value : null;
  const databaseFailed = report?.checks.some(
    (check) => check.severity === 'fail' && DATABASE_CHECKS.includes(check.id),
  );
  const retry = () => {
    headingRef.current?.focus();
    setResult(null);
    void load();
  };

  return (
    <section
      className="sb-live-doctor"
      aria-labelledby="live-doctor-heading"
      data-testid="live-doctor-report"
    >
      <h2 id="live-doctor-heading" ref={headingRef} tabIndex={-1}>
        Doctor report
      </h2>
      <p role="status">
        {result === null
          ? 'Reading the doctor report.'
          : report === null
            ? 'Doctor report unavailable.'
            : `${report.passed ? 'No check failed' : 'Checks failed'}: ${report.summary.ok} ok, ${report.summary.info} info, ${report.summary.warn} warning, ${report.summary.fail} failed.`}
      </p>
      {result?.ok === false ? (
        <>
          <p>
            Run <code>impkeeper doctor --db &lt;state database&gt;</code> on the service host.
          </p>
          <button type="button" className="sb-live-button" onClick={retry}>
            Retry doctor report
          </button>
        </>
      ) : null}
      {databaseFailed ? (
        <p>
          A read while the service writes can show a false database failure. Read the report again
          before restoring from backup.
        </p>
      ) : null}
      {report !== null ? (
        <button type="button" className="sb-live-button" onClick={retry}>
          Read doctor report again
        </button>
      ) : null}
      {report !== null ? (
        <details open={report.summary.warn + report.summary.fail > 0}>
          <summary>Checks ({report.checks.length})</summary>
          <div className="sb-live-doctor-checks" role="group" aria-label="Checks" tabIndex={0}>
            <ul>
              {report.checks.map((check) => (
                <li key={check.id} data-severity={check.severity}>
                  <strong>{STATES[check.severity]}</strong> <code>{check.id}</code> {check.message}
                  {check.remediation !== null ? <p>Remedy: {check.remediation}</p> : null}
                </li>
              ))}
            </ul>
          </div>
        </details>
      ) : null}
    </section>
  );
}
