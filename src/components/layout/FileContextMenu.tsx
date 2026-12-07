import { useState, useEffect, useRef } from "react";
import { createPortal } from "react-dom";
import { type TemplateEntry } from "../../lib/templateEngine";

export type ContextMenuAction =
  | { type: "open" }
  | { type: "new-file" }
  | { type: "new-folder" }
  | { type: "template"; template: TemplateEntry }
  | { type: "rename" }
  | { type: "duplicate" }
  | { type: "delete" }
  | { type: "reveal-in-finder" }
  | { type: "copy-path" }
  | { type: "copy-relative-path" }
  | { type: "seed-templates" }
  | { type: "mark-course" }
  | { type: "open-course-whiteboard" };

export interface TargetItem {
  path: string;
  name: string;
  isDir: boolean;
  /** Folder is already marked as a course. */
  isCourse?: boolean;
}

interface FileContextMenuProps {
  isOpen: boolean;
  position: { x: number; y: number } | null;
  target: TargetItem | null; // null represents workspace root background
  templates: TemplateEntry[];
  hasTemplatesFolder: boolean;
  onClose: () => void;
  onSelectAction: (action: ContextMenuAction) => void;
}

export function FileContextMenu({
  isOpen,
  position,
  target,
  templates,
  hasTemplatesFolder,
  onClose,
  onSelectAction,
}: FileContextMenuProps) {
  const menuRef = useRef<HTMLDivElement>(null);
  const [submenuOpen, setSubmenuOpen] = useState(false);

  useEffect(() => {
    setSubmenuOpen(false);
  }, [isOpen]);

  useEffect(() => {
    function handleClickOutside(e: MouseEvent) {
      if (menuRef.current && !menuRef.current.contains(e.target as Node)) {
        onClose();
      }
    }
    function handleKeyDown(e: KeyboardEvent) {
      if (e.key === "Escape") {
        onClose();
      }
    }
    if (isOpen) {
      document.addEventListener("mousedown", handleClickOutside);
      document.addEventListener("keydown", handleKeyDown);
    }
    return () => {
      document.removeEventListener("mousedown", handleClickOutside);
      document.removeEventListener("keydown", handleKeyDown);
    };
  }, [isOpen, onClose]);

  if (!isOpen || !position) return null;

  const isFolder = !target || target.isDir;
  const isRoot = !target;

  const menuWidth = 200;
  const menuHeight = isFolder ? (isRoot ? 300 : 330) : 210;

  let x = position.x;
  let y = position.y;

  if (x + menuWidth > window.innerWidth - 10) {
    x = Math.max(10, window.innerWidth - menuWidth - 10);
  }
  if (y + menuHeight > window.innerHeight - 10) {
    y = Math.max(10, window.innerHeight - menuHeight - 10);
  }

  const handleAction = (action: ContextMenuAction) => {
    onClose();
    onSelectAction(action);
  };

  const fileTemplates = templates.filter((t) => !t.isDir);
  const folderTemplates = templates.filter((t) => t.isDir);

  return createPortal(
    <div
      ref={menuRef}
      onContextMenu={(e) => e.preventDefault()}
      className="fixed z-50 bg-surface border border-subtle rounded shadow-xl py-1 text-xs text-secondary min-w-[200px] select-none"
      style={{ top: y, left: x }}
    >
      {/* File target: Open */}
      {!isFolder && (
        <button
          className="w-full px-3 py-1.5 text-left flex items-center gap-2 hover:bg-hover hover:text-primary transition-colors font-medium text-primary"
          onClick={() => handleAction({ type: "open" })}
        >
          <svg width="13" height="13" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.5">
            <path d="M2 3h12v10H2zM2 6h12" />
          </svg>
          Open
        </button>
      )}

      {/* Folder / Root: New File & New Folder */}
      {isFolder && (
        <>
          <button
            className="w-full px-3 py-1.5 text-left flex items-center gap-2 hover:bg-hover hover:text-primary transition-colors"
            onClick={() => handleAction({ type: "new-file" })}
          >
            <svg width="13" height="13" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.5">
              <path d="M3 2h7l4 4v8H3z" />
              <path d="M8 8v4M6 10h4" />
            </svg>
            New File...
          </button>
          <button
            className="w-full px-3 py-1.5 text-left flex items-center gap-2 hover:bg-hover hover:text-primary transition-colors"
            onClick={() => handleAction({ type: "new-folder" })}
          >
            <svg width="13" height="13" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.5">
              <path d="M2 4a1 1 0 0 1 1-1h3.5l1.5 2H13a1 1 0 0 1 1 1v6a1 1 0 0 1-1 1H3a1 1 0 0 1-1-1z" />
              <path d="M8 8v4M6 10h4" />
            </svg>
            New Folder...
          </button>

          {/* New from Template Submenu */}
          <div
            className="relative"
            onMouseEnter={() => setSubmenuOpen(true)}
            onMouseLeave={() => setSubmenuOpen(false)}
          >
            <button
              className="w-full px-3 py-1.5 text-left flex items-center justify-between hover:bg-hover hover:text-primary transition-colors text-accent"
              onClick={() => setSubmenuOpen((v) => !v)}
            >
              <span className="flex items-center gap-2">
                <svg width="13" height="13" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.5">
                  <path d="M4 2h8a1 1 0 0 1 1 1v10a1 1 0 0 1-1 1H4a1 1 0 0 1-1-1V3a1 1 0 0 1 1-1z" />
                  <path d="M6 5h4M6 8h4M6 11h2" />
                </svg>
                New from Template
              </span>
              <span className="text-[10px]">▶</span>
            </button>

            {submenuOpen && (
              <div
                className="absolute left-full -top-1 bg-surface border border-subtle rounded shadow-xl py-1 text-xs text-secondary min-w-[190px] max-h-[300px] overflow-y-auto"
                style={{
                  left: x + menuWidth + 190 > window.innerWidth ? "-194px" : "100%",
                }}
              >
                {templates.length === 0 ? (
                  <div className="px-3 py-2 text-muted italic">No templates found</div>
                ) : (
                  <>
                    {fileTemplates.length > 0 && (
                      <div className="px-2 py-1 text-[10px] uppercase tracking-wider text-muted font-semibold">
                        File Templates
                      </div>
                    )}
                    {fileTemplates.map((t) => (
                      <button
                        key={t.path}
                        className="w-full px-3 py-1.5 text-left hover:bg-hover hover:text-primary flex items-center gap-2 truncate"
                        onClick={() => handleAction({ type: "template", template: t })}
                      >
                        <span className="truncate">{t.name}</span>
                      </button>
                    ))}

                    {folderTemplates.length > 0 && (
                      <div className="px-2 py-1 text-[10px] uppercase tracking-wider text-muted font-semibold mt-1 border-t border-subtle pt-1">
                        Folder Templates
                      </div>
                    )}
                    {folderTemplates.map((t) => (
                      <button
                        key={t.path}
                        className="w-full px-3 py-1.5 text-left hover:bg-hover hover:text-primary flex items-center gap-2 truncate"
                        onClick={() => handleAction({ type: "template", template: t })}
                      >
                        <span className="truncate">{t.name}</span>
                      </button>
                    ))}
                  </>
                )}
              </div>
            )}
          </div>

          <div className="h-px bg-subtle my-1" />

          {/* Course (roadmap §4): the workspace root is a course by default. */}
          {!isRoot && target?.isCourse && (
            <div className="w-full px-3 py-1.5 flex items-center gap-2 text-muted cursor-default">
              <svg width="13" height="13" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.5">
                <path d="M3 8.5l3 3 7-7" />
              </svg>
              Marked as Course
            </div>
          )}
          {!isRoot && !target?.isCourse && (
            <button
              className="w-full px-3 py-1.5 text-left flex items-center gap-2 hover:bg-hover hover:text-primary transition-colors"
              onClick={() => handleAction({ type: "mark-course" })}
            >
              <svg width="13" height="13" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.5">
                <path d="M1.5 6L8 3l6.5 3L8 9z" />
                <path d="M4 7.5V11c1 1 2.5 1.5 4 1.5s3-.5 4-1.5V7.5" />
              </svg>
              Mark as Course
            </button>
          )}
          <button
            className="w-full px-3 py-1.5 text-left flex items-center gap-2 hover:bg-hover hover:text-primary transition-colors"
            onClick={() => handleAction({ type: "open-course-whiteboard" })}
          >
            <svg width="13" height="13" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.5">
              <rect x="2" y="2.5" width="12" height="8.5" rx="1" />
              <path d="M5 14l3-3 3 3M4.5 8.5l2-2 1.5 1.5 3-3" />
            </svg>
            Open Course Whiteboard
          </button>

          <div className="h-px bg-subtle my-1" />
        </>
      )}

      {/* Rename & Duplicate (non-root) */}
      {!isRoot && (
        <>
          <button
            className="w-full px-3 py-1.5 text-left flex items-center gap-2 hover:bg-hover hover:text-primary transition-colors"
            onClick={() => handleAction({ type: "rename" })}
          >
            <svg width="13" height="13" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.5">
              <path d="M11 2l3 3L5 14H2v-3z" />
            </svg>
            Rename...
          </button>
          {!isFolder && (
            <button
              className="w-full px-3 py-1.5 text-left flex items-center gap-2 hover:bg-hover hover:text-primary transition-colors"
              onClick={() => handleAction({ type: "duplicate" })}
            >
              <svg width="13" height="13" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.5">
                <rect x="5" y="5" width="8" height="9" rx="1" />
                <path d="M3 11V3a1 1 0 0 1 1-1h7" />
              </svg>
              Duplicate
            </button>
          )}
          <button
            className="w-full px-3 py-1.5 text-left flex items-center gap-2 hover:bg-red-500/20 text-red-400 hover:text-red-300 transition-colors"
            onClick={() => handleAction({ type: "delete" })}
          >
            <svg width="13" height="13" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.5">
              <path d="M3 4h10M6 4V2h4v2M5 4v9a1 1 0 0 0 1 1h4a1 1 0 0 0 1-1V4" />
            </svg>
            Delete...
          </button>
          <div className="h-px bg-subtle my-1" />
        </>
      )}

      {/* Utilities */}
      <button
        className="w-full px-3 py-1.5 text-left flex items-center gap-2 hover:bg-hover hover:text-primary transition-colors"
        onClick={() => handleAction({ type: "reveal-in-finder" })}
      >
        <svg width="13" height="13" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.5">
          <path d="M1.5 4a.5.5 0 0 1 .5-.5h3.25l1 1.25H14a.5.5 0 0 1 .5.5v7a.5.5 0 0 1-.5.5H2a.5.5 0 0 1-.5-.5V4z" />
        </svg>
        Reveal in Finder
      </button>

      {!isRoot && (
        <>
          <button
            className="w-full px-3 py-1.5 text-left flex items-center gap-2 hover:bg-hover hover:text-primary transition-colors"
            onClick={() => handleAction({ type: "copy-path" })}
          >
            <svg width="13" height="13" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.5">
              <path d="M9 2H4a1 1 0 0 0-1 1v10a1 1 0 0 0 1 1h8a1 1 0 0 0 1-1V6z" />
              <path d="M9 2v4h4" />
            </svg>
            Copy Full Path
          </button>
          <button
            className="w-full px-3 py-1.5 text-left flex items-center gap-2 hover:bg-hover hover:text-primary transition-colors"
            onClick={() => handleAction({ type: "copy-relative-path" })}
          >
            <svg width="13" height="13" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.5">
              <path d="M4 4h8M4 8h8M4 12h5" />
            </svg>
            Copy Relative Path
          </button>
        </>
      )}

      {/* Workspace root extra: Seed Starter Templates */}
      {isRoot && !hasTemplatesFolder && (
        <>
          <div className="h-px bg-subtle my-1" />
          <button
            className="w-full px-3 py-1.5 text-left flex items-center gap-2 hover:bg-hover hover:text-primary transition-colors text-accent font-medium"
            onClick={() => handleAction({ type: "seed-templates" })}
          >
            <svg width="13" height="13" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.5">
              <path d="M8 2v12M2 8h12" />
            </svg>
            Seed Starter Templates
          </button>
        </>
      )}
    </div>,
    document.body
  );
}
