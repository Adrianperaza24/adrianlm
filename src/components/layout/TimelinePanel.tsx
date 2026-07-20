import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";

function relativeTime(secs: number): string {
  const diff = Math.floor(Date.now() / 1000) - secs;
  if (diff < 60) return "just now";
  if (diff < 3600) return `${Math.floor(diff / 60)}m ago`;
  if (diff < 86400) return `${Math.floor(diff / 3600)}h ago`;
  return new Date(secs * 1000).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" });
}

function groupLabel(secs: number): string {
  const d = new Date(secs * 1000);
  const todayStart = new Date(); todayStart.setHours(0, 0, 0, 0);
  const yesterdayStart = new Date(todayStart); yesterdayStart.setDate(todayStart.getDate() - 1);
  if (d >= todayStart) return "Today";
  if (d >= yesterdayStart) return "Yesterday";
  return d.toLocaleDateString();
}

function splitName(name: string): { stem: string; ext: string } {
  const dot = name.lastIndexOf(".");
  if (dot <= 0) return { stem: name, ext: "" };
  return { stem: name.slice(0, dot), ext: name.slice(dot) };
}

interface TimelineSectionProps {
  selectedPath: string | null;
  isOpen: boolean;
  onToggle: () => void;
  height?: number;
}

export function TimelineSection({ selectedPath, isOpen, onToggle, height }: TimelineSectionProps) {
  const [mtime, setMtime] = useState<number | null>(null);

  useEffect(() => {
    if (!selectedPath) { setMtime(null); return; }
    invoke<number>("get_file_mtime", { path: selectedPath })
      .then(setMtime)
      .catch(() => setMtime(null));
  }, [selectedPath]);

  const fileName = selectedPath?.split("/").pop() ?? null;

  return (
    <div className="shrink-0 border-t border-subtle">
      {/* Section header */}
      <button
        onClick={onToggle}
        className="flex w-full items-center gap-1 px-2 py-1.5 text-[10px] font-bold uppercase tracking-wider text-secondary hover:text-primary select-none"
      >
        <span className="w-2.5 text-center text-muted">{isOpen ? "▾" : "▸"}</span>
        Timeline
      </button>

      {isOpen && (
        <div className="overflow-y-auto pb-1" style={height !== undefined ? { height } : {}}>
          {!selectedPath && (
            <p className="px-4 py-1.5 text-xs text-muted">Select a file to view its timeline</p>
          )}

          {selectedPath && mtime !== null && fileName && (() => {
            const { stem, ext } = splitName(fileName);
            return (
              <div>
                <div className="flex items-center gap-1 px-3 py-0.5 text-[10px] font-semibold text-muted select-none">
                  <span className="w-2 text-center">▾</span>
                  {groupLabel(mtime)}
                </div>
                <div
                  className="flex items-center justify-between gap-2 pl-5 pr-3 py-[2px] text-xs hover:bg-hover rounded cursor-default select-none"
                  title={selectedPath}
                >
                  <span className="truncate text-secondary">
                    {stem}
                    {ext && <span className="text-muted">{ext}</span>}
                  </span>
                  <span className="shrink-0 text-[10px] text-muted">
                    {relativeTime(mtime)}
                  </span>
                </div>
              </div>
            );
          })()}
        </div>
      )}
    </div>
  );
}
