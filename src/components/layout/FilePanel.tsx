import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { useFileSystemStore, type FileNode } from "../../store/fileSystemStore";
import { useResizable } from "../../hooks/useResizable";
import { TreeNode } from "./TreeNode";
import { TimelineSection } from "./TimelinePanel";
import { TemplateMenu } from "./TemplateMenu";
import { FileContextMenu, type ContextMenuAction, type TargetItem } from "./FileContextMenu";
import { DeleteConfirmModal } from "./DeleteConfirmModal";
import { PromptModal } from "./PromptModal";
import { courseStatus, ensureCourseWhiteboard, markCourse, type CourseMarks } from "../../lib/course";
import { CourseBadge } from "./CourseBadge";
import {
  getTemplates,
  createEmptyFile,
  createEmptyFolder,
  createFromTemplate,
  renamePath,
  deletePath,
  duplicatePath,
  revealInFinder,
  seedDefaultTemplates,
  type TemplateEntry,
} from "../../lib/templateEngine";

const TIMELINE_MIN = 60;
const TIMELINE_MAX = 480;
const TIMELINE_DEFAULT = 180;

function getDirname(filePath: string): string {
  const idx = filePath.lastIndexOf("/");
  if (idx <= 0) return filePath;
  return filePath.slice(0, idx);
}

function getRelativePath(rootPath: string, fullPath: string): string {
  if (fullPath.startsWith(rootPath)) {
    let rel = fullPath.slice(rootPath.length);
    if (rel.startsWith("/")) rel = rel.slice(1);
    return rel;
  }
  return fullPath;
}

function replaceBasename(fullPath: string, newName: string): string {
  const dir = getDirname(fullPath);
  return `${dir}/${newName}`;
}

interface PromptConfig {
  isOpen: boolean;
  title: string;
  description?: string;
  initialValue?: string;
  placeholder?: string;
  confirmLabel?: string;
  onConfirm: (val: string) => void;
}

