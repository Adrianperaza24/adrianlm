import { useState, useEffect } from "react";
import { invoke } from "@tauri-apps/api/core";
import type { FileNode } from "../../store/fileSystemStore";
import { useFileSystemStore } from "../../store/fileSystemStore";
import { FileIcon } from "../icons/FileIcon";
import { CourseBadge } from "./CourseBadge";

interface TreeNodeProps {
  node: FileNode;
  depth?: number;
  onContextMenuNode?: (node: FileNode, e: React.MouseEvent) => void;
}

function splitName(name: string): { stem: string; ext: string } {
  const dot = name.lastIndexOf(".");
  if (dot <= 0) return { stem: name, ext: "" };
  return { stem: name.slice(0, dot), ext: name.slice(dot) };
}

const INDENT = 12;
const BASE_PAD = 8;

export function TreeNode({ node, depth = 0, onContextMenuNode }: TreeNodeProps) {
  const [isExpanded, setIsExpanded] = useState(false);
  const [children, setChildren] = useState<FileNode[] | null>(null);
  const [isLoading, setIsLoading] = useState(false);

  const selectedPath = useFileSystemStore((s) => s.selectedPath);
  const setSelectedPath = useFileSystemStore((s) => s.setSelectedPath);
  const openFile = useFileSystemStore((s) => s.openFile);
  const refreshKey = useFileSystemStore((s) => s.refreshKey);

  const isSelected = selectedPath === node.path;

  // React to refreshKey if folder is expanded
  useEffect(() => {
    if (node.isDir && isExpanded) {
      invoke<FileNode[]>("read_dir", { path: node.path })
        .then(setChildren)
        .catch((err) => {
          console.error("[TreeNode] Failed to refresh dir:", err);
          setChildren([]);
        });
    }
  }, [refreshKey, isExpanded, node.path]);

  const toggleExpand = async () => {
    if (!isExpanded && children === null) {
      setIsLoading(true);
      try {
        const result = await invoke<FileNode[]>("read_dir", { path: node.path });
        setChildren(result);
      } catch (err) {
        console.error("[TreeNode] Failed to read dir:", err);
        setChildren([]);
      } finally {
        setIsLoading(false);
      }
    }
    setIsExpanded((prev) => !prev);
  };

  const handleRowClick = () => {
    setSelectedPath(node.path, node.isDir);
  };

  const handleChevronClick = (e: React.MouseEvent) => {
    e.stopPropagation();
    toggleExpand();
  };

  const handleDoubleClick = () => {
    if (node.isDir) {
      toggleExpand();
    } else {
      openFile(node.path);
    }
  };

  const handleContextMenu = (e: React.MouseEvent) => {
    e.preventDefault();
    e.stopPropagation();
    setSelectedPath(node.path, node.isDir);
    if (onContextMenuNode) {
      onContextMenuNode(node, e);
    }
  };

  const { stem, ext } = splitName(node.name);
  const rowLeft = BASE_PAD + depth * INDENT;

  const handleDragStart = (e: React.DragEvent) => {
    e.dataTransfer.setData("text/plain", node.path);
    e.dataTransfer.effectAllowed = "copy";
  };

  const handleDragEnd = (e: React.DragEvent) => {
    window.dispatchEvent(
      new CustomEvent("excalidraw-custom-drop", {
        detail: {
          path: node.path,
          name: node.name,
          clientX: e.clientX,
          clientY: e.clientY,
        },
      })
    );
  };

  return (
    <div>
      <div
        className={`relative flex items-center gap-1.5 py-[2px] text-xs rounded select-none cursor-pointer transition-colors ${
          isSelected ? "bg-hover text-primary font-medium" : "hover:bg-hover"
        }`}
        style={{ paddingLeft: `${rowLeft}px`, paddingRight: "8px" }}
        onClick={handleRowClick}
        onDoubleClick={handleDoubleClick}
        onContextMenu={handleContextMenu}
        onMouseDown={(e) => e.stopPropagation()}
        draggable={!node.isDir}
        onDragStart={!node.isDir ? handleDragStart : undefined}
        onDragEnd={!node.isDir ? handleDragEnd : undefined}
      >
        {/* Indent guide lines */}
        {Array.from({ length: depth }, (_, i) => (
          <span
            key={i}
            className="absolute inset-y-0 border-l border-subtle pointer-events-none"
            style={{ left: `${BASE_PAD + i * INDENT + INDENT / 2}px` }}
          />
        ))}

        {/* Chevron (dirs only) */}
        <span
          className="w-3 shrink-0 text-muted hover:text-primary text-center cursor-pointer"
          onClick={node.isDir ? handleChevronClick : undefined}
        >
          {node.isDir ? (isLoading ? "…" : isExpanded ? "▾" : "▸") : null}
        </span>

        {/* File icon */}
        <span className="shrink-0 flex items-center">
          <FileIcon node={node} isExpanded={isExpanded} size={14} />
        </span>

        {/* Name */}
        <span className={`truncate ${isSelected ? "text-primary" : node.isDir ? "text-primary" : "text-secondary"}`}>
          {stem}
          {ext && <span className={isSelected ? "text-secondary" : "text-muted"}>{ext}</span>}
        </span>
        {node.course && <CourseBadge marks={node.course} />}
      </div>

      {node.isDir && isExpanded && children && (
        <div>
          {children.length === 0 ? (
            <div
              className="text-xs text-muted py-[2px] select-none"
              style={{ paddingLeft: `${rowLeft + INDENT + 12}px` }}
            >
              Empty
            </div>
          ) : (
            children.map((child) => (
              <TreeNode
                key={child.path}
                node={child}
                depth={depth + 1}
                onContextMenuNode={onContextMenuNode}
              />
            ))
          )}
        </div>
      )}
    </div>
  );
}

