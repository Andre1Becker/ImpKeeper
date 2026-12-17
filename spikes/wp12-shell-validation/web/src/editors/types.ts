export type EditorViewKind = 'edit' | 'diff';

export interface EditorRunResult {
  mountMs: number;
  setValueMs: number;
  domNodes: number;
  editorReady: boolean;
  docLength: number;
  details: Record<string, unknown>;
}
