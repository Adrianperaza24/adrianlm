import { create } from "zustand";
import { invoke } from "@tauri-apps/api/core";
import { useSettingsStore } from "./settingsStore";
import { routeFile } from "../lib/tabRouter";

export interface FileNode {
  name: string;
  path: string;
  isDir: boolean;
}

interface FileSystemStore {
  rootPath: string | null;
  rootName: string | null;
  selectedPath: string | null;
  selectedIsDir: boolean;
  openFolder: () => Promise<void>;
  openFile: (path: string) => void;
  setSelectedPath: (path: string | null, isDir?: boolean) => void;
  initFromSettings: () => void;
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
      const path = await invoke<string | null>("pick_directory");
      if (!path) return;
      set({ rootPath: path, rootName: pathToName(path), selectedPath: null, selectedIsDir: false });
      useSettingsStore.getState().updateSettings({ lastOpenedPath: path });
    } catch (err) {
      console.error("[FileSystemStore] Failed to open folder:", err);
    }
  },

  openFile: (path) => routeFile(path),

  setSelectedPath: (path, isDir = false) => set({ selectedPath: path, selectedIsDir: isDir }),

  initFromSettings: () => {
    const lastPath = useSettingsStore.getState().settings.lastOpenedPath;
    if (lastPath) {
      set({ rootPath: lastPath, rootName: pathToName(lastPath) });
    }
  },

  refreshKey: 0,
  triggerRefresh: () => set((s) => ({ refreshKey: s.refreshKey + 1 })),
}));
