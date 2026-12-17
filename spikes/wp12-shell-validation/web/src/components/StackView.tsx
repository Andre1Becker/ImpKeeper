import { useEffect, useRef } from 'react';
import * as Dialog from '@radix-ui/react-dialog';
import * as Tooltip from '@radix-ui/react-tooltip';
import { motion } from 'motion/react';
import { useQuery } from '@tanstack/react-query';
import { create } from 'zustand';
import { api, autorun, host, nextFrame, postReport, reportName, wait, waitFor } from '../env';

interface LayoutState {
  panelOpen: boolean;
  paletteOpen: boolean;
  togglePanel: () => void;
  setPaletteOpen: (open: boolean) => void;
}

const useLayout = create<LayoutState>((set) => ({
  panelOpen: true,
  paletteOpen: false,
  togglePanel: () => set((state) => ({ panelOpen: !state.panelOpen })),
  setPaletteOpen: (open) => set({ paletteOpen: open }),
}));

interface FixtureData {
  project: string;
  source: string;
}

async function loadFixture(): Promise<FixtureData> {
  if (api) {
    const response = await fetch(`${api}/fixture.json`);
    if (!response.ok) throw new Error(`fixture status ${response.status}`);
    return (await response.json()) as FixtureData;
  }
  return { project: 'Tidepool', source: 'inline' };
}

function axeTags() {
  return { type: 'tag' as const, values: ['wcag2a', 'wcag2aa', 'wcag21a', 'wcag21aa', 'wcag22aa'] };
}

