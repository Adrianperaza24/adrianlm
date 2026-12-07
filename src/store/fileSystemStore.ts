import type { CourseMarks } from "../lib/course";
import { create } from "zustand";
import { invoke } from "@tauri-apps/api/core";
import { useSettingsStore } from "./settingsStore";
import { routeFile } from "../lib/tabRouter";

export interface FileNode {
  name: string;
  path: string;
  isDir: boolean;
  /** Set on folders marked as a course. */
  course?: CourseMarks;
}

interface FileSystemStore {
  rootPath: string | null;
  rootName: string | null;
  selectedPath: string | null;
  selectedIsDir: boolean;
  openFolder: () => Promise<void>;
  openFile: (path: string) => void;
  setSelectedPath: (path: string | null, isDir?: boolean) => void;
  initFromSettings: () => Promise<void>;
  refreshKey: number;
  triggerRefresh: () => void;
}

function pathToName(path: string): string {
  return path.split("/").pop() ?? path;
}

export const useFileSystemStore = create<FileSystemStore>((set) => ({
  rootPath: null,
  rootName: null,
  selectedPath: null,
  selectedIsDir: false,

  openFolder: async () => {
    try {
      // Rust sets the workspace root, persists it to workspace.json and returns
      // the canonical path.
      const path = await invoke<string | null>("pick_directory");
      if (!path) return;
      set({ rootPath: path, rootName: pathToName(path), selectedPath: null, selectedIsDir: false });
      // Informational only; not used to restore the workspace.
      useSettingsStore.getState().updateSettings({ lastOpenedPath: path });
    } catch (err) {
      console.error("[FileSystemStore] Failed to open folder:", err);
    }
  },

  openFile: (path) => routeFile(path),

  setSelectedPath: (path, isDir = false) => set({ selectedPath: path, selectedIsDir: isDir }),

  initFromSettings: async () => {
    // Source of truth is the Rust-owned workspace.json, not settings.lastOpenedPath.
    try {
      const root = await invoke<string | null>("restore_workspace");
      if (root) {
        set({ rootPath: root, rootName: pathToName(root) });
      }
    } catch (err) {
      console.error("[FileSystemStore] Failed to restore workspace:", err);
    }
  },

  refreshKey: 0,
  triggerRefresh: () => set((s) => ({ refreshKey: s.refreshKey + 1 })),
}));
