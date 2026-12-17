import { editorName, editorView, mode } from './env';
import { StackView } from './components/StackView';
import { EditorView } from './components/EditorView';

export function App() {
  if (mode === 'editor') {
    return <EditorView editor={editorName} view={editorView} />;
  }
  return <StackView />;
}