export function StackView() {
  const panelOpen = useLayout((state) => state.panelOpen);
  const paletteOpen = useLayout((state) => state.paletteOpen);
  const setPaletteOpen = useLayout((state) => state.setPaletteOpen);
  const togglePanel = useLayout((state) => state.togglePanel);
  const panelRef = useRef<HTMLElement>(null);
  const ran = useRef(false);
  const query = useQuery({ queryKey: ['fixture'], queryFn: loadFixture });
  const reducedMotion = window.matchMedia('(prefers-reduced-motion: reduce)').matches;

  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if (event.ctrlKey && event.key.toLowerCase() === 'k') {
        event.preventDefault();
        setPaletteOpen(true);
      }
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, [setPaletteOpen]);

  useEffect(() => {
    if (!autorun || ran.current || !query.isSuccess) return;
    ran.current = true;
    const container = panelRef.current;
    if (!container) return;

    void (async () => {
      const sequenceStart = performance.now();
      await nextFrame();
      await wait(60);
      const mountToReadyMs = performance.now();

      document.dispatchEvent(
        new KeyboardEvent('keydown', { key: 'k', ctrlKey: true, bubbles: true, cancelable: true }),
      );
      await waitFor(() => Boolean(document.querySelector('[role="dialog"]')), 1500);
      const dialog = document.querySelector<HTMLElement>('[role="dialog"]');
      const paletteOpenedByShortcut = Boolean(dialog);
      const focusInDialog = Boolean(dialog && document.activeElement && dialog.contains(document.activeElement));
      const focusRole = document.activeElement?.tagName ?? null;
      const panelOpenBeforeEsc = useLayout.getState().panelOpen;

      document.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true, cancelable: true }));
      await waitFor(() => !document.querySelector('[role="dialog"]'), 1500);
      const escClosedPalette = !document.querySelector('[role="dialog"]');
      const escDidNotTouchLayout =
        useLayout.getState().panelOpen === panelOpenBeforeEsc && useLayout.getState().paletteOpen === false;

      const tooltipTrigger = document.querySelector<HTMLElement>('[data-testid="tooltip-trigger"]');
      tooltipTrigger?.focus();
      await waitFor(() => Boolean(document.querySelector('[role="tooltip"]')), 1200);
      const tooltipOpenedOnFocus = Boolean(document.querySelector('[role="tooltip"]'));
      tooltipTrigger?.blur();

      const widthBefore = container.getBoundingClientRect().width;
      const toggleButton = document.querySelector<HTMLElement>('[data-testid="toggle-panel"]');
      toggleButton?.click();
      await wait(60);
      const widthMid = container.getBoundingClientRect().width;
      await wait(420);
      const widthAfter = container.getBoundingClientRect().width;
      const panelCollapsedByButton = widthAfter < widthBefore - 20;
      const panelAnimated = widthMid < widthBefore && widthMid > widthAfter;

      const axeModule = await import('axe-core');
      const axe = axeModule.default;
      const axeStart = performance.now();
      const axeResults = await axe.run(document, { runOnly: axeTags() });
      const axeDurationMs = performance.now() - axeStart;

      const resources = performance
        .getEntriesByType('resource')
        .filter((entry) => /\/assets\/.*\.(js|css)/.test(entry.name))
        .map((entry) => ({
          file: entry.name.split('/').pop() ?? entry.name,
          transferSize: (entry as PerformanceResourceTiming).transferSize,
        }));

      await postReport({
        name: reportName,
        host,
        mode: 'stack',
        userAgent: navigator.userAgent,
        project: query.data?.project ?? null,
        reducedMotion,
        timings: {
          bootMarkToReadyMs: mountToReadyMs,
          sequenceMs: performance.now() - sequenceStart,
          axeDurationMs,
        },
        checks: {
          paletteOpenedByShortcut,
          focusInDialog,
          focusRole,
          escClosedPalette,
          escDidNotTouchLayout,
          tooltipOpenedOnFocus,
          panelCollapsedByButton,
          panelAnimated,
          panelWidths: { before: widthBefore, mid: widthMid, after: widthAfter },
        },
        axe: {
          violations: axeResults.violations.map((violation) => ({
            id: violation.id,
            impact: violation.impact,
            nodes: violation.nodes.length,
            targets: violation.nodes.slice(0, 3).map((node) => node.target.join(' ')),
          })),
          violationCount: axeResults.violations.length,
          passCount: axeResults.passes.length,
          incompleteCount: axeResults.incomplete.length,
        },
        resources,
      });
    })();
  }, [query.isSuccess, query.data]);

  return (
    <div className="flex h-full flex-col bg-base text-ink" data-ready={query.isSuccess ? 'true' : 'false'}>
      <header className="flex items-center gap-3 border-b border-white/10 px-4 py-2">
        <span className="font-semibold">SynapBench</span>
        <span className="rounded bg-panel px-2 py-0.5 text-xs text-muted">
          {query.data?.project ?? 'loading'}
        </span>
        <span className="ml-auto inline-flex items-center gap-1 text-xs text-live">
          <span aria-hidden="true">●</span> fixture
        </span>
        <Tooltip.Root>
          <Tooltip.Trigger asChild>
            <button
              type="button"
              data-testid="tooltip-trigger"
              className="rounded border border-white/15 px-2 py-1 text-xs text-interactive focus-visible:outline focus-visible:outline-2 focus-visible:outline-interactive"
            >
              Status details
            </button>
          </Tooltip.Trigger>
          <Tooltip.Portal>
            <Tooltip.Content className="rounded bg-panel px-2 py-1 text-xs text-ink shadow" sideOffset={4}>
              Local fixture data only
              <Tooltip.Arrow className="fill-panel" />
            </Tooltip.Content>
          </Tooltip.Portal>
        </Tooltip.Root>
      </header>

      <main className="flex min-h-0 flex-1">
        <motion.aside
          ref={panelRef}
          aria-label="Inspector"
          initial={false}
          animate={{ width: panelOpen ? 280 : 64 }}
          transition={{ duration: reducedMotion ? 0 : 0.24 }}
          className="shrink-0 overflow-hidden border-r border-white/10 bg-panel p-3"
        >
          <div className="flex items-center justify-between gap-2">
            <h1 className="text-sm font-semibold">{panelOpen ? 'Inspector' : 'In'}</h1>
            <button
              type="button"
              data-testid="toggle-panel"
              onClick={togglePanel}
              aria-pressed={!panelOpen}
              className="rounded border border-white/15 px-2 py-1 text-xs text-interactive focus-visible:outline focus-visible:outline-2 focus-visible:outline-interactive"
            >
              {panelOpen ? 'Collapse' : 'Expand'}
            </button>
          </div>
          {panelOpen ? (
            <p className="mt-3 text-xs text-muted">
              TanStack Query delivered <code>{query.data?.source ?? 'pending'}</code> fixture state; Zustand
              holds layout state only.
            </p>
          ) : null}
        </motion.aside>

        <section className="flex-1 p-4" aria-label="Conversation">
          <p className="max-w-xl text-sm">
            Stack validation view: React 19, TypeScript, Vite, Tailwind CSS, Radix Dialog/Tooltip, Motion,
            TanStack Query and Zustand on one page. Ctrl+K opens the command palette; Esc dismisses it only.
          </p>
        </section>
      </main>

      <Dialog.Root open={paletteOpen} onOpenChange={setPaletteOpen}>
        <Dialog.Portal>
          <Dialog.Overlay className="fixed inset-0 bg-black/50" />
          <Dialog.Content
            aria-modal="true"
            className="fixed left-1/2 top-24 w-[min(520px,90vw)] -translate-x-1/2 rounded-xl bg-panel p-4 text-ink shadow-xl focus:outline-none"
          >
            <Dialog.Title className="text-sm font-semibold">Command palette</Dialog.Title>
            <Dialog.Description className="mt-1 text-xs text-muted">
              Permission-aware placeholder list for the validation fixture.
            </Dialog.Description>
            <label className="mt-3 block text-xs text-muted" htmlFor="palette-input">
              Search commands
            </label>
            <input
              id="palette-input"
              className="mt-1 w-full rounded border border-white/20 bg-base px-2 py-1 text-sm text-ink focus-visible:outline focus-visible:outline-2 focus-visible:outline-interactive"
              placeholder="Type a command"
            />
            <ul className="mt-3 space-y-1 text-sm">
              <li className="rounded bg-base px-2 py-1">Open project (fixture)</li>
              <li className="rounded bg-base px-2 py-1">Show approvals (fixture)</li>
            </ul>
            <Dialog.Close asChild>
              <button
                type="button"
                className="mt-4 rounded border border-white/20 px-2 py-1 text-xs text-interactive focus-visible:outline focus-visible:outline-2 focus-visible:outline-interactive"
              >
                Close
              </button>
            </Dialog.Close>
          </Dialog.Content>
        </Dialog.Portal>
      </Dialog.Root>
    </div>
  );
}
