import defaultBindings from "../../src-tauri/src/default_keybindings.json";

export interface KeyBinding {
  key: string;
  mac?: string;
  command: string;
}

/** The bindings Rust seeds into `keybindings.json` on first run. */
export const DEFAULT_KEYBINDINGS: readonly KeyBinding[] = defaultBindings;

/**
 * `keybindings.json` is seeded once, so commands added later (e.g.
 * `search.files`) are missing from existing files. Adds every default whose
 * command the user file does not mention. User bindings come last, so a user
 * binding wins when both use the same key. The file itself is not changed.
 */
export function mergeKeybindings(user: readonly KeyBinding[], defaults: readonly KeyBinding[]): KeyBinding[] {
  const userCommands = new Set(user.map((b) => b.command));
  return [...defaults.filter((b) => !userCommands.has(b.command)), ...user];
}

/** Key combo → command id for this platform; later bindings override earlier ones. */
export function buildKeyMap(bindings: readonly KeyBinding[], isMac: boolean): Map<string, string> {
  const keyMap = new Map<string, string>();
  for (const binding of bindings) {
    const key = isMac ? (binding.mac ?? binding.key) : binding.key;
    if (key) keyMap.set(key, binding.command);
  }
  return keyMap;
}

export function normalizeKeyEvent(
  e: Pick<KeyboardEvent, "metaKey" | "ctrlKey" | "shiftKey" | "altKey" | "key">,
  isMac: boolean,
): string {
  const mod = isMac ? e.metaKey : e.ctrlKey;
  const parts: string[] = [];
  if (mod) parts.push(isMac ? "cmd" : "ctrl");
  if (e.shiftKey) parts.push("shift");
  if (e.altKey) parts.push("alt");
  parts.push(e.key.toLowerCase());
  return parts.join("+");
}
