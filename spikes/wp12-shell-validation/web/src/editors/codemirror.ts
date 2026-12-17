import { EditorView, basicSetup } from 'codemirror';
import { ViewPlugin } from '@codemirror/view';
import { HighlightStyle, syntaxHighlighting } from '@codemirror/language';
import { tags } from '@lezer/highlight';
import { javascript } from '@codemirror/lang-javascript';
import { MergeView } from '@codemirror/merge';
import type { EditorRunResult, EditorViewKind } from './types';

function nextFrame(): Promise<void> {
  return new Promise((resolve) => requestAnimationFrame(() => resolve()));
}

const darkTheme = EditorView.theme(
  {
    '&': { backgroundColor: '#16162C', color: '#E7ECF5', height: '100%' },
    '.cm-content': { caretColor: '#78B5FF' },
    '.cm-gutters': { backgroundColor: '#16162C', color: '#A8B3CB', border: 'none' },
    '.cm-activeLine': { backgroundColor: '#1e2040' },
    '.cm-activeLineGutter': { backgroundColor: '#1e2040' },
  },
  { dark: true },
);

const relayHighlight = HighlightStyle.define([
  { tag: [tags.keyword, tags.modifier, tags.operatorKeyword], color: '#C6A1FF' },
  { tag: [tags.string, tags.special(tags.string)], color: '#9BE8B0' },
  { tag: [tags.number, tags.bool, tags.null], color: '#78B5FF' },
  { tag: [tags.comment, tags.meta], color: '#A8B3CB' },
  { tag: [tags.function(tags.variableName), tags.definition(tags.variableName)], color: '#78B5FF' },
  { tag: [tags.typeName, tags.className], color: '#85FBA1' },
  { tag: [tags.variableName, tags.propertyName], color: '#E7ECF5' },
]);

const scrollerTabindex = ViewPlugin.fromClass(
  class {
    constructor(view: EditorView) {
      view.scrollDOM.tabIndex = 0;
    }
  },
);

function extensions() {
  return [
    javascript(),
    darkTheme,
    syntaxHighlighting(relayHighlight),
    scrollerTabindex,
    EditorView.contentAttributes.of({ 'aria-label': 'Code content' }),
  ];
}

export async function run(
  container: HTMLElement,
  view: EditorViewKind,
  source: string,
  modified: string,
): Promise<EditorRunResult> {
  if (view === 'diff') {
    const t0 = performance.now();
    const merge = new MergeView({
      a: { doc: source, extensions: extensions() },
      b: { doc: modified, extensions: extensions() },
      parent: container,
      highlightChanges: true,
      gutter: true,
    });
    const mountMs = performance.now() - t0;
    await nextFrame();
    return {
      mountMs,
      setValueMs: 0,
      domNodes: container.querySelectorAll('*').length,
      editorReady: Boolean(container.querySelector('.cm-mergeView')),
      docLength: source.length + modified.length,
      details: { view: 'diff', panes: merge.dom.querySelectorAll('.cm-editor').length },
    };
  }

  const t0 = performance.now();
  const editor = new EditorView({
    parent: container,
    doc: '',
    extensions: [basicSetup, ...extensions()],
  });
  const mountMs = performance.now() - t0;
  const t1 = performance.now();
  editor.dispatch({
    changes: { from: 0, to: editor.state.doc.length, insert: source },
  });
  const setValueMs = performance.now() - t1;
  await nextFrame();
  return {
    mountMs,
    setValueMs,
    domNodes: container.querySelectorAll('*').length,
    editorReady: Boolean(container.querySelector('.cm-editor')),
    docLength: editor.state.doc.length,
    details: { view: 'edit', language: 'javascript' },
  };
}
