import { useEffect, useRef } from 'react';
import { autorun, host, nextFrame, postReport, reportName, wait } from '../env';
import { makeModified, makeSource } from '../fixture';
import type { EditorViewKind } from '../editors/types';

interface Props {
  editor: 'monaco' | 'codemirror';
  view: EditorViewKind;
}

function axeTags() {
  return { type: 'tag' as const, values: ['wcag2a', 'wcag2aa', 'wcag21a', 'wcag21aa', 'wcag22aa'] };
}

export function EditorView({ editor, view }: Props) {
  const containerRef = useRef<HTMLDivElement>(null);
  const ran = useRef(false);

  useEffect(() => {
    if (!autorun || ran.current || !containerRef.current) return;
    ran.current = true;
    const container = containerRef.current;

    void (async () => {
      const lines = view === 'diff' ? 1000 : 800;
      const source = makeSource(lines);
      const modified = makeModified(source);

      const loadStart = performance.now();
      const module = editor === 'monaco' ? await import('../editors/monaco') : await import('../editors/codemirror');
      const chunkLoadMs = performance.now() - loadStart;
      await nextFrame();

      const result = await module.run(container, view, source, modified);
      await wait(120);

      const resources = performance
        .getEntriesByType('resource')
        .filter((entry) => /\/assets\/.*\.(js|css)/.test(entry.name))
        .map((entry) => ({
          file: entry.name.split('/').pop() ?? entry.name,
          transferSize: (entry as PerformanceResourceTiming).transferSize,
          durationMs: entry.duration,
        }));

      const axeModule = await import('axe-core');
      const axe = axeModule.default;
      const axeStart = performance.now();
      const axeResults = await axe.run(document, { runOnly: axeTags() });
      const axeDurationMs = performance.now() - axeStart;

      await postReport({
        name: reportName,
        host,
        mode: 'editor',
        editor,
        view,
        userAgent: navigator.userAgent,
        lines,
        timings: {
          chunkLoadMs,
          mountMs: result.mountMs,
          setValueMs: result.setValueMs,
          axeDurationMs,
        },
        checks: {
          editorReady: result.editorReady,
          domNodes: result.domNodes,
          docLength: result.docLength,
          expectedDocLength: view === 'diff' ? source.length + modified.length : source.length,
          details: result.details,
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
  }, [editor, view]);

  return (
    <div className="flex h-full flex-col bg-base text-ink">
      <header className="flex items-center gap-3 border-b border-white/10 px-4 py-2 text-sm">
        <span className="font-semibold">Editor validation</span>
        <span className="rounded bg-panel px-2 py-0.5 text-xs text-muted">
          {editor} · {view} · {view === 'diff' ? 1000 : 800} lines
        </span>
      </header>
      <div ref={containerRef} className="spike-editor m-3" data-testid="editor-container" />
    </div>
  );
}
