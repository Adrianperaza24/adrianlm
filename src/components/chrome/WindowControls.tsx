import { useState, useEffect } from "react";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { invoke } from "@tauri-apps/api/core";

export function WindowControls() {
  const [platform, setPlatform] = useState<string>("macos");
  const [isMaximized, setIsMaximized] = useState(false);
  const win = getCurrentWindow();

  useEffect(() => {
    invoke<string>("get_platform").then(setPlatform);
    win.isMaximized().then(setIsMaximized);

    const unlisten = win.onResized(async () => {
      setIsMaximized(await win.isMaximized());
    });
    return () => {
      unlisten.then((fn) => fn());
    };
  }, []);

  // macOS uses native traffic lights
  if (platform === "macos") return null;

  return (
    <div className="flex items-center">
      <button
        onClick={() => win.minimize()}
        className="flex h-9 w-10 items-center justify-center text-secondary hover:bg-hover hover:text-primary"
        title="Minimize"
      >
        <svg width="10" height="1" viewBox="0 0 10 1" fill="currentColor">
          <rect width="10" height="1" />
        </svg>
      </button>
      <button
        onClick={() => win.toggleMaximize()}
        className="flex h-9 w-10 items-center justify-center text-secondary hover:bg-hover hover:text-primary"
        title={isMaximized ? "Restore" : "Maximize"}
      >
        {isMaximized ? (
          <svg width="10" height="10" viewBox="0 0 10 10" fill="currentColor">
            <rect x="2" y="0" width="8" height="8" />
            <path d="M0 2v8h8" />
          </svg>
        ) : (
          <svg width="10" height="10" viewBox="0 0 10 10" fill="currentColor">
            <rect x="0" y="0" width="10" height="10" />
          </svg>
        )}
      </button>
      <button
        onClick={() => win.close()}
        className="flex h-9 w-10 items-center justify-center text-secondary hover:bg-red-600 hover:text-white"
        title="Close"
      >
        <svg
          width="10"
          height="10"
          viewBox="0 0 10 10"
          fill="none"
          stroke="currentColor"
          strokeWidth="1.2"
        >
          <line x1="0" y1="0" x2="10" y2="10" />
          <line x1="10" y1="0" x2="0" y2="10" />
        </svg>
      </button>
    </div>
  );
}
