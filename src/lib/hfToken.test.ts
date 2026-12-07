import { beforeEach, describe, expect, it } from "vitest";
import { callsTo, mockCommands, resetInvoke } from "../test/tauri";
import { clearHfToken, hfTokenStatus, setHfToken } from "./hfToken";
import { useHfTokenStore } from "../store/hfTokenStore";

beforeEach(() => {
  resetInvoke();
  useHfTokenStore.setState({ hasToken: null });
});

/** Fake keychain: the commands Rust exposes, and nothing that returns the token. */
function fakeKeychain() {
  let token: string | null = null;
  mockCommands({
    hf_token_status: () => token !== null,
    hf_token_set: ({ value }) => {
      if (!String(value).trim()) throw new Error("Token is empty");
      token = String(value).trim();
    },
    hf_token_clear: () => {
      token = null;
    },
  });
}

describe("hf token wrappers", () => {
  it("pass the argument names the Rust commands expect", async () => {
    fakeKeychain();
    expect(await hfTokenStatus()).toBe(false);
    await setHfToken("hf_abc");
    expect(callsTo("hf_token_set")).toEqual([{ value: "hf_abc" }]);
    expect(await hfTokenStatus()).toBe(true);
    await clearHfToken();
    expect(await hfTokenStatus()).toBe(false);
  });
});

describe("useHfTokenStore", () => {
  it("tracks only whether a token is stored", async () => {
    fakeKeychain();
    const s = useHfTokenStore.getState();
    await s.load();
    expect(useHfTokenStore.getState().hasToken).toBe(false);
    await s.save("hf_abc");
    expect(useHfTokenStore.getState()).not.toHaveProperty("token");
    expect(useHfTokenStore.getState().hasToken).toBe(true);
    await s.clear();
    expect(useHfTokenStore.getState().hasToken).toBe(false);
  });

  it("keeps its state when saving fails", async () => {
    fakeKeychain();
    await useHfTokenStore.getState().load();
    await expect(useHfTokenStore.getState().save("  ")).rejects.toThrow("Token is empty");
    expect(useHfTokenStore.getState().hasToken).toBe(false);
  });
});
