import { useMemo } from 'react';
import { LiveWorkspace, Shell, validateShellFixture } from '@synapbench/design-system';
import { fixture } from './fixtures';

function readLiveQuery(): { live: boolean; project: string } {
  if (typeof window === 'undefined') {
    return { live: false, project: '' };
  }
  const params = new URLSearchParams(window.location.search);
  return { live: params.get('live') === '1', project: params.get('project') ?? '' };
}

export function App() {
  const query = useMemo(readLiveQuery, []);
  const parsed = useMemo(() => validateShellFixture(fixture), []);
  if (query.live) {
    return <LiveWorkspace initialProject={query.project} />;
  }
  if (!parsed.ok) {
    return (
      <main className="sb-fixture-error">
        <h1>Fixture rejected</h1>
        <p>{parsed.label}</p>
      </main>
    );
  }
  return <Shell fixture={parsed.value} />;
}
