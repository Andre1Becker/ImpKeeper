import { useRef, useState, type FormEvent } from 'react';
import { fetchLivePairedSession } from '../live';
import {
  LIVE_AUTONOMY_LEVELS,
  LIVE_POLICY_PRESETS,
  createLiveRecord,
  fetchLiveRegistry,
  type LiveRegistryList,
} from '../live-registry';

export interface LiveRegistryProps {
  apiBase: string;
  /** The project this view is connected to. */
  project: string;
  csrfToken: string;
  fetchImpl?: typeof fetch;
}

const ERRORS: Record<string, string> = {
  already_exists: 'That id already exists.',
  unknown_agent_profile: 'That agent profile does not exist.',
  project_has_state: 'That id already has stored work. Adopt it on the service host.',
  secret_in_record: 'That text looks like it contains a credential.',
  invalid_body: 'The service refused a field.',
  invalid_name: 'Names need 1 to 80 characters.',
  invalid_slug: 'Ids use letters, digits, - and _ (at most 64).',
  invalid_root: 'Use a directory path apart from home, service files and other projects.',
  route_not_allowed: 'This service is read-only.',
  owner_required: 'Only the owner can manage projects.',
  'setup.incomplete': 'Finish first-run setup before adding projects or profiles.',
};

const EMPTY_PROFILE = {
  name: '',
  instructions: '',
  preferred_model: '',
  autonomy_level: 'autonomous',
};
const EMPTY_PROJECT = { name: '', root: '', policy_preset: '', agent_profile: '' };

export function LiveRegistry({ apiBase, project, csrfToken, fetchImpl }: LiveRegistryProps) {
  const [list, setList] = useState<LiveRegistryList | null>(null);
  const [served, setServed] = useState<string[]>([]);
  const [profile, setProfile] = useState(EMPTY_PROFILE);
  const [draft, setDraft] = useState(EMPTY_PROJECT);
  const [error, setError] = useState<string | null>(null);
  const [status, setStatus] = useState('');
  const [busy, setBusy] = useState(false);
  const busyRef = useRef(false);
  const request = { apiBase, csrfToken, fetchImpl };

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

  const fail = (label: string) => setError(ERRORS[label] ?? `Request failed: ${label}`);

  const load = async () => {
    const result = await fetchLiveRegistry(request);
    if (!result.ok) {
      setList(null);
      fail(result.label);
      return;
    }
    const session = await fetchLivePairedSession({ apiBase, fetchImpl });
    setServed(session.ok ? session.value.projects : []);
    setList(result.value);
  };

  const create = (
    event: FormEvent,
    kind: 'projects' | 'agent-profiles',
    values: Record<string, string>,
  ) => {
    event.preventDefault();
    void run(async () => {
      const result = await createLiveRecord({ ...request, kind, draft: values });
      if (!result.ok) {
        fail(result.label);
        return;
      }
      if (kind === 'projects') {
        setDraft(EMPTY_PROJECT);
      } else {
        setProfile(EMPTY_PROFILE);
      }
      await load();
      const created = kind === 'projects' ? 'Project created.' : 'Agent profile created.';
      setStatus(result.value.auditRecorded ? created : `${created} The audit log missed it.`);
    });
  };

  const field = <T extends Record<string, string>>(
    values: T,
    set: (next: T) => void,
    key: keyof T & string,
    label: string,
    options?: { choices?: readonly string[]; required?: boolean; multiline?: boolean },
  ) => {
    const id = `live-registry-${'root' in values ? 'project' : 'profile'}-${key}`;
    const common = {
      id,
      value: values[key],
      required: options?.required,
      onChange: (event: { target: { value: string } }) =>
        set({ ...values, [key]: event.target.value }),
    };
    return (
      <div className="sb-live-field">
        <label htmlFor={id}>{label}</label>
        {options?.choices ? (
          <select {...common}>
            {key === 'autonomy_level' ? null : <option value="">Choose…</option>}
            {options.choices.map((choice) => (
              <option key={choice} value={choice}>
                {choice}
              </option>
            ))}
          </select>
        ) : options?.multiline ? (
          <textarea {...common} rows={3} />
        ) : (
          <input {...common} type="text" />
        )}
      </div>
    );
  };

  return (
    <section className="sb-live-card" aria-label="Projects and agent profiles">
      <h2>Projects</h2>
      <div className="sb-live-actions">
        <button
          type="button"
          className="sb-live-button"
          data-testid="live-registry-load"
          disabled={busy}
          onClick={() => void run(load)}
        >
          Show projects and profiles
        </button>
      </div>
      {error === null ? null : (
        <div className="sb-live-banner" role="alert">
          {error}
        </div>
      )}
      <p className="sb-live-hint" role="status">
        {status}
      </p>
      {list === null ? null : (
        <>
          <ul className="sb-live-devices" aria-label="Projects">
            {list.projects.map((entry) => (
              <li key={entry.slug} data-testid={`live-registry-project-${entry.slug}`}>
                <span>
                  <bdi>{entry.name}</bdi> <code>{entry.slug}</code>
                  <br />
                  {entry.policy_preset} · {entry.data_class} · profile {entry.agent_profile}
                  <br />
                  <bdi>{entry.root}</bdi>
                </span>
                {entry.slug === project ? (
                  <span>Open now</span>
                ) : served.includes(entry.slug) ? (
                  <a href={`?live=1&project=${entry.slug}`}>
                    Open <bdi>{entry.name}</bdi>
                  </a>
                ) : (
                  <span>Not served by this service</span>
                )}
              </li>
            ))}
          </ul>
          <ul className="sb-live-devices" aria-label="Agent profiles">
            {list.profiles.map((entry) => (
              <li key={entry.slug}>
                <span>
                  <bdi>{entry.name}</bdi> <code>{entry.slug}</code>
                  <br />
                  {entry.autonomy_level} · {entry.preferred_model ?? 'default routing'}
                </span>
              </li>
            ))}
          </ul>
          {list.truncated ? <p className="sb-live-hint">The list is truncated.</p> : null}
          <details>
            <summary>New agent profile</summary>
            <form
              className="sb-live-form"
              onSubmit={(event) => create(event, 'agent-profiles', profile)}
            >
              {field(profile, setProfile, 'name', 'Profile name', { required: true })}
              {field(profile, setProfile, 'instructions', 'Persona and instructions', {
                multiline: true,
              })}
              {field(profile, setProfile, 'preferred_model', 'Preferred model (optional)')}
              {field(profile, setProfile, 'autonomy_level', 'Autonomy level', {
                choices: LIVE_AUTONOMY_LEVELS,
              })}
              <button
                type="submit"
                className="sb-live-primary"
                data-testid="live-registry-create-profile"
                disabled={busy}
              >
                Create profile
              </button>
            </form>
          </details>
          <details>
            <summary>New project</summary>
            <form className="sb-live-form" onSubmit={(event) => create(event, 'projects', draft)}>
              {field(draft, setDraft, 'name', 'Project name', { required: true })}
              {field(draft, setDraft, 'root', 'Root directory on the service host', {
                required: true,
              })}
              {field(draft, setDraft, 'policy_preset', 'Policy preset', {
                choices: LIVE_POLICY_PRESETS,
                required: true,
              })}
              {field(draft, setDraft, 'agent_profile', 'Agent profile', {
                choices: list.profiles.map((entry) => entry.slug),
                required: true,
              })}
              <button
                type="submit"
                className="sb-live-primary"
                data-testid="live-registry-create-project"
                disabled={busy}
              >
                Create project
              </button>
            </form>
          </details>
        </>
      )}
    </section>
  );
}
