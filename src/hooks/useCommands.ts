import { useEffect } from "react";
import { readTextFile } from "@tauri-apps/plugin-fs";
import { invoke } from "@tauri-apps/api/core";
import { executeCommand } from "../commands/commandRegistry";
import {
  buildKeyMap,
  DEFAULT_KEYBINDINGS,
  mergeKeybindings,
  normalizeKeyEvent,
  type KeyBinding,
} from "../lib/keybindings";

export function useCommands(): void {
  useEffect(() => {
    let removeListener: (() => void) | null = null;

    async function setup() {
      const [keybindingsPath, platform] = await Promise.all([
        invoke<string>("get_keybindings_path"),
        invoke<string>("get_platform"),
      ]);

      const raw = await readTextFile(keybindingsPath);
      const userBindings: KeyBinding[] = JSON.parse(raw);
      const isMac = platform === "macos";
      const keyMap = buildKeyMap(mergeKeybindings(userBindings, DEFAULT_KEYBINDINGS), isMac);

      const handler = (e: KeyboardEvent) => {
        const combo = normalizeKeyEvent(e, isMac);
        const commandId = keyMap.get(combo);
        if (commandId) {
          e.preventDefault();
          executeCommand(commandId);
        }
      };

      document.addEventListener("keydown", handler);
      removeListener = () => document.removeEventListener("keydown", handler);
    }

    setup().catch((err) =>
      console.error("[useCommands] Failed to load keybindings:", err)
    );

    return () => removeListener?.();
  }, []);
}
