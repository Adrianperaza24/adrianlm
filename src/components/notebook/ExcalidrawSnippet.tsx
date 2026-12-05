import { useEffect, useRef, useState, type ComponentProps } from "react";
import { Excalidraw } from "@excalidraw/excalidraw";
import { invoke } from "@tauri-apps/api/core";
import { useFileSystemStore } from "../../store/fileSystemStore";

type OnChangeFn = NonNullable<ComponentProps<typeof Excalidraw>["onChange"]>;
type ExcalidrawElements = Parameters<OnChangeFn>[0];
type AppState = Parameters<OnChangeFn>[1];
type BinaryFiles = Parameters<OnChangeFn>[2];

interface Props {
  /** Path to the .excalidraw file, relative to the markdown file's directory. */
  path: string;
  /** Absolute path of the .md file that contains this snippet. */
  mdFilePath: string;
}

function resolveRelativePath(mdFilePath: string, relPath: string): string {
  if (relPath.startsWith("/")) return relPath;
  const mdDir = mdFilePath.substring(0, mdFilePath.lastIndexOf("/"));
  const cleaned = relPath.replace(/^\.\//, "");
  return `${mdDir}/${cleaned}`;
}

type ExcalidrawData = {
  type?: string;
  version?: number;
  elements: ExcalidrawElements;
  appState?: Partial<AppState>;
  files?: BinaryFiles;
};

export function ExcalidrawSnippet({ path, mdFilePath }: Props) {
  const resolvedPath = resolveRelativePath(mdFilePath, path);
  const openFile = useFileSystemStore((s) => s.openFile);
  const [data, setData] = useState<ExcalidrawData | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [isEditing, setIsEditing] = useState(false);
  const [snippetHeight, setSnippetHeight] = useState(400);
  const saveTimer = useRef<ReturnType<typeof setTimeout> | null>(null);

  useEffect(() => {
    setData(null);
    setError(null);

    invoke<string>("read_file_text", { path: resolvedPath })
      .then((raw) => {
        const parsed = JSON.parse(raw) as ExcalidrawData;
        setData(parsed);
      })
      .catch((e) => {
        setError(String(e));
      });
  }, [resolvedPath]);

  function handleChange(
    elements: ExcalidrawElements,
    appState: AppState,
    files: BinaryFiles,
  ) {
    if (saveTimer.current) clearTimeout(saveTimer.current);
    saveTimer.current = setTimeout(() => {
      const payload = JSON.stringify(
        {
          type: "excalidraw",
          version: 2,
          source: "adrianlm",
          elements,
          appState: {
            viewBackgroundColor: appState.viewBackgroundColor,
          },
          files,
        },
        null,
        2,
      );
      invoke("write_file_text", { path: resolvedPath, content: payload }).catch(
        (e) => console.error("[ExcalidrawSnippet] save failed:", e),
      );
    }, 1000);
  }

  if (error) {
    return (
      <div className="my-4 rounded border border-red-800 bg-red-950/40 p-3 text-xs text-red-400">
        <span className="font-semibold">Failed to load diagram:</span> {path}
        <br />
        <span className="text-red-500/70">{error}</span>
      </div>
    );
  }

  if (!data) {
    return (
      <div className="my-4 flex h-[400px] items-center justify-center rounded border border-border-color bg-surface text-xs text-muted">
        Loading diagram…
      </div>
    );
  }

  const fileName = path.split("/").pop() ?? path;

  return (
    <div
      className="excalidraw-snippet my-5 overflow-hidden rounded-lg border border-border-color bg-surface relative flex flex-col group shadow-md"
      style={{ height: snippetHeight }}
      onPointerDown={(e) => {
        if (!isEditing) {
          e.stopPropagation();
        }
      }}
      onKeyDown={(e) => {
        if (isEditing) {
          e.stopPropagation();
        }
      }}
    >
      {/* Snippet Header */}
      <div className="flex shrink-0 items-center justify-between px-3 py-1.5 border-b border-border-color bg-overlay/60 select-none z-20">
        <div className="flex items-center gap-2 truncate">
          <span className="text-xs font-mono font-medium text-secondary truncate">
            {fileName}
          </span>
        </div>
        <div className="flex items-center gap-2">
          <button
            onClick={() => openFile(resolvedPath)}
            className="flex items-center gap-1 px-2 py-0.5 rounded text-xs text-secondary hover:text-primary hover:bg-hover transition-colors"
            title="Open in dedicated Excalidraw whiteboard tab"
          >
            <svg width="12" height="12" viewBox="0 0 14 14" fill="none" stroke="currentColor" strokeWidth="1.5">
              <path d="M6 2H3a1 1 0 0 0-1 1v8a1 1 0 0 0 1 1h8a1 1 0 0 0 1-1V8M8 2h4v4M12 2L7 7" />
            </svg>
            Open in Tab
          </button>
          <button
            onClick={() => setIsEditing((prev) => !prev)}
            className={`px-2.5 py-0.5 rounded text-xs font-medium transition-colors ${
              isEditing
                ? "bg-accent text-white"
                : "bg-surface border border-border-color text-secondary hover:text-primary hover:bg-hover"
            }`}
          >
            {isEditing ? "Done" : "Edit"}
          </button>
        </div>
      </div>

      {/* Excalidraw Canvas */}
      <div className="flex-1 relative overflow-hidden">
        {!isEditing && (
          <div className="absolute inset-0 z-10 flex items-center justify-center bg-black/40 opacity-0 group-hover:opacity-100 transition-opacity pointer-events-none">
            <span className="px-3 py-1 rounded bg-black/75 text-white text-xs font-medium shadow">
              Click 'Edit' or double-click to draw
            </span>
          </div>
        )}
        <Excalidraw
          initialData={{
            elements: data.elements,
            appState: {
              viewBackgroundColor:
                data.appState?.viewBackgroundColor ?? "#1e1e2e",
              theme: "dark",
            },
            files: data.files,
          }}
          onChange={handleChange}
          theme="dark"
          viewModeEnabled={!isEditing}
        />
      </div>

      {/* Height Resize Drag Handle */}
      <div
        className="h-2 w-full shrink-0 cursor-ns-resize bg-surface/80 hover:bg-accent/40 transition-colors flex items-center justify-center border-t border-border-color select-none"
        title="Drag to resize diagram height"
        onMouseDown={(e) => {
          e.preventDefault();
          const startY = e.clientY;
          const startH = snippetHeight;
          const onMove = (me: MouseEvent) => {
            const nextH = Math.max(250, Math.min(950, startH + (me.clientY - startY)));
            setSnippetHeight(nextH);
          };
          const onUp = () => {
            window.removeEventListener("mousemove", onMove);
            window.removeEventListener("mouseup", onUp);
          };
          window.addEventListener("mousemove", onMove);
          window.addEventListener("mouseup", onUp);
        }}
      >
        <div className="h-1 w-8 rounded-full bg-muted/40" />
      </div>
    </div>
  );
}
