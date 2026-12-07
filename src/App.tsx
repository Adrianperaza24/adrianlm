import { useEffect } from "react";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { invoke } from "@tauri-apps/api/core";
import { Menu, Submenu, MenuItem, PredefinedMenuItem } from "@tauri-apps/api/menu";
import { Actions, DockLocation } from "flexlayout-react";
import { useLayoutStore } from "./store/layoutStore";
import { useSettingsStore } from "./store/settingsStore";
import { useFileSystemStore } from "./store/fileSystemStore";
import { useFloatingPanelStore } from "./store/floatingPanelStore";
import { useActivityViewStore } from "./store/activityViewStore";
import { useLlmProviderStore } from "./store/llmProviderStore";
import { newConversationId } from "./store/assistantStore";
import { trackSelection } from "./store/selectionStore";
import { registerCommand, executeCommand } from "./commands/commandRegistry";
import { useCommands } from "./hooks/useCommands";
import { LayoutEngine } from "./components/layout/LayoutEngine";
import { ActivitySidebar } from "./components/layout/ActivitySidebar";
import { FloatingPanel } from "./components/layout/FloatingPanel";
import { Titlebar } from "./components/chrome/Titlebar";
import { StatusBar } from "./components/chrome/StatusBar";
import { ActivityBar } from "./components/chrome/ActivityBar";
import { LlmProvidersDialog } from "./components/settings/LlmProvidersDialog";

async function setupNativeMenu() {
  try {
    const menu = await Menu.new({
      items: [
        await Submenu.new({
          text: "File",
          items: [
            await MenuItem.new({ text: "New Tab", accelerator: "CmdOrCtrl+N", action: () => executeCommand("layout.newTab") }),
            await MenuItem.new({ text: "Close Tab", accelerator: "CmdOrCtrl+W", action: () => executeCommand("layout.closeActiveTab") }),
            await PredefinedMenuItem.new({ item: "Separator" }),
            await MenuItem.new({ text: "New Assistant Chat", accelerator: "CmdOrCtrl+Shift+L", action: () => executeCommand("assistant.new") }),
            await MenuItem.new({ text: "AI Providers…", action: () => executeCommand("settings.aiProviders") }),
            await PredefinedMenuItem.new({ item: "Separator" }),
            await PredefinedMenuItem.new({ item: "Quit" }),
          ],
        }),
        await Submenu.new({
          text: "View",
          items: [
            await MenuItem.new({ text: "Toggle Sidebar", accelerator: "CmdOrCtrl+B", action: () => executeCommand("layout.toggleSidebar") }),
            await PredefinedMenuItem.new({ item: "Separator" }),
            await MenuItem.new({ text: "Reset Default Layout", action: () => executeCommand("layout.resetLayout") }),
          ],
        }),
      ],
    });
    await menu.setAsAppMenu();
  } catch (err) {
    console.error("[App] Failed to set up native menu:", err);
  }
}

function registerCommandHandlers() {
  registerCommand("layout.newTab", () => {
    const { model, persistLayout } = useLayoutStore.getState();
    if (!model) return;
    const activeTabset = model.getActiveTabset();
    if (!activeTabset) return;
    model.doAction(
      Actions.addNode(
        { type: "tab", name: "New Tab", component: "blank" },
        activeTabset.getId(),
        DockLocation.CENTER,
        -1
      )
    );
    persistLayout();
  });

  registerCommand("layout.closeActiveTab", () => {
    const { model, persistLayout } = useLayoutStore.getState();
    if (!model) return;
    const activeTabset = model.getActiveTabset();
    if (!activeTabset) return;
    const selected = activeTabset.getSelectedNode();
    if (selected) {
      model.doAction(Actions.deleteTab(selected.getId()));
      persistLayout();
    }
  });

  registerCommand("layout.toggleSidebar", () => {
    useLayoutStore.getState().toggleSidebarPanel();
  });

  registerCommand("layout.toggleActivity", () => {
    useLayoutStore.getState().toggleActivityPanel();
  });

  // Filename search (M2): open the activity panel on Search and focus the input.
  registerCommand("search.files", () => {
    const { settings, updateSettings } = useSettingsStore.getState();
    if (!settings.activityPanelOpen) updateSettings({ activityPanelOpen: true });
    useActivityViewStore.getState().focusSearch();
  });

  registerCommand("layout.resetLayout", () => {
    useLayoutStore.getState().resetLayout();
  });

  // Assistant tab (L3): new conversation in the active tabset.
  registerCommand("assistant.new", () => {
    const { model, persistLayout } = useLayoutStore.getState();
    if (!model) return;
    const tabset = model.getActiveTabset() ?? model.getFirstTabSet();
    if (!tabset) return;
    model.doAction(
      Actions.addNode(
        { type: "tab", name: "Assistant", component: "assistant", config: { conversationId: newConversationId() } },
        tabset.getId(),
        DockLocation.CENTER,
        -1,
      ),
    );
    persistLayout();
  });

  // AI provider settings (L2).
  registerCommand("settings.aiProviders", () => {
    useLlmProviderStore.getState().openDialog();
  });

  registerCommand("app.quit", () => {
    getCurrentWindow().close();
  });
}

export default function App() {
  const { initLayout, isReady: isLayoutReady } = useLayoutStore();
  const { initSettings, isReady: isSettingsReady, settings } = useSettingsStore();
  const floatingPanels = useFloatingPanelStore((s) => s.floatingPanels);

  useCommands();

  // Last selection in a note or transcript, for the assistant's "attach selection" (L4).
  useEffect(() => trackSelection(), []);

  useEffect(() => {
    registerCommandHandlers();
    Promise.all([
      initLayout(),
      initSettings().then(() => useFileSystemStore.getState().initFromSettings()),
      setupNativeMenu(),
      // On Windows/Linux: remove native decorations since we use a custom titlebar.
      // On macOS: titleBarStyle "Overlay" in tauri.conf.json keeps traffic lights,
      // so we must NOT call setDecorations(false) there.
      invoke<string>("get_platform").then((p) => {
        if (p !== "macos") {
          getCurrentWindow().setDecorations(false);
        }
      }),
    ]);
  }, []);

  // DOM Sync
  useEffect(() => {
    if (isSettingsReady) {
      document.documentElement.setAttribute("data-theme", settings.theme);
    }
  }, [isSettingsReady, settings.theme]);

  if (!isLayoutReady || !isSettingsReady) {
    return (
      <div className="flex h-screen w-screen items-center justify-center bg-base text-secondary text-sm">
        Initializing...
      </div>
    );
  }

  const activityBar = <ActivityBar />;

  return (
    <div className="flex h-screen w-screen flex-col bg-base overflow-hidden">
      <Titlebar />
      <div className="relative flex flex-1 overflow-hidden">
        <div className="flex h-full w-full flex-row">
          {settings.activityBarPosition === "left" && activityBar}
          {settings.activityBarPosition === "left" && <ActivitySidebar />}
          <LayoutEngine />
          {settings.activityBarPosition === "right" && <ActivitySidebar />}
          {settings.activityBarPosition === "right" && activityBar}
        </div>
        {floatingPanels.map((panel) => (
          <FloatingPanel key={panel.id} {...panel} />
        ))}
        <LlmProvidersDialog />
      </div>
      <StatusBar />
    </div>
  );
}
