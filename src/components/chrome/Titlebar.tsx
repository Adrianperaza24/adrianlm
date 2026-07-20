import { useState, useEffect } from "react";
import { invoke } from "@tauri-apps/api/core";
import { MenuBar } from "./MenuBar";
import { WindowControls } from "./WindowControls";
import { executeCommand } from "../../commands/commandRegistry";
import { useLayoutStore } from "../../store/layoutStore";
import { useSettingsStore } from "../../store/settingsStore";
import { ICON_PACKS } from "../../assets/iconPacks";
import { Actions, DockLocation } from "flexlayout-react";

function TitlebarLayoutButtons() {
  const [dropdownOpen, setDropdownOpen] = useState(false);
  const model = useLayoutStore((s) => s.model);
  const { activityBarPosition, activityPanelOpen } = useSettingsStore(
    (s) => s.settings,
  );

  let isSidebarOpen = false;
  const isActivityOpen = activityPanelOpen;

  if (model) {
    const borders = model.getBorderSet().getBorders();
    for (const border of borders) {
      if (border.getChildren().some((c) => c.getId() === "sidebar-panel")) {
        isSidebarOpen = border.getSelected() !== -1;
      }
    }
  }

  const splitHorizontal = () => {
    setDropdownOpen(false);
    if (!model) return;
    const activeTabset = model.getActiveTabset();
    if (!activeTabset) return;
    model.doAction(
      Actions.addNode(
        { type: "tab", name: "New Tab", component: "blank" },
        activeTabset.getId(),
        DockLocation.RIGHT,
        -1,
      ),
    );
    useLayoutStore.getState().persistLayout();
  };

  useEffect(() => {
    if (!dropdownOpen) return;
    const handler = () => setDropdownOpen(false);
    document.addEventListener("mousedown", handler);
    return () => document.removeEventListener("mousedown", handler);
  }, [dropdownOpen]);

  return (
    <div className="flex items-center gap-0.5 pr-1">
      {/* Toggle Sidebar */}
      <button
        onClick={() => executeCommand("layout.toggleSidebar")}
        title="Toggle Sidebar (⌘B)"
        className="flex h-7 w-7 items-center justify-center rounded text-secondary hover:bg-hover hover:text-primary"
      >
        <svg
          width="14"
          height="14"
          viewBox="0 0 14 14"
          fill="none"
          stroke="currentColor"
          strokeWidth="1.2"
        >
          <rect x="1" y="1" width="12" height="12" rx="1" />
          <line x1="10" y1="1" x2="10" y2="13" />
        </svg>
      </button>

      {/* Customize Layout */}
      <div className="relative">
        <button
          onMouseDown={(e) => {
            e.stopPropagation();
            setDropdownOpen((v) => !v);
          }}
          title="Customize Layout"
          className="flex h-7 w-7 items-center justify-center rounded text-secondary hover:bg-hover hover:text-primary"
        >
          <svg
            width="14"
            height="14"
            viewBox="0 0 14 14"
            fill="none"
            stroke="currentColor"
            strokeWidth="1.2"
          >
            <rect x="1" y="1" width="5" height="5" rx="0.5" />
            <rect x="8" y="1" width="5" height="5" rx="0.5" />
            <rect x="1" y="8" width="5" height="5" rx="0.5" />
            <rect x="8" y="8" width="5" height="5" rx="0.5" />
          </svg>
        </button>

        {dropdownOpen && (
          <div className="absolute right-0 top-full z-50 mt-0.5 min-w-56 rounded border border-color bg-overlay py-1 shadow-xl">
            <div className="px-3 py-1 text-[10px] font-bold uppercase tracking-wider text-muted">
              Theme
            </div>
            <button
              onMouseDown={(e) => {
                e.preventDefault();
                useSettingsStore
                  .getState()
                  .updateSettings({ theme: "default-dark" });
              }}
              className="flex w-full items-center px-3 py-1.5 text-xs text-primary hover:bg-hover hover:text-primary"
            >
              <span className="w-5 text-left">
                {useSettingsStore.getState().settings.theme === "default-dark"
                  ? "✓"
                  : ""}
              </span>
              Default Dark
            </button>
            <button
              onMouseDown={(e) => {
                e.preventDefault();
                useSettingsStore
                  .getState()
                  .updateSettings({ theme: "catppuccin-mocha" });
              }}
              className="flex w-full items-center px-3 py-1.5 text-xs text-primary hover:bg-hover hover:text-primary"
            >
              <span className="w-5 text-left">
                {useSettingsStore.getState().settings.theme ===
                "catppuccin-mocha"
                  ? "✓"
                  : ""}
              </span>
              Catppuccin Mocha
            </button>

            <div className="my-1 border-t border-color" />

            <div className="px-3 py-1 text-[10px] font-bold uppercase tracking-wider text-muted">
              Icon Pack
            </div>
            {ICON_PACKS.map((pack) => (
              <button
                key={pack.id}
                onMouseDown={(e) => {
                  e.preventDefault();
                  useSettingsStore.getState().updateSettings({ iconPack: pack.id });
                }}
                className="flex w-full items-center px-3 py-1.5 text-xs text-primary hover:bg-hover hover:text-primary"
              >
                <span className="w-5 text-left">
                  {useSettingsStore.getState().settings.iconPack === pack.id ? "✓" : ""}
                </span>
                {pack.name}
              </button>
            ))}

            <div className="my-1 border-t border-color" />

            <div className="px-3 py-1 text-[10px] font-bold uppercase tracking-wider text-muted">
              Customize Layout
            </div>

            <button
              onMouseDown={(e) => {
                e.preventDefault();
                executeCommand("layout.toggleSidebar");
              }}
              className="flex w-full items-center px-3 py-1.5 text-xs text-primary hover:bg-hover hover:text-primary"
            >
              <span className="w-5 text-left">{isSidebarOpen ? "✓" : ""}</span>
              Primary Side Bar
            </button>
            <button
              onMouseDown={(e) => {
                e.preventDefault();
                executeCommand("layout.toggleActivity");
              }}
              className="flex w-full items-center px-3 py-1.5 text-xs text-primary hover:bg-hover hover:text-primary"
            >
              <span className="w-5 text-left">{isActivityOpen ? "✓" : ""}</span>
              Activity Bar
            </button>

            <div className="my-1 border-t border-color" />

            <button
              onMouseDown={(e) => {
                e.preventDefault();
                useLayoutStore
                  .getState()
                  .moveActivityBarTo(
                    activityBarPosition === "left" ? "right" : "left",
                  );
              }}
              className="flex w-full items-center px-3 py-1.5 text-xs text-primary hover:bg-hover hover:text-primary"
            >
              <span className="w-5 text-left"></span>
              Move Activity Bar to{" "}
              {activityBarPosition === "left" ? "Right" : "Left"}
            </button>

            <div className="my-1 border-t border-color" />

            <button
              onMouseDown={splitHorizontal}
              className="flex w-full items-center px-3 py-1.5 text-xs text-primary hover:bg-hover hover:text-primary"
            >
              <span className="w-5 text-left"></span>
              Split Editor Right
            </button>
            <button
              onMouseDown={() => {
                setDropdownOpen(false);
                executeCommand("layout.resetLayout");
              }}
              className="flex w-full items-center px-3 py-1.5 text-xs text-primary hover:bg-hover hover:text-primary"
            >
              <span className="w-5 text-left"></span>
              Reset Default Layout
            </button>
          </div>
        )}
      </div>
    </div>
  );
}

export function Titlebar() {
  const [isMac, setIsMac] = useState(false);

  useEffect(() => {
    invoke<string>("get_platform").then((p) => setIsMac(p === "macos"));
  }, []);

  return (
    <div className="relative flex h-9 shrink-0 items-center border-b border-subtle bg-surface select-none">
      {/* macOS traffic light spacer */}
      {isMac && <div className="w-[72px] shrink-0" />}

      {/* App name */}
      <span className="hidden">AdrianLM</span>

      {/* In-window menu bar — shown on Windows/Linux only; macOS uses the native system menu bar */}
      {!isMac && <MenuBar />}

      {/* Drag region — center fill */}
      <div className="flex-1 h-full" data-tauri-drag-region />

      {/* Absolute centered text logo */}
      <span className="pointer-events-none absolute left-1/2 top-1/2 -translate-x-1/2 -translate-y-1/2 text-sm font-bold tracking-widest text-primary opacity-90">
        AdrianLM
      </span>

      {/* Layout buttons + window controls */}
      <TitlebarLayoutButtons />
      <WindowControls />
    </div>
  );
}
