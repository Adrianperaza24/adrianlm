import { useEffect, useRef, useState, type ComponentProps } from "react";
import { Excalidraw } from "@excalidraw/excalidraw";
import { invoke } from "@tauri-apps/api/core";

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
  const [data, setData] = useState<ExcalidrawData | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [isEditing, setIsEditing] = useState(false);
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

  return (
    <div 
      className="excalidraw-snippet my-4 overflow-hidden rounded border border-border-color relative group" 
      style={{ height: 400 }}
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
      {!isEditing && (
        <div className="absolute inset-0 z-10 flex items-center justify-center bg-black/50 opacity-0 group-hover:opacity-100 transition-opacity">
          <button
            onClick={() => setIsEditing(true)}
            className="px-4 py-2 bg-accent text-white rounded shadow text-sm font-medium hover:bg-accent/90"
          >
            Click to Edit
          </button>
        </div>
      )}
      {isEditing && (
        <button
          onClick={() => setIsEditing(false)}
          className="absolute top-2 right-2 z-50 px-3 py-1 bg-surface border border-subtle text-secondary rounded shadow text-xs font-medium hover:text-primary hover:bg-hover"
        >
          Done
        </button>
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
  );
}
