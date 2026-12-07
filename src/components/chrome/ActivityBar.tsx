import { useSettingsStore } from "../../store/settingsStore";
import { useLayoutStore } from "../../store/layoutStore";
import { useActivityViewStore, type ActivityView } from "../../store/activityViewStore";
import { executeCommand } from "../../commands/commandRegistry";

export function ActivityBar() {
  const { settings, updateSettings } = useSettingsStore();
  const { activityBarPosition: position, activityPanelOpen } = settings;
  const moveActivityBarTo = useLayoutStore((s) => s.moveActivityBarTo);
  const { view, show, focusSearch } = useActivityViewStore();

  // Clicking the active view's button closes the panel; any other opens it on that view.
  const toggleView = (target: ActivityView) => {
    if (activityPanelOpen && view === target) {
      updateSettings({ activityPanelOpen: false });
      return;
    }
    if (!activityPanelOpen) updateSettings({ activityPanelOpen: true });
    if (target === "search") focusSearch();
    else show(target);
  };

  const borderClass =
    position === "left" ? "border-r border-subtle" : "border-l border-subtle";

  const btnClass = (active: boolean) =>
    `flex h-9 w-9 items-center justify-center rounded transition-colors ${
      active
        ? "text-primary bg-hover"
        : "text-secondary hover:bg-hover hover:text-primary"
    }`;

  return (
    <div
      className={`flex w-12 shrink-0 flex-col items-center justify-between bg-base py-2 ${borderClass}`}
    >
      <div className="flex flex-col items-center gap-1">
        {/* Explorer toggle */}
        <button
          onClick={() => toggleView("files")}
          title="Explorer"
          className={btnClass(activityPanelOpen && view === "files")}
        >
          <svg width="18" height="18" viewBox="0 0 18 18" fill="none" stroke="currentColor" strokeWidth="1.3">
            <path d="M4 2h7l4 4v10a1 1 0 0 1-1 1H4a1 1 0 0 1-1-1V3a1 1 0 0 1 1-1z" />
            <path d="M11 2v4h4" strokeLinecap="round" strokeLinejoin="round" />
            <line x1="6" y1="9" x2="12" y2="9" strokeLinecap="round" />
            <line x1="6" y1="12" x2="10" y2="12" strokeLinecap="round" />
          </svg>
        </button>

        {/* Filename search (Cmd+P) */}
        <button
          onClick={() => toggleView("search")}
          title="Search files (⌘P)"
          className={btnClass(activityPanelOpen && view === "search")}
        >
          <svg width="18" height="18" viewBox="0 0 18 18" fill="none" stroke="currentColor" strokeWidth="1.3">
            <circle cx="7.5" cy="7.5" r="4.5" />
            <line x1="11" y1="11" x2="15" y2="15" strokeLinecap="round" />
          </svg>
        </button>
      </div>

      {/* AI providers + sidebar position toggle */}
      <div className="flex flex-col items-center gap-1 pb-1">
        <button
          onClick={() => executeCommand("settings.aiProviders")}
          title="AI Providers"
          className={btnClass(false)}
        >
          <svg width="18" height="18" viewBox="0 0 18 18" fill="none" stroke="currentColor" strokeWidth="1.3">
            <circle cx="9" cy="9" r="2.5" />
            <path
              d="M9 1.8v2M9 14.2v2M1.8 9h2M14.2 9h2M3.9 3.9l1.4 1.4M12.7 12.7l1.4 1.4M3.9 14.1l1.4-1.4M12.7 5.3l1.4-1.4"
              strokeLinecap="round"
            />
          </svg>
        </button>
        <button
          onClick={() => moveActivityBarTo(position === "left" ? "right" : "left")}
          title={`Move activity bar to ${position === "left" ? "right" : "left"}`}
          className="flex h-7 w-7 items-center justify-center rounded text-muted hover:bg-hover hover:text-primary"
        >
          <svg width="12" height="12" viewBox="0 0 12 12" fill="none" stroke="currentColor" strokeWidth="1.2">
            {position === "right" ? (
              <>
                <line x1="10" y1="6" x2="2" y2="6" />
                <polyline points="5,3 2,6 5,9" />
              </>
            ) : (
              <>
                <line x1="2" y1="6" x2="10" y2="6" />
                <polyline points="7,3 10,6 7,9" />
              </>
            )}
          </svg>
        </button>
      </div>
    </div>
  );
}
