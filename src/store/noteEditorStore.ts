import { create } from "zustand";

/**
 * Open note editors, for "Insert into note" (roadmap L5).
 *
 * Each notebook tab registers its editor under its tab id. The insert target
 * is the note the user last worked in (focus inside it), or the only open
 * note. The editors keep their cursor after losing focus, so clicking the
 * button in the assistant inserts where the cursor was.
 */

export interface NoteEditor {
  /** Insert Markdown at the cursor. False if the editor is not ready. */
  insertMarkdown: (markdown: string) => boolean;
}

interface Entry {
  path: string;
  editor: NoteEditor;
}

const editors = new Map<string, Entry>();

export interface NoteTarget {
  tabId: string;
  path: string;
}

interface NoteEditorStore {
  /** Tab id of the note last focused (may have been closed since). */
  lastFocused: string | null;
  /** Bumped on register/unregister so subscribers recompute the target. */
  version: number;
}

export const useNoteEditorStore = create<NoteEditorStore>(() => ({ lastFocused: null, version: 0 }));

const bump = () => useNoteEditorStore.setState((s) => ({ version: s.version + 1 }));

/** Register a note's editor. Returns the function that removes it. */
export function registerNoteEditor(tabId: string, path: string, editor: NoteEditor): () => void {
  const entry = { path, editor };
  editors.set(tabId, entry);
  bump();
  return () => {
    if (editors.get(tabId) === entry) {
      editors.delete(tabId);
      bump();
    }
  };
}

export function noteEditorFocused(tabId: string): void {
  if (useNoteEditorStore.getState().lastFocused !== tabId) useNoteEditorStore.setState({ lastFocused: tabId });
}

/** Where an insert goes now: the last focused open note, else the only one. */
export function noteTarget(): NoteTarget | null {
  const { lastFocused } = useNoteEditorStore.getState();
  if (lastFocused) {
    const e = editors.get(lastFocused);
    if (e) return { tabId: lastFocused, path: e.path };
  }
  if (editors.size === 1) {
    const [[tabId, e]] = editors;
    return { tabId, path: e.path };
  }
  return null;
}

/** Subscribe to the current target (re-renders on focus or open/close). */
export function useNoteTarget(): NoteTarget | null {
  useNoteEditorStore((s) => s.lastFocused);
  useNoteEditorStore((s) => s.version);
  return noteTarget();
}

/** Insert into the target note. Returns its path, or null if there is none. */
export function insertIntoNote(markdown: string): string | null {
  const t = noteTarget();
  if (!t) return null;
  const e = editors.get(t.tabId);
  return e && e.editor.insertMarkdown(markdown) ? t.path : null;
}
