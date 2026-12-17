import * as monaco from 'monaco-editor/editor/editor.api';
import 'monaco-editor/languages/definitions/javascript/register';
import EditorWorker from 'monaco-editor/editor/editor.worker.js?worker';
import type { EditorRunResult, EditorViewKind } from './types';

(globalThis as unknown as { MonacoEnvironment?: unknown }).MonacoEnvironment = {
  getWorker: () => new EditorWorker(),
};

function nextFrame(): Promise<void> {
  return new Promise((resolve) => requestAnimationFrame(() => resolve()));
}

export async function run(
  container: HTMLElement,
  view: EditorViewKind,
  source: string,
  modified: string,
): Promise<EditorRunResult> {
  if (view === 'diff') {
    const t0 = performance.now();
    const diff = monaco.editor.createDiffEditor(container, {
      automaticLayout: false,
      readOnly: true,
      renderSideBySide: false,
      minimap: { enabled: false },
    });
    const original = monaco.editor.createModel(source, 'javascript');
    const changed = monaco.editor.createModel(modified, 'javascript');
    diff.setModel({ original, modified: changed });
    const mountMs = performance.now() - t0;
    await nextFrame();
    return {
      mountMs,
      setValueMs: 0,
      domNodes: container.querySelectorAll('*').length,
      editorReady: Boolean(container.querySelector('.monaco-editor')),
      docLength: source.length + modified.length,
      details: { view: 'diff', renderSideBySide: false },
    };
  }

  const t0 = performance.now();
  const editor = monaco.editor.create(container, {
    value: '',
    language: 'javascript',
    automaticLayout: false,
    minimap: { enabled: false },
  });
  const mountMs = performance.now() - t0;
  const t1 = performance.now();
  editor.getModel()?.setValue(source);
  const setValueMs = performance.now() - t1;
  await nextFrame();
  const model = editor.getModel();
  return {
    mountMs,
    setValueMs,
    domNodes: container.querySelectorAll('*').length,
    editorReady: Boolean(container.querySelector('.monaco-editor')),
    docLength: model?.getValue().length ?? 0,
    details: { view: 'edit', language: 'javascript' },
  };
}
