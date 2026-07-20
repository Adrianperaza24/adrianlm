import { useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import type { FileNode } from "../../store/fileSystemStore";
import { useFileSystemStore } from "../../store/fileSystemStore";
import { FileIcon } from "../icons/FileIcon";

interface TreeNodeProps {
  node: FileNode;
  depth?: number;
}

function splitName(name: string): { stem: string; ext: string } {
  const dot = name.lastIndexOf(".");
  if (dot <= 0) return { stem: name, ext: "" };
  return { stem: name.slice(0, dot), ext: name.slice(dot) };
}

const INDENT = 12;
const BASE_PAD = 8;

export function TreeNode({ node, depth = 0 }: TreeNodeProps) {
  const [isExpanded, setIsExpanded] = useState(false);
  const [children, setChildren] = useState<FileNode[] | null>(null);
  const [isLoading, setIsLoading] = useState(false);

  const selectedPath = useFileSystemStore((s) => s.selectedPath);
  const setSelectedPath = useFileSystemStore((s) => s.setSelectedPath);
  const openFile = useFileSystemStore((s) => s.openFile);

  const isSelected = !node.isDir && selectedPath === node.path;

  const handleClick = async () => {
    if (node.isDir) {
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
    } else {
      setSelectedPath(node.path);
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
        className={`relative flex items-center gap-1.5 py-[2px] text-xs rounded select-none cursor-pointer ${
          isSelected ? "bg-hover text-primary" : "hover:bg-hover"
        }`}
        style={{ paddingLeft: `${rowLeft}px`, paddingRight: "8px" }}
        onClick={handleClick}
        onDoubleClick={!node.isDir ? () => openFile(node.path) : undefined}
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
        <span className="w-3 shrink-0 text-muted text-center">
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
              <TreeNode key={child.path} node={child} depth={depth + 1} />
            ))
          )}
        </div>
      )}
    </div>
  );
}
