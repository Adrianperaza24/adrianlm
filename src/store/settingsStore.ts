import { create } from "zustand";
import { readTextFile, writeTextFile } from "@tauri-apps/plugin-fs";
import { invoke } from "@tauri-apps/api/core";

export interface AppSettings {
  activityBarPosition: "left" | "right";
  theme: string;
  iconPack: string;
  lastOpenedPath: string | null;
  activityPanelOpen: boolean;
  activityPanelWidth: number;
  // Transcription settings
  whisperModel: string;
  diarizeEnabled: boolean;
  // The Hugging Face token is not here: it is in the OS keychain (hfTokenStore).
  /** Absolute path to the Python interpreter to use for transcription.
   *  Empty string = auto-detect (recommended). */
  pythonPath: string;
}

const DEFAULTS: AppSettings = {
  activityBarPosition: "right",
  theme: "default-dark",
  iconPack: "default",
  lastOpenedPath: null,
  activityPanelOpen: false,
  activityPanelWidth: 240,
  whisperModel: "large-v3-turbo",
  diarizeEnabled: false,
  pythonPath: "",
};

interface SettingsStore {
  settings: AppSettings;
  settingsPath: string | null;
  isReady: boolean;
  initSettings: () => Promise<void>;
  updateSettings: (patch: Partial<AppSettings>) => Promise<void>;
}

export const useSettingsStore = create<SettingsStore>((set, get) => ({
  settings: DEFAULTS,
  settingsPath: null,
  isReady: false,

  initSettings: async () => {
    try {
      const settingsPath = await invoke<string>("get_settings_path");
      const raw = await readTextFile(settingsPath);
      const settings: AppSettings = { ...DEFAULTS, ...JSON.parse(raw) };
      set({ settings, settingsPath, isReady: true });
    } catch (err) {
      console.error("[SettingsStore] Failed to initialize settings:", err);
      set({ settings: DEFAULTS, isReady: true });
    }
  },

  updateSettings: async (patch) => {
    const { settings, settingsPath } = get();
    const next = { ...settings, ...patch };
    set({ settings: next });
    if (!settingsPath) return;
    try {
      await writeTextFile(settingsPath, JSON.stringify(next, null, 2));
    } catch (err) {
      console.error("[SettingsStore] Failed to persist settings:", err);
    }
  },
}));
