const params = new URLSearchParams(window.location.search);

export const mode = params.get('mode') ?? 'stack';
export const host = params.get('host') ?? 'browser';
export const api = params.get('api');
export const autorun = params.get('autorun') === '1';
export const editorName = params.get('editor') === 'codemirror' ? 'codemirror' : 'monaco';
export const editorView = params.get('view') === 'diff' ? 'diff' : 'edit';
export const reportName = params.get('name') ?? `${mode}-${editorName}-${host}`;

export type SpikeReport = Record<string, unknown>;

export async function postReport(report: SpikeReport): Promise<void> {
  (window as unknown as { __SPIKE_REPORT__?: SpikeReport }).__SPIKE_REPORT__ = report;
  if (!api) return;
  try {
    await fetch(`${api}/report?name=${encodeURIComponent(String(report.name ?? reportName))}`, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(report),
    });
  } catch {
    // The report is still available on window.__SPIKE_REPORT__ for the browser runner.
  }
}

export function wait(ms: number): Promise<void> {
  return new Promise((resolve) => setTimeout(resolve, ms));
}

export function nextFrame(): Promise<void> {
  return new Promise((resolve) => requestAnimationFrame(() => resolve()));
}

export async function waitFor(predicate: () => boolean, timeoutMs: number): Promise<boolean> {
  const deadline = performance.now() + timeoutMs;
  while (performance.now() < deadline) {
    if (predicate()) return true;
    await wait(10);
  }
  return predicate();
}