export function FilePanel() {
  const { rootPath, rootName, selectedPath, openFolder, openFile, refreshKey, triggerRefresh } = useFileSystemStore();
  const [rootChildren, setRootChildren] = useState<FileNode[] | null>(null);
  const [rootCourse, setRootCourse] = useState<CourseMarks | null>(null);

  // Badge for the workspace root itself (it is not a tree row).
  useEffect(() => {
    if (!rootPath) {
      setRootCourse(null);
      return;
    }
    let live = true;
    courseStatus(rootPath)
      .then((m) => live && setRootCourse(m))
      .catch((err) => console.error("[FilePanel] Failed to read course status:", err));
    return () => {
      live = false;
    };
  }, [rootPath, refreshKey]);
  const [timelineOpen, setTimelineOpen] = useState(true);
  const [menuAnchor, setMenuAnchor] = useState<DOMRect | null>(null);
  const menuOpen = Boolean(menuAnchor);

  const [templates, setTemplates] = useState<TemplateEntry[]>([]);
  const [contextMenu, setContextMenu] = useState<{
    isOpen: boolean;
    position: { x: number; y: number } | null;
    target: TargetItem | null;
  }>({ isOpen: false, position: null, target: null });

  const [deleteTarget, setDeleteTarget] = useState<TargetItem | null>(null);
  const [promptModal, setPromptModal] = useState<PromptConfig>({
    isOpen: false,
    title: "",
    onConfirm: () => {},
  });

  const { size: timelineHeight, handleMouseDown: handleTimelineDrag } = useResizable({
    initial: TIMELINE_DEFAULT,
    min: TIMELINE_MIN,
    max: TIMELINE_MAX,
    axis: "y",
    invert: true, // drag up = taller timeline
  });

  // Re-read root folder and templates when rootPath or refreshKey changes
  useEffect(() => {
    if (!rootPath) {
      setRootChildren(null);
      setTemplates([]);
      return;
    }
    invoke<FileNode[]>("read_dir", { path: rootPath })
      .then(setRootChildren)
      .catch((err) => {
        console.error("[FilePanel] Failed to read root dir:", err);
        setRootChildren([]);
      });

    getTemplates()
      .then(setTemplates)
      .catch(console.error);
  }, [rootPath, refreshKey]);

  const handleContextMenuNode = (node: FileNode, e: React.MouseEvent) => {
    setContextMenu({
      isOpen: true,
      position: { x: e.clientX, y: e.clientY },
      target: { path: node.path, name: node.name, isDir: node.isDir, isCourse: !!node.course },
    });
  };

  const handleContextMenuBackground = (e: React.MouseEvent) => {
    // Suppress the WebView's native menu (it would open on top of ours).
    e.preventDefault();
    if (!rootPath) return;
    setContextMenu({
      isOpen: true,
      position: { x: e.clientX, y: e.clientY },
      target: null,
    });
  };

  const handleSelectAction = async (action: ContextMenuAction) => {
    const target = contextMenu.target;
    const targetDir = target
      ? target.isDir
        ? target.path
        : getDirname(target.path)
      : rootPath;

    if (!targetDir && action.type !== "reveal-in-finder") return;
    const targetDirName = targetDir ? targetDir.split("/").pop() ?? targetDir : "";

    switch (action.type) {
      case "open":
        if (target && !target.isDir) {
          openFile(target.path);
        }
        break;

      case "new-file":
        setPromptModal({
          isOpen: true,
          title: "New File",
          description: `Create new file in '${targetDirName}'`,
          placeholder: "e.g. lecture-notes.md",
          confirmLabel: "Create File",
          // Errors (e.g. name taken) are shown in the modal.
          onConfirm: async (val) => {
            const newPath = await createEmptyFile(targetDir!, val);
            triggerRefresh();
            openFile(newPath);
          },
        });
        break;

      case "new-folder":
        setPromptModal({
          isOpen: true,
          title: "New Folder",
          description: `Create new directory in '${targetDirName}'`,
          placeholder: "e.g. Chapter 1",
          confirmLabel: "Create Folder",
          onConfirm: async (val) => {
            await createEmptyFolder(targetDir!, val);
            triggerRefresh();
          },
        });
        break;

      case "template":
        setPromptModal({
          isOpen: true,
          title: `Create from '${action.template.name}'`,
          description: `Instantiate template inside '${targetDirName}'`,
          placeholder: "Title / Name...",
          confirmLabel: "Create",
          onConfirm: async (val) => {
            const createdPath = await createFromTemplate(
              action.template.path,
              targetDir!,
              val,
              action.template.isDir
            );
            triggerRefresh();
            if (!action.template.isDir) {
              openFile(createdPath);
            }
          },
        });
        break;

      case "rename":
        if (target) {
          setPromptModal({
            isOpen: true,
            title: `Rename ${target.isDir ? "Folder" : "File"}`,
            initialValue: target.name,
            confirmLabel: "Rename",
            onConfirm: async (val) => {
              const newPath = replaceBasename(target.path, val);
              await renamePath(target.path, newPath);
              triggerRefresh();
            },
          });
        }
        break;

      case "duplicate":
        if (target) {
          try {
            await duplicatePath(target.path);
            triggerRefresh();
          } catch (err) {
            console.error("[FilePanel] Failed to duplicate:", err);
          }
        }
        break;

      case "delete":
        if (target) {
          setDeleteTarget(target);
        }
        break;

      case "reveal-in-finder":
        try {
          await revealInFinder(target?.path ?? rootPath!);
        } catch (err) {
          console.error("[FilePanel] Failed to reveal in finder:", err);
        }
        break;

      case "copy-path":
        if (target || rootPath) {
          await navigator.clipboard.writeText(target?.path ?? rootPath!);
        }
        break;

      case "copy-relative-path":
        if (rootPath && target) {
          const rel = getRelativePath(rootPath, target.path);
          await navigator.clipboard.writeText(rel);
        }
        break;

      case "mark-course":
        if (target?.isDir) {
          try {
            await markCourse(target.path);
            triggerRefresh(); // shows the course badge
          } catch (err) {
            console.error("[FilePanel] Failed to mark course:", err);
          }
        }
        break;

      case "open-course-whiteboard":
        try {
          openFile(await ensureCourseWhiteboard(targetDir!));
          triggerRefresh(); // first open marks the course and creates the whiteboard
        } catch (err) {
          console.error("[FilePanel] Failed to open course whiteboard:", err);
        }
        break;

      case "seed-templates":
        if (rootPath) {
          try {
            await seedDefaultTemplates();
            triggerRefresh();
          } catch (err) {
            console.error("[FilePanel] Failed to seed default templates:", err);
          }
        }
        break;
    }
  };

  const handleConfirmDelete = async () => {
    if (!deleteTarget) return;
    try {
      await deletePath(deleteTarget.path);
      triggerRefresh();
    } catch (err) {
      console.error("[FilePanel] Failed to delete:", err);
    } finally {
      setDeleteTarget(null);
    }
  };

  return (
    <div className="flex h-full flex-col bg-surface min-h-0">
      {/* Header */}
      <div className="flex items-center justify-between px-3 py-2 border-b border-subtle shrink-0">
        <span className="flex items-center gap-1.5 min-w-0">
          <span className="text-xs uppercase tracking-wider text-secondary font-medium truncate">
            {rootName ?? "Explorer"}
          </span>
          {rootCourse && <CourseBadge marks={rootCourse} />}
        </span>
        <div className="flex items-center gap-1">
          <button
            onClick={(e) => {
              e.preventDefault();
              e.stopPropagation();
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
      <div
        className="flex-1 overflow-y-auto py-1 min-h-0"
        onContextMenu={handleContextMenuBackground}
      >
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
          <div className="text-xs text-muted px-3 py-2 flex flex-col gap-2">
            <p>Folder is empty</p>
            <button
              onClick={() => handleSelectAction({ type: "seed-templates" })}
              className="text-xs text-accent hover:underline text-left font-medium"
            >
              + Seed Starter Templates
            </button>
          </div>
        )}
        {rootPath && rootChildren !== null && rootChildren.length > 0 &&
          rootChildren.map((node) => (
            <TreeNode
              key={node.path}
              node={node}
              onContextMenuNode={handleContextMenuNode}
            />
          ))
        }

        {/* Starter templates hint if workspace has none */}
        {rootPath && rootChildren !== null && templates.length === 0 && (
          <div className="mx-2 mt-4 p-2 bg-hover border border-subtle rounded flex flex-col gap-1.5 text-xs">
            <div className="text-secondary font-medium flex items-center gap-1.5">
              <span>✨</span> Starter Templates
            </div>
            <p className="text-[11px] text-muted leading-tight">
              Initialize templates for Daily Notes, Blank Notes, Course Modules, and Excalidraw diagrams.
            </p>
            <button
              onClick={() => handleSelectAction({ type: "seed-templates" })}
              className="mt-0.5 px-2 py-1 bg-surface border border-subtle hover:border-accent text-accent rounded text-xs font-medium text-left transition-colors"
            >
              + Seed Starter Templates
            </button>
          </div>
        )}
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

      {/* Popups & Menus */}
      <TemplateMenu
        isOpen={menuOpen}
        anchorRect={menuAnchor}
        onClose={() => setMenuAnchor(null)}
      />

      <FileContextMenu
        isOpen={contextMenu.isOpen}
        position={contextMenu.position}
        target={contextMenu.target}
        templates={templates}
        hasTemplatesFolder={templates.length > 0}
        onClose={() => setContextMenu({ isOpen: false, position: null, target: null })}
        onSelectAction={handleSelectAction}
      />

      <DeleteConfirmModal
        isOpen={Boolean(deleteTarget)}
        item={deleteTarget}
        onClose={() => setDeleteTarget(null)}
        onConfirm={handleConfirmDelete}
      />

      <PromptModal
        isOpen={promptModal.isOpen}
        title={promptModal.title}
        description={promptModal.description}
        initialValue={promptModal.initialValue}
        placeholder={promptModal.placeholder}
        confirmLabel={promptModal.confirmLabel}
        onClose={() => setPromptModal((prev) => ({ ...prev, isOpen: false }))}
        onConfirm={promptModal.onConfirm}
      />
    </div>
  );
}

