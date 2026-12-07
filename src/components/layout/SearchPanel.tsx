import { useDeferredValue, useEffect, useMemo, useRef, useState } from "react";
import { useFileSystemStore } from "../../store/fileSystemStore";
import { useFileIndexStore } from "../../store/fileIndexStore";
import { useActivityViewStore } from "../../store/activityViewStore";
import { rankFiles, type RankedFile } from "../../lib/fuzzy";
import { canRoute, routeFile } from "../../lib/tabRouter";
import type { FileIndexEntry } from "../../store/fileIndexStore";
import { FileIcon } from "../icons/FileIcon";

const MAX_RESULTS = 50;

/** Renders `text` with the characters at `positions` (offset by `start`) highlighted. */
function Highlighted({ text, positions, start }: { text: string; positions: Set<number>; start: number }) {
  const parts: React.ReactNode[] = [];
  let run = "";
  let runHit = false;
  const flush = (key: number) => {
    if (!run) return;
    parts.push(runHit ? <mark key={key} className="bg-transparent text-accent font-semibold">{run}</mark> : run);
    run = "";
  };
  for (let i = 0; i < text.length; i++) {
    const hit = positions.has(start + i);
    if (hit !== runHit) {
      flush(i);
      runHit = hit;
    }
    run += text[i];
  }
  flush(text.length);
  return <>{parts}</>;
}

function ResultRow({
  result,
  selected,
  onOpen,
  onHover,
}: {
  result: RankedFile<FileIndexEntry>;
  selected: boolean;
  onOpen: () => void;
  onHover: () => void;
}) {
  const { rel_path, name } = result.entry;
  const nameStart = rel_path.length - name.length;
  const dir = rel_path.slice(0, Math.max(0, nameStart - 1));
  const positions = new Set(result.positions);
  return (
    <div
      role="option"
      aria-selected={selected}
      onMouseDown={(e) => e.preventDefault()} // keep focus in the input
      onClick={onOpen}
      onMouseMove={onHover}
      className={`flex cursor-pointer items-center gap-1.5 px-3 py-1 text-xs ${
        selected ? "bg-hover text-primary" : "text-secondary hover:bg-hover/50"
      }`}
      title={rel_path}
    >
      <FileIcon node={{ name, path: rel_path, isDir: false }} size={14} className="shrink-0" />
      <span className="shrink-0 truncate max-w-[70%]">
        <Highlighted text={name} positions={positions} start={nameStart} />
      </span>
      {dir && (
        <span className="min-w-0 truncate text-muted">
          <Highlighted text={dir} positions={positions} start={0} />
        </span>
      )}
    </div>
  );
}

/**
 * Filename search (M2): fuzzy-matches the cached workspace listing and opens
 * the chosen file through `tabRouter`. Keyboard-first: ↑/↓ to move, Enter to
 * open, Esc to clear or go back to the explorer.
 */
export function SearchPanel({ visible }: { visible: boolean }) {
  const rootPath = useFileSystemStore((s) => s.rootPath);
  const { entries, truncated, status, error, ensureLoaded } = useFileIndexStore();
  const focusToken = useActivityViewStore((s) => s.searchFocusToken);
  const showView = useActivityViewStore((s) => s.show);

  const [query, setQuery] = useState("");
  const deferredQuery = useDeferredValue(query);
  const [selected, setSelected] = useState(0);
  const inputRef = useRef<HTMLInputElement>(null);
  const listRef = useRef<HTMLDivElement>(null);

  // Load (or reload after an invalidation) while the panel is visible.
  useEffect(() => {
    if (visible && status === "idle") ensureLoaded();
  }, [visible, status, rootPath, ensureLoaded]);

  useEffect(() => {
    if (focusToken === 0) return;
    inputRef.current?.focus();
    inputRef.current?.select();
  }, [focusToken]);

  // Only files the tab router can open are offered.
  const files = useMemo(() => entries.filter((e) => e.kind === "file" && canRoute(e.name)), [entries]);
  const results = useMemo(() => rankFiles(deferredQuery, files, MAX_RESULTS), [deferredQuery, files]);

  useEffect(() => setSelected(0), [deferredQuery]);

  useEffect(() => {
    listRef.current?.children[selected]?.scrollIntoView({ block: "nearest" });
  }, [selected]);

  const open = (r: RankedFile<FileIndexEntry> | undefined) => {
    if (!r || !rootPath) return;
    routeFile(`${rootPath}/${r.entry.rel_path}`);
  };

  const onKeyDown = (e: React.KeyboardEvent<HTMLInputElement>) => {
    const last = results.length - 1;
    if (e.key === "ArrowDown" || (e.ctrlKey && e.key === "n")) {
      e.preventDefault();
      setSelected((i) => (i >= last ? 0 : i + 1));
    } else if (e.key === "ArrowUp" || (e.ctrlKey && e.key === "p")) {
      e.preventDefault();
      setSelected((i) => (i <= 0 ? Math.max(last, 0) : i - 1));
    } else if (e.key === "Enter") {
      e.preventDefault();
      open(results[selected]);
    } else if (e.key === "Escape") {
      e.preventDefault();
      if (query) setQuery("");
      else showView("files");
    }
  };

  let message: string | null = null;
  if (!rootPath) message = "Open a folder to search its files";
  else if (status === "error") message = `Could not list files: ${error}`;
  else if (status === "loading" && entries.length === 0) message = "Indexing files…";
  else if (deferredQuery.trim() && results.length === 0) message = "No matching files";
  else if (!deferredQuery.trim()) message = `${files.length.toLocaleString()} files · type to search`;

  return (
    <div className="flex h-full flex-col bg-surface">
      <div className="shrink-0 px-2 pt-2 pb-1.5">
        <div className="px-1 pb-1.5 text-[10px] font-bold uppercase tracking-wider text-secondary select-none">
          Search files
        </div>
        <input
          ref={inputRef}
          value={query}
          onChange={(e) => setQuery(e.target.value)}
          onKeyDown={onKeyDown}
          disabled={!rootPath}
          placeholder="Go to file…"
          spellCheck={false}
          autoCorrect="off"
          autoCapitalize="off"
          role="combobox"
          aria-expanded={results.length > 0}
          aria-controls="file-search-results"
          className="w-full rounded border border-border-color bg-base px-2 py-1 text-xs text-primary placeholder:text-muted outline-none focus:border-accent"
        />
      </div>

      {message && <p className="px-3 py-1.5 text-xs text-muted select-none">{message}</p>}

      <div id="file-search-results" ref={listRef} role="listbox" className="min-h-0 flex-1 overflow-y-auto pb-1">
        {results.map((r, i) => (
          <ResultRow
            key={r.entry.rel_path}
            result={r}
            selected={i === selected}
            onOpen={() => open(r)}
            onHover={() => setSelected(i)}
          />
        ))}
      </div>

      {truncated && (
        <p className="shrink-0 border-t border-subtle px-3 py-1 text-[10px] text-muted select-none">
          Large workspace: only the first 50,000 entries are searched.
        </p>
      )}
    </div>
  );
}
