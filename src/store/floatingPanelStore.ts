import { create } from "zustand";

export interface FloatingPanelState {
  id: string;
  title: string;
  component: string;
  x: number;
  y: number;
  width: number;
  height: number;
}

interface FloatingPanelStore {
  floatingPanels: FloatingPanelState[];
  addFloatingPanel: (panel: FloatingPanelState) => void;
  removeFloatingPanel: (id: string) => void;
  updatePanel: (id: string, patch: Partial<Omit<FloatingPanelState, "id">>) => void;
}

export const useFloatingPanelStore = create<FloatingPanelStore>((set) => ({
  floatingPanels: [],

  addFloatingPanel: (panel) =>
    set((state) => ({ floatingPanels: [...state.floatingPanels, panel] })),

  removeFloatingPanel: (id) =>
    set((state) => ({
      floatingPanels: state.floatingPanels.filter((p) => p.id !== id),
    })),

  updatePanel: (id, patch) =>
    set((state) => ({
      floatingPanels: state.floatingPanels.map((p) =>
        p.id === id ? { ...p, ...patch } : p
      ),
    })),
}));
