import { create } from "zustand";

export type ActivityView = "files" | "search";

interface ActivityViewStore {
  /** Which panel the activity sidebar shows. Session state, not persisted. */
  view: ActivityView;
  /** Bumped to ask the search panel to focus (and select) its input. */
  searchFocusToken: number;
  show: (view: ActivityView) => void;
  /** Switch to search and focus its input (Cmd+P, Search button). */
  focusSearch: () => void;
}

export const useActivityViewStore = create<ActivityViewStore>((set) => ({
  view: "files",
  searchFocusToken: 0,
  show: (view) => set({ view }),
  focusSearch: () => set((s) => ({ view: "search", searchFocusToken: s.searchFocusToken + 1 })),
}));
