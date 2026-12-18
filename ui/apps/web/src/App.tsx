import { useMemo } from 'react';
import { Shell, validateShellFixture } from '@synapbench/design-system';
import { fixture } from './fixtures';

export function App() {
  const parsed = useMemo(() => validateShellFixture(fixture), []);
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
