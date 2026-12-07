import { create } from "zustand";
import { invoke } from "@tauri-apps/api/core";
import { useFileSystemStore } from "./fileSystemStore";

/** One entry of the Rust `list_workspace_files` listing (M2). */
export interface FileIndexEntry {
  /** Relative to the workspace root, `/`-separated. */
  rel_path: string;
  name: string;
  kind: "file" | "dir";
}

interface FileList {
  entries: FileIndexEntry[];
  truncated: boolean;
}

export type FileIndexStatus = "idle" | "loading" | "ready" | "error";

interface FileIndexStore {
  /** Workspace root the entries belong to. */
  root: string | null;
  entries: FileIndexEntry[];
  /** Rust stopped at its 50k cap. */
  truncated: boolean;
  status: FileIndexStatus;
  error: string | null;
  /** Loads the listing unless it is already loaded (or loading) for the current root. */
  ensureLoaded: () => Promise<void>;
  /** Marks the listing stale; the next `ensureLoaded` reloads it. Entries stay visible meanwhile. */
  invalidate: () => void;
}

// Bumped on every load and invalidation, so a late response never overwrites newer state.
let generation = 0;

/**
 * Cache of the workspace file listing for filename search. Rust owns the
 * listing; this is a read-only mirror, invalidated by the explorer's
 * create/rename/delete signal (`refreshKey`) and by opening another folder.
 */
export const useFileIndexStore = create<FileIndexStore>((set, get) => ({
  root: null,
  entries: [],
  truncated: false,
  status: "idle",
  error: null,

  ensureLoaded: async () => {
    const root = useFileSystemStore.getState().rootPath;
    if (!root) {
      generation++;
      set({ root: null, entries: [], truncated: false, status: "idle", error: null });
      return;
    }
    const { root: loadedRoot, status } = get();
    if (loadedRoot === root && (status === "ready" || status === "loading")) return;

    const gen = ++generation;
    const sameRoot = loadedRoot === root;
    set({
      root,
      status: "loading",
      error: null,
      ...(sameRoot ? {} : { entries: [], truncated: false }),
    });
    try {
      const list = await invoke<FileList>("list_workspace_files");
      if (gen !== generation) return;
      set({ entries: list.entries, truncated: list.truncated, status: "ready" });
    } catch (err) {
      if (gen !== generation) return;
      set({ entries: [], truncated: false, status: "error", error: String(err) });
    }
  },

  invalidate: () => {
    generation++;
    set({ status: "idle" });
  },
}));

useFileSystemStore.subscribe((state, prev) => {
  if (state.refreshKey !== prev.refreshKey || state.rootPath !== prev.rootPath) {
    useFileIndexStore.getState().invalidate();
  }
});
