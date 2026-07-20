import { create } from "zustand";
import { Model, Actions } from "flexlayout-react";
import { readTextFile, writeTextFile } from "@tauri-apps/plugin-fs";
import { invoke } from "@tauri-apps/api/core";
import { useSettingsStore } from "./settingsStore";
import defaultLayoutJson from "../assets/defaultLayout.json";

interface LayoutStore {
  model: Model | null;
  layoutPath: string | null;
  isReady: boolean;
  initLayout: () => Promise<void>;
  persistLayout: () => Promise<void>;
  toggleSidebarPanel: () => void;
  toggleActivityPanel: () => void;
  resetLayout: () => Promise<void>;
  moveActivityBarTo: (position: "left" | "right") => void;
}

export const useLayoutStore = create<LayoutStore>((set, get) => ({
  model: null,
  layoutPath: null,
  isReady: false,

  initLayout: async () => {
    try {
      const layoutPath = await invoke<string>("get_layout_path");
      const raw = await readTextFile(layoutPath);
      const json = JSON.parse(raw);

      // Patch global flags
      json.global = {
        ...json.global,
        tabEnableDrag: true,
        tabSetEnableDrop: true,
        tabSetEnableDivide: true,
        tabEnablePopout: true,
        tabSetEnableTabScrollbar: true,
      };

      // Heal borders: remove stale tabs that are now custom components,
      // enforce minSize, drop empty borders
      for (const border of json.borders ?? []) {
        border.minSize = 150;
        if (typeof border.size === "number" && border.size < 150) {
          border.size = 240;
        }
        if (Array.isArray(border.children)) {
          border.children = border.children.filter(
            (c: { id: string }) =>
              c.id !== "timeline-panel" && c.id !== "activity-panel",
          );
        }
      }
      // Drop borders that ended up with no children
      json.borders = (json.borders ?? []).filter(
        (b: { children?: unknown[] }) =>
          Array.isArray(b.children) && b.children.length > 0,
      );

      const model = Model.fromJson(json);
      set({ model, layoutPath, isReady: true });
    } catch (err) {
      console.error("[LayoutStore] Failed to initialize layout:", err);
    }
  },

  persistLayout: async () => {
    const { model, layoutPath } = get();
    if (!model || !layoutPath) return;
    try {
      await writeTextFile(layoutPath, JSON.stringify(model.toJson(), null, 2));
    } catch (err) {
      console.error("[LayoutStore] Failed to persist layout:", err);
    }
  },

  toggleSidebarPanel: () => {
    const { model } = get();
    if (!model) return;
    for (const border of model.getBorderSet().getBorders()) {
      if (!border.getChildren().some((c) => c.getId() === "sidebar-panel")) continue;
      const isOpen = border.getSelected() !== -1;
      model.doAction(
        Actions.updateNodeAttributes(border.getId(), { selected: isOpen ? -1 : 0 }),
      );
      get().persistLayout();
      return;
    }
  },

  // Activity panel is now a custom component — just toggle the settings flag.
  toggleActivityPanel: () => {
    const s = useSettingsStore.getState();
    s.updateSettings({ activityPanelOpen: !s.settings.activityPanelOpen });
  },

  resetLayout: async () => {
    const { layoutPath } = get();
    const json = JSON.parse(JSON.stringify(defaultLayoutJson));
    json.global = {
      ...json.global,
      tabEnableDrag: true,
      tabSetEnableDrop: true,
      tabSetEnableDivide: true,
      tabEnablePopout: true,
      tabSetEnableTabScrollbar: true,
    };
    const model = Model.fromJson(json);
    set({ model });
    if (layoutPath) {
      try {
        await writeTextFile(layoutPath, JSON.stringify(model.toJson(), null, 2));
      } catch (err) {
        console.error("[LayoutStore] Failed to persist reset layout:", err);
      }
    }
  },

  // Only updates the position setting — the ActivityBar strip and ActivitySidebar
  // both read activityBarPosition from settings and rerender automatically.
  moveActivityBarTo: (position) => {
    useSettingsStore.getState().updateSettings({ activityBarPosition: position });
  },
}));
