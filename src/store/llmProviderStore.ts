import { create } from "zustand";
import {
  deleteProvider,
  listProviders,
  saveProvider,
  type KeyUpdate,
  type ProviderConfig,
  type ProviderInput,
  type SaveResult,
} from "../lib/llm";

/**
 * Mirror of the Rust-owned provider list (D1: Rust is the sole mutator).
 * Every change goes through a command and the store takes Rust's answer.
 */
interface LlmProviderStore {
  providers: ProviderConfig[];
  loaded: boolean;
  /** AI Providers settings dialog. */
  dialogOpen: boolean;
  load: () => Promise<void>;
  save: (input: ProviderInput, key: KeyUpdate) => Promise<SaveResult>;
  remove: (id: string) => Promise<void>;
  openDialog: () => void;
  closeDialog: () => void;
}

export const useLlmProviderStore = create<LlmProviderStore>((set) => ({
  providers: [],
  loaded: false,
  dialogOpen: false,

  load: async () => {
    const providers = await listProviders();
    set({ providers, loaded: true });
  },

  save: async (input, key) => {
    const result = await saveProvider(input, key);
    set({ providers: await listProviders() });
    return result;
  },

  remove: async (id) => {
    try {
      await deleteProvider(id);
    } finally {
      // Rust may have removed the provider even if deleting its key failed.
      set({ providers: await listProviders() });
    }
  },

  openDialog: () => set({ dialogOpen: true }),
  closeDialog: () => set({ dialogOpen: false }),
}));
