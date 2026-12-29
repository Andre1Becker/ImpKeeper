/**
 * First-run setup in the live view (interface contract 58): draft, review, one
 * confirmed request per missing step and a confirmed activation over the
 * product API writes. It names files on the service host and never asks for
 * their content.
 */

import { useCallback, useEffect, useRef, useState, type FormEvent } from 'react';
import { fetchLiveRegistry, LIVE_POLICY_PRESETS, type LiveRegistryList } from '../live-registry';
import {
  LIVE_SETUP_STEP_NAMES,
  liveSetupRefusalText,
  liveSetupSlug,
  reviewLiveSetup,
  writeLiveSetup,
  type LiveSetupManifest,
  type LiveSetupProgress,
  type LiveSetupResult,
  type LiveSetupReview,
} from '../live-setup';

export interface LiveSetupWizardProps {
  apiBase: string;
  csrfToken: string;
  progress: LiveSetupProgress;
  /** The last read failed: `progress` is an earlier answer and nothing is written. */
  stale: boolean;
  onClose: () => void;
  /** Reads setup progress again and returns the answer. */
  reload: () => Promise<LiveSetupResult>;
  onProgress: (progress: LiveSetupProgress) => void;
  /** Called once activation is confirmed, with the draft's project ids. */
  onActivated: (projects: string[], auditIncomplete: boolean) => void;
  fetchImpl?: typeof fetch;
}

const EMPTY = {
  mode: 'local',
  token: 'owner.token',
  vault: 'vault.bin',
  passphrase: 'vault.pass',
  profile: 'Default',
  project: '',
  root: '',
  preset: 'standard',
  agent: '',
};
type Draft = typeof EMPTY;

const NO_RECORDS: LiveRegistryList = { projects: [], profiles: [], truncated: false };

function detailText(detail: Record<string, unknown>): string {
  return Object.entries(detail)
    .map(([key, value]) => `${key}: ${typeof value === 'string' ? value : JSON.stringify(value)}`)
    .join(' · ');
}

