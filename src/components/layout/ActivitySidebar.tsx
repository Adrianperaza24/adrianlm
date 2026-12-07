import { useResizable } from "../../hooks/useResizable";
import { useSettingsStore } from "../../store/settingsStore";
import { useActivityViewStore } from "../../store/activityViewStore";
import { FilePanel } from "./FilePanel";
import { SearchPanel } from "./SearchPanel";

export function ActivitySidebar() {
  const { settings, updateSettings } = useSettingsStore();
  const { activityBarPosition: position, activityPanelOpen, activityPanelWidth } = settings;
  const view = useActivityViewStore((s) => s.view);

  const { size: width, handleMouseDown } = useResizable({
    initial: activityPanelWidth,
    min: 150,
    max: 600,
    axis: "x",
    // Right-side panel: dragging left (toward 0) widens the panel
    invert: position === "right",
    onResizeEnd: (w) => updateSettings({ activityPanelWidth: w }),
  });

  if (!activityPanelOpen) return null;

  const borderClass =
    position === "right" ? "border-l border-subtle" : "border-r border-subtle";

  // Resize handle sits on the inner edge (the edge touching the main layout)
  const handleStyle: React.CSSProperties =
    position === "right" ? { left: 0 } : { right: 0 };

  return (
    <div
      className={`relative shrink-0 overflow-hidden ${borderClass}`}
      style={{ width }}
    >
      {/* Drag handle — 4px wide, full height, on the edge facing the editor */}
      <div
        className="absolute top-0 bottom-0 w-1 z-10 cursor-ew-resize hover:bg-accent/40 transition-colors"
        style={handleStyle}
        onMouseDown={handleMouseDown}
      />
      {/* Both panels stay mounted so the explorer keeps its expanded folders. */}
      <div className={`h-full w-full overflow-hidden ${view === "files" ? "" : "hidden"}`}>
        <FilePanel />
      </div>
      <div className={`h-full w-full overflow-hidden ${view === "search" ? "" : "hidden"}`}>
        <SearchPanel visible={view === "search"} />
      </div>
    </div>
  );
}
