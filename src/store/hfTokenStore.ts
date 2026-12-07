import { create } from "zustand";
import { clearHfToken, hfTokenStatus, setHfToken } from "../lib/hfToken";

/** Whether a Hugging Face token is in the keychain. `null` until loaded. */
interface HfTokenStore {
  hasToken: boolean | null;
  load: () => Promise<void>;
  save: (value: string) => Promise<void>;
  clear: () => Promise<void>;
}

export const useHfTokenStore = create<HfTokenStore>((set) => ({
  hasToken: null,

  load: async () => {
    set({ hasToken: await hfTokenStatus() });
  },

  save: async (value) => {
    await setHfToken(value);
    set({ hasToken: await hfTokenStatus() });
  },

  clear: async () => {
    await clearHfToken();
    set({ hasToken: await hfTokenStatus() });
  },
}));