export function LiveSetupWizard({
  apiBase,
  csrfToken,
  progress,
  stale,
  onClose,
  reload,
  onProgress,
  onActivated,
  fetchImpl,
}: LiveSetupWizardProps) {
  const [draft, setDraft] = useState<Draft>(EMPTY);
  // Recorded profiles and projects come from the registry, not from the form.
  const [records, setRecords] = useState<LiveRegistryList | null>(null);
  const [left, setLeft] = useState<string[]>([]);
  const [review, setReview] = useState<{
    manifest: LiveSetupManifest;
    value: LiveSetupReview;
  } | null>(null);
  const [confirming, setConfirming] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [recordsError, setRecordsError] = useState<string | null>(null);
  const errorRef = useRef<HTMLParagraphElement | null>(null);
  const focusError = useRef(false);
  const [status, setStatus] = useState('');
  const [busy, setBusy] = useState(false);
  const busyRef = useRef(false);
  const confirmRef = useRef<HTMLButtonElement | null>(null);

  const profilesRecorded = progress.doneSteps.includes('agent_profiles');
  const projectsRecorded = progress.doneSteps.includes('projects');

  const loadRecords = useCallback(
    async (needed: boolean) => {
      if (!needed) {
        setRecords(NO_RECORDS);
        return;
      }
      // No review of a draft whose recorded entries are still loading.
      setRecords(null);
      setRecordsError(null);
      const answer = await fetchLiveRegistry({ apiBase, csrfToken, fetchImpl });
      if (answer.ok) {
        setRecords(answer.value);
      } else {
        setRecordsError(liveSetupRefusalText(answer.label));
      }
    },
    [apiBase, csrfToken, fetchImpl],
  );
  // Again whenever a step becomes recorded, by this view or another run.
  useEffect(() => {
    void loadRecords(profilesRecorded || projectsRecorded);
  }, [loadRecords, profilesRecorded, projectsRecorded]);

  const actionRef = useRef<HTMLButtonElement | null>(null);
  const wasConfirming = useRef(false);
  useEffect(() => {
    if (confirming) {
      confirmRef.current?.focus();
    } else if (wasConfirming.current) {
      actionRef.current?.focus();
    }
    wasConfirming.current = confirming;
  }, [confirming]);
  // A refused write removes the focused control.
  useEffect(() => {
    if (focusError.current && error !== null) {
      focusError.current = false;
      errorRef.current?.focus();
    }
  }, [error]);

  const profiles = (records?.profiles ?? []).filter((p) => !left.includes(`profile:${p.slug}`));
  const projects = (records?.projects ?? []).filter((p) => !left.includes(`project:${p.slug}`));

  const manifest = (): LiveSetupManifest => {
    const ownProfile = liveSetupSlug(draft.profile);
    return {
      version: 1,
      deployment_mode: draft.mode,
      activate: true,
      owner_authentication: { enrollment_token_file: draft.token },
      vault: { file: draft.vault, passphrase_file: draft.passphrase, unlock_mode: 'manual' },
      agent_profiles: profilesRecorded
        ? profiles.map((p) => ({
            name: p.name,
            slug: p.slug,
            instructions: p.instructions,
            autonomy_level: p.autonomy_level,
            ...(p.preferred_model === null ? {} : { preferred_model: p.preferred_model }),
          }))
        : [{ name: draft.profile, slug: ownProfile }],
      projects: projectsRecorded
        ? projects.map((p) => ({
            name: p.name,
            slug: p.slug,
            root: p.root,
            policy_preset: p.policy_preset,
            agent_profile: p.agent_profile,
            ...(p.indexing === null ? {} : { indexing: p.indexing }),
          }))
        : [
            {
              name: draft.project,
              slug: liveSetupSlug(draft.project),
              root: draft.root,
              policy_preset: draft.preset,
              agent_profile: profilesRecorded
                ? (profiles.find((p) => p.slug === draft.agent) ?? profiles[0])?.slug
                : ownProfile,
            },
          ],
    };
  };

  /** One request at a time; a second click while one is open does nothing. */
  const run = async (work: () => Promise<void>) => {
    if (busyRef.current) {
      return;
    }
    busyRef.current = true;
    setBusy(true);
    setError(null);
    setStatus('');
    try {
      await work();
    } finally {
      busyRef.current = false;
      setBusy(false);
    }
  };

  const submitReview = (event: FormEvent) => {
    event.preventDefault();
    void run(async () => {
      const sent = manifest();
      const answer = await reviewLiveSetup({ apiBase, csrfToken, manifest: sent, fetchImpl });
      if (!answer.ok) {
        setError(liveSetupRefusalText(answer.label));
        await reload();
        return;
      }
      // The next step shown must belong to the reviewed revision.
      const current = await reload();
      if (!current.ok) {
        setError('Setup progress could not be read. Check again, then review again.');
        return;
      }
      if (current.value.doneSteps.length !== answer.value.revision) {
        setError('Setup progress changed while reviewing. Review again.');
        return;
      }
      setReview({ manifest: sent, value: answer.value });
    });
  };

  const next = progress.missingSteps[0] ?? null;
  const action = next === null ? 'Activate setup' : `Write step: ${LIVE_SETUP_STEP_NAMES[next]}`;

  const write = () =>
    void run(async () => {
      if (review === null) {
        return;
      }
      const answer = await writeLiveSetup({
        apiBase,
        csrfToken,
        manifest: review.manifest,
        step: next,
        expectedRevision: review.value.revision,
        fetchImpl,
      });
      setConfirming(false);
      if (!answer.ok) {
        // Never resent: read what is recorded now and review again.
        setReview(null);
        focusError.current = true;
        setError(
          answer.unknown
            ? `The outcome is unknown and nothing is sent again. Check the steps shown, then review again. ${liveSetupRefusalText(answer.label)}`
            : liveSetupRefusalText(answer.label),
        );
        const current = await reload();
        if (current.ok) {
          await loadRecords(
            current.value.doneSteps.includes('agent_profiles') ||
              current.value.doneSteps.includes('projects'),
          );
        }
        return;
      }
      setReview({
        manifest: review.manifest,
        value: { ...review.value, revision: answer.value.revision },
      });
      const missed = answer.value.auditIncomplete ? ' The audit log missed it.' : '';
      onProgress(answer.value.progress);
      if (answer.value.progress.phase === 'activated') {
        onActivated(
          review.manifest.projects.map((p) => String(p.slug)),
          answer.value.auditIncomplete,
        );
        return;
      }
      setStatus(`${next === null ? 'Activation' : LIVE_SETUP_STEP_NAMES[next]} recorded.${missed}`);
    });

  const change = (key: keyof Draft, value: string) => {
    setDraft((current) => ({ ...current, [key]: value }));
    setReview(null);
  };
  const locked = busy || confirming;

  const field = (key: keyof Draft, label: string, choices?: readonly string[]) => (
    <label className="sb-live-field">
      <span>{label}</span>
      {choices ? (
        <select
          value={choices.includes(draft[key]) ? draft[key] : choices[0]}
          disabled={locked}
          onChange={(event) => change(key, event.target.value)}
        >
          {choices.map((choice) => (
            <option key={choice} value={choice}>
              {choice}
            </option>
          ))}
        </select>
      ) : (
        <input
          type="text"
          value={draft[key]}
          required
          autoComplete="off"
          spellCheck={false}
          disabled={locked}
          onChange={(event) => change(key, event.target.value)}
        />
      )}
    </label>
  );

  const recorded = (kind: 'profile' | 'project', entries: { slug: string; name: string }[]) => (
    <fieldset>
      <legend>Recorded {kind === 'profile' ? 'agent profiles' : 'projects'}</legend>
      {entries.map((entry) => (
        <label key={entry.slug}>
          <input
            type="checkbox"
            checked={!left.includes(`${kind}:${entry.slug}`)}
            disabled={locked}
            onChange={() => {
              const id = `${kind}:${entry.slug}`;
              setLeft((current) =>
                current.includes(id) ? current.filter((other) => other !== id) : [...current, id],
              );
              setReview(null);
            }}
          />{' '}
          <bdi>{entry.name}</bdi> <code>{entry.slug}</code>
        </label>
      ))}
    </fieldset>
  );

  // Kept out of the notice's live region: only its alert and status announce.
  return (
    <div data-testid="live-setup-wizard" aria-live="off">
      <p>
        Next: {next === null ? 'review and activate' : LIVE_SETUP_STEP_NAMES[next]}. File paths are
        on the service host, relative ones beside the state database. Enter paths only, never a
        passphrase, token or key. The passphrase file must already exist.
      </p>
      {progress.doneSteps.length > 0 ? (
        <p>
          Recorded values of mode and files cannot be read back here. Enter the same ones as before.
        </p>
      ) : null}
      <form className="sb-live-form" onSubmit={submitReview}>
        {field('mode', 'Deployment mode', ['local', 'headless'])}
        {field('token', 'Owner enrollment token file')}
        {field('vault', 'Vault file')}
        {field('passphrase', 'Vault passphrase file')}
        {profilesRecorded
          ? recorded('profile', records?.profiles ?? [])
          : field('profile', 'Agent profile name')}
        {projectsRecorded ? (
          recorded('project', records?.projects ?? [])
        ) : (
          <>
            {field('project', 'Project name')}
            {field('root', 'Project root directory')}
            {field('preset', 'Policy preset', LIVE_POLICY_PRESETS)}
            {profilesRecorded
              ? field(
                  'agent',
                  'Agent profile',
                  profiles.map((p) => p.slug),
                )
              : null}
          </>
        )}
        {records?.truncated ? (
          <p>The registry list is truncated. Finish setup in a terminal.</p>
        ) : null}
        <button type="submit" className="sb-live-button" disabled={locked || records === null}>
          Review setup
        </button>{' '}
        <button type="button" className="sb-live-button" disabled={busy} onClick={onClose}>
          Close
        </button>
      </form>
      {recordsError === null ? null : (
        <div className="sb-live-banner" role="alert">
          <span>Recorded entries could not be read. {recordsError}</span>
          <button
            type="button"
            className="sb-live-button"
            onClick={() => void loadRecords(profilesRecorded || projectsRecorded)}
          >
            Retry
          </button>
        </div>
      )}
      {error === null ? null : (
        <p className="sb-live-banner" role="alert" ref={errorRef} tabIndex={-1}>
          {error}
        </p>
      )}
      <p role="status">{status}</p>
      {review === null ? null : (
        <section aria-label="Setup review">
          <h3>Review</h3>
          <ul>
            {review.value.steps.map((entry) => (
              <li key={entry.step}>
                <strong>{LIVE_SETUP_STEP_NAMES[entry.step]}</strong>
                {progress.doneSteps.includes(entry.step) ? ' (recorded)' : ''}:{' '}
                <bdi>{detailText(entry.detail)}</bdi>
              </li>
            ))}
          </ul>
          <p>
            {review.value.issueEnrollmentToken
              ? 'Issues a new enrollment token file. '
              : 'Takes over the existing token file. '}
            {review.value.initVault ? 'Creates a new vault. ' : 'Takes over the existing vault. '}
            New profiles: {review.value.createProfiles.join(', ') || 'none'}. New projects:{' '}
            {review.value.createProjects.join(', ') || 'none'}.
            {review.value.noProviderRoute
              ? ' No provider route is set up, so tasks need one from a terminal.'
              : ''}
          </p>
          {confirming ? (
            <div className="sb-live-confirm" role="group" aria-label="Confirm setup write">
              <p>
                {next === null
                  ? 'Activate this installation? Setup cannot be run again afterwards.'
                  : `Write the step ${LIVE_SETUP_STEP_NAMES[next]} now? A recorded step cannot be changed. Tasks stay blocked until activation.`}
              </p>
              <div className="sb-live-actions">
                <button
                  type="button"
                  className="sb-live-primary"
                  ref={confirmRef}
                  disabled={busy || stale}
                  onClick={write}
                >
                  Confirm
                </button>
                <button
                  type="button"
                  className="sb-live-button"
                  disabled={busy}
                  onClick={() => setConfirming(false)}
                >
                  Cancel
                </button>
              </div>
            </div>
          ) : (
            <button
              type="button"
              className="sb-live-primary"
              ref={actionRef}
              disabled={busy || stale}
              onClick={() => setConfirming(true)}
            >
              {action}
            </button>
          )}
        </section>
      )}
    </div>
  );
}
