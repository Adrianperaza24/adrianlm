import { useState, useEffect, useRef } from "react";
import { executeCommand } from "../../commands/commandRegistry";

interface MenuAction {
  type: "action";
  label: string;
  commandId: string;
  shortcut?: string;
}
interface MenuSeparator {
  type: "separator";
}
type MenuEntry = MenuAction | MenuSeparator;

interface MenuDef {
  label: string;
  items: MenuEntry[];
}

const MENUS: MenuDef[] = [
  {
    label: "File",
    items: [
      { type: "action", label: "New Tab", commandId: "layout.newTab", shortcut: "⌘N" },
      { type: "action", label: "Close Tab", commandId: "layout.closeActiveTab", shortcut: "⌘W" },
      { type: "separator" },
      { type: "action", label: "New Assistant Chat", commandId: "assistant.new", shortcut: "⇧⌘L" },
      { type: "action", label: "AI Providers…", commandId: "settings.aiProviders" },
      { type: "separator" },
      { type: "action", label: "Quit", commandId: "app.quit" },
    ],
  },
  {
    label: "View",
    items: [
      { type: "action", label: "Toggle Sidebar", commandId: "layout.toggleSidebar", shortcut: "⌘B" },
      { type: "separator" },
      { type: "action", label: "Reset Default Layout", commandId: "layout.resetLayout" },
    ],
  },
];

export function MenuBar() {
  const [openMenu, setOpenMenu] = useState<string | null>(null);
  const ref = useRef<HTMLDivElement>(null);

  useEffect(() => {
    if (!openMenu) return;
    const handler = (e: MouseEvent) => {
      if (ref.current && !ref.current.contains(e.target as Node)) {
        setOpenMenu(null);
      }
    };
    document.addEventListener("mousedown", handler);
    return () => document.removeEventListener("mousedown", handler);
  }, [openMenu]);

  return (
    <div ref={ref} className="flex items-center">
      {MENUS.map((menu) => (
        <div key={menu.label} className="relative">
          <button
            onMouseDown={() =>
              setOpenMenu(openMenu === menu.label ? null : menu.label)
            }
            className={`px-2.5 py-1 text-xs rounded select-none transition-colors ${
              openMenu === menu.label
                ? "bg-hover text-primary"
                : "text-secondary hover:text-primary hover:bg-hover"
            }`}
          >
            {menu.label}
          </button>

          {openMenu === menu.label && (
            <div className="absolute left-0 top-full z-50 mt-0.5 min-w-44 rounded border border-color bg-overlay py-1 shadow-xl">
              {menu.items.map((item, i) =>
                item.type === "separator" ? (
                  <div key={i} className="my-1 border-t border-color" />
                ) : (
                  <button
                    key={item.commandId}
                    onMouseDown={() => {
                      setOpenMenu(null);
                      executeCommand(item.commandId);
                    }}
                    className="flex w-full items-center justify-between px-3 py-1 text-xs text-primary hover:bg-hover hover:text-primary"
                  >
                    <span>{item.label}</span>
                    {item.shortcut && (
                      <span className="ml-6 text-muted">{item.shortcut}</span>
                    )}
                  </button>
                )
              )}
            </div>
          )}
        </div>
      ))}
    </div>
  );
}
