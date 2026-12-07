import { create } from "zustand";

/**
 * Last text selection made in a note or transcript (L4 "attach selection").
 *
 * Sources mark their root element with `data-context-source="<file path>"`.
 * A selection elsewhere (e.g. clicking in the assistant) leaves the last one
 * in place, so it can still be attached; collapsing the selection inside a
 * source clears it.
 */
export interface TrackedSelection {
  text: string;
  path: string;
}

interface SelectionStore {
  selection: TrackedSelection | null;
  set: (s: TrackedSelection | null) => void;
}

export const useSelectionStore = create<SelectionStore>((set) => ({
  selection: null,
  set: (selection) => set({ selection }),
}));

/** Selected text and its source path for the current document selection. */
export function readSelection(doc: Document = document): { text: string; source: string | null } | null {
  const active = doc.activeElement;
  // Text areas (the Markdown source editor) keep their selection outside
  // window.getSelection().
  if (active instanceof HTMLTextAreaElement || (active instanceof HTMLInputElement && active.type === "text")) {
    const host = active.closest("[data-context-source]");
    if (!host) return null;
    const text = active.value.slice(active.selectionStart ?? 0, active.selectionEnd ?? 0);
    return { text, source: host.getAttribute("data-context-source") };
  }
  const sel = doc.getSelection();
  if (!sel || sel.rangeCount === 0) return null;
  const anchor = sel.anchorNode;
  const el = anchor instanceof Element ? anchor : anchor?.parentElement;
  const host = el?.closest("[data-context-source]");
  if (!host) return null;
  return { text: sel.isCollapsed ? "" : sel.toString(), source: host.getAttribute("data-context-source") };
}

/** Start tracking. Returns a function that stops it. */
export function trackSelection(doc: Document = document): () => void {
  const update = () => {
    const r = readSelection(doc);
    if (!r || !r.source) return; // outside any source: keep the last one
    const text = r.text.trim();
    useSelectionStore.getState().set(text ? { text: r.text, path: r.source } : null);
  };
  doc.addEventListener("selectionchange", update);
  // Text areas fire `select` rather than `selectionchange` in some engines.
  doc.addEventListener("select", update, true);
  return () => {
    doc.removeEventListener("selectionchange", update);
    doc.removeEventListener("select", update, true);
  };
}
