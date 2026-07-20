import { useEffect } from "react";
import { readTextFile } from "@tauri-apps/plugin-fs";
import { invoke } from "@tauri-apps/api/core";
import { executeCommand } from "../commands/commandRegistry";

interface KeyBinding {
  key: string;
  mac?: string;
  command: string;
}

function normalizeKeyEvent(e: KeyboardEvent, isMac: boolean): string {
  const mod = isMac ? e.metaKey : e.ctrlKey;
  const parts: string[] = [];
  if (mod) parts.push(isMac ? "cmd" : "ctrl");
  if (e.shiftKey) parts.push("shift");
  if (e.altKey) parts.push("alt");
  parts.push(e.key.toLowerCase());
  return parts.join("+");
}

export function useCommands(): void {
  useEffect(() => {
    let removeListener: (() => void) | null = null;

    async function setup() {
      const [keybindingsPath, platform] = await Promise.all([
        invoke<string>("get_keybindings_path"),
        invoke<string>("get_platform"),
      ]);

      const raw = await readTextFile(keybindingsPath);
      const bindings: KeyBinding[] = JSON.parse(raw);
      const isMac = platform === "macos";

      const keyMap = new Map<string, string>();
      for (const binding of bindings) {
        const key = isMac ? (binding.mac ?? binding.key) : binding.key;
        if (key) keyMap.set(key, binding.command);
      }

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
