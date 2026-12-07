import { describe, expect, it } from "vitest";
import { buildKeyMap, DEFAULT_KEYBINDINGS, mergeKeybindings, normalizeKeyEvent } from "./keybindings";

describe("DEFAULT_KEYBINDINGS", () => {
  it("binds Cmd/Ctrl+P to filename search", () => {
    expect(DEFAULT_KEYBINDINGS).toContainEqual({ key: "ctrl+p", mac: "cmd+p", command: "search.files" });
  });
});

describe("mergeKeybindings", () => {
  const defaults = [
    { key: "ctrl+b", mac: "cmd+b", command: "layout.toggleSidebar" },
    { key: "ctrl+p", mac: "cmd+p", command: "search.files" },
  ];

  it("adds defaults for commands the user file does not mention", () => {
    const user = [{ key: "ctrl+b", mac: "cmd+b", command: "layout.toggleSidebar" }];
    const keyMap = buildKeyMap(mergeKeybindings(user, defaults), true);
    expect(keyMap.get("cmd+p")).toBe("search.files");
    expect(keyMap.get("cmd+b")).toBe("layout.toggleSidebar");
  });

  it("keeps a user rebinding of a default command", () => {
    const user = [{ key: "ctrl+shift+o", mac: "cmd+shift+o", command: "search.files" }];
    const keyMap = buildKeyMap(mergeKeybindings(user, defaults), true);
    expect(keyMap.get("cmd+shift+o")).toBe("search.files");
    expect(keyMap.has("cmd+p")).toBe(false);
  });

  it("lets a user binding win on the same key", () => {
    const user = [{ key: "ctrl+p", mac: "cmd+p", command: "app.print" }];
    const keyMap = buildKeyMap(mergeKeybindings(user, defaults), true);
    expect(keyMap.get("cmd+p")).toBe("app.print");
  });
});

describe("buildKeyMap / normalizeKeyEvent", () => {
  const bindings = [{ key: "ctrl+p", mac: "cmd+p", command: "search.files" }];
  const ev = (key: string, mods: Partial<Record<"metaKey" | "ctrlKey" | "shiftKey" | "altKey", boolean>> = {}) => ({
    key,
    metaKey: false,
    ctrlKey: false,
    shiftKey: false,
    altKey: false,
    ...mods,
  });

  it.each([
    [true, ev("p", { metaKey: true }), "cmd+p", "search.files"],
    [true, ev("P", { metaKey: true }), "cmd+p", "search.files"],
    [true, ev("p", { ctrlKey: true }), "p", undefined], // Ctrl is not the mod key on macOS
    [false, ev("p", { ctrlKey: true }), "ctrl+p", "search.files"],
    [false, ev("p", { ctrlKey: true, shiftKey: true }), "ctrl+shift+p", undefined],
  ])("mac=%s %j → %s → %s", (isMac, e, combo, command) => {
    expect(normalizeKeyEvent(e, isMac)).toBe(combo);
    expect(buildKeyMap(bindings, isMac).get(combo)).toBe(command);
  });
});
