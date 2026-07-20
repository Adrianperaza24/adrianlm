import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { useFileSystemStore, type FileNode } from "../../store/fileSystemStore";
import { useResizable } from "../../hooks/useResizable";
import { TreeNode } from "./TreeNode";
import { TimelineSection } from "./TimelinePanel";
import { TemplateMenu } from "./TemplateMenu";

const TIMELINE_MIN = 60;
const TIMELINE_MAX = 480;
const TIMELINE_DEFAULT = 180;

export function FilePanel() {
  const { rootPath, rootName, selectedPath, openFolder } = useFileSystemStore();
  const [rootChildren, setRootChildren] = useState<FileNode[] | null>(null);
  const [timelineOpen, setTimelineOpen] = useState(true);
  const [menuAnchor, setMenuAnchor] = useState<DOMRect | null>(null);
  const menuOpen = Boolean(menuAnchor);

  const { size: timelineHeight, handleMouseDown: handleTimelineDrag } = useResizable({
    initial: TIMELINE_DEFAULT,
    min: TIMELINE_MIN,
    max: TIMELINE_MAX,
    axis: "y",
    invert: true, // drag up = taller timeline
  });

  useEffect(() => {
    if (!rootPath) { setRootChildren(null); return; }
    invoke<FileNode[]>("read_dir", { path: rootPath })
      .then(setRootChildren)
      .catch((err) => {
        console.error("[FilePanel] Failed to read root dir:", err);
        setRootChildren([]);
      });
  }, [rootPath]);

  return (
    <div className="flex h-full flex-col bg-surface min-h-0">
      {/* Header */}
      <div className="flex items-center justify-between px-3 py-2 border-b border-subtle shrink-0">
        <span className="text-xs uppercase tracking-wider text-secondary font-medium truncate">
          {rootName ?? "Explorer"}
        </span>
        <div className="flex items-center gap-1">
          <button
            onClick={(e) => {
              if (menuOpen) {
                setMenuAnchor(null);
              } else {
                setMenuAnchor(e.currentTarget.getBoundingClientRect());
              }
            }}
            title="Create New"
            className="flex items-center justify-center w-5 h-5 rounded text-muted hover:text-primary hover:bg-hover"
          >
            <svg width="13" height="13" viewBox="0 0 13 13" fill="none" stroke="currentColor" strokeWidth="1.3">
              <path d="M6.5 1.5v10M1.5 6.5h10" />
            </svg>
          </button>
          <button
            onClick={openFolder}
            title="Open Folder"
            className="flex items-center justify-center w-5 h-5 rounded text-muted hover:text-primary hover:bg-hover"
          >
            <svg width="13" height="13" viewBox="0 0 13 13" fill="none" stroke="currentColor" strokeWidth="1.3">
              <path d="M1.5 4a.5.5 0 0 1 .5-.5h3.25l1 1.25H11a.5.5 0 0 1 .5.5v4.5a.5.5 0 0 1-.5.5H2a.5.5 0 0 1-.5-.5V4z" />
            </svg>
          </button>
        </div>
      </div>

      {/* File tree */}
      <div className="flex-1 overflow-y-auto py-1 min-h-0">
        {!rootPath && (
          <div className="flex flex-col items-center justify-center h-full gap-3 px-4">
            <p className="text-xs text-muted text-center leading-relaxed">No folder opened</p>
            <button
              onClick={openFolder}
              className="text-xs px-3 py-1.5 rounded border border-subtle text-secondary hover:text-primary hover:bg-hover"
            >
              Open Folder
            </button>
          </div>
        )}
        {rootPath && rootChildren === null && (
          <div className="text-xs text-muted px-3 py-2">Loading…</div>
        )}
        {rootPath && rootChildren !== null && rootChildren.length === 0 && (
          <div className="text-xs text-muted px-3 py-2">Folder is empty</div>
        )}
        {rootPath && rootChildren !== null && rootChildren.length > 0 &&
          rootChildren.map((node) => <TreeNode key={node.path} node={node} />)
        }
      </div>

      {/* Timeline drag handle — only visible when timeline is open */}
      {timelineOpen && (
        <div
          className="shrink-0 h-1 cursor-ns-resize hover:bg-accent/40 transition-colors border-t border-subtle"
          onMouseDown={handleTimelineDrag}
        />
      )}

      {/* Timeline section */}
      <TimelineSection
        selectedPath={selectedPath}
        isOpen={timelineOpen}
        onToggle={() => setTimelineOpen((v) => !v)}
        height={timelineOpen ? timelineHeight : undefined}
      />
      <TemplateMenu
        isOpen={menuOpen}
        anchorRect={menuAnchor}
        onClose={() => setMenuAnchor(null)}
      />
    </div>
  );
}
