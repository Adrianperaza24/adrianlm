import { useCallback, useEffect, useRef, useState } from "react";
import { TabNode } from "flexlayout-react";
import { invoke } from "@tauri-apps/api/core";
import { WysiwygEditor } from "../notebook/WysiwygEditor";

interface Props {
  node: TabNode;
}


function IconReload() {
  return (
    <svg width="14" height="14" viewBox="0 0 14 14" fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" strokeLinejoin="round">
      <path d="M1.5 7a5.5 5.5 0 0 1 9.4-3.9L12.5 5" />
      <path d="M12.5 1v4h-4" />
    </svg>
  );
}

function IconExport() {
  return (
    <svg width="14" height="14" viewBox="0 0 14 14" fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" strokeLinejoin="round">
      <path d="M2 9v3h10V9" />
      <path d="M7 1v7M4.5 5.5 7 8l2.5-2.5" />
    </svg>
  );
}


function ToolbarBtn({
  onClick,
  title,
  children,
  disabled = false,
}: {
  onClick: () => void;
  title: string;
  children: React.ReactNode;
  disabled?: boolean;
}) {
  return (
    <button
      onClick={onClick}
      title={title}
      disabled={disabled}
      className="flex items-center gap-1.5 rounded px-2 py-1 text-xs text-secondary transition-colors hover:bg-overlay hover:text-primary disabled:opacity-40 select-none"
    >
      {children}
    </button>
  );
}



export function NotebookTab({ node }: Props) {
  const filePath: string = node.getConfig()?.filePath ?? "";

  const [mdContent, setMdContent] = useState<string | null>(null);
  const [loadError, setLoadError] = useState<string | null>(null);
  const [saving, setSaving] = useState(false);
  const saveTimer = useRef<ReturnType<typeof setTimeout> | null>(null);

  const loadFile = useCallback(() => {
    if (!filePath) return;
    setLoadError(null);
    invoke<string>("read_file_text", { path: filePath })
      .then(setMdContent)
      .catch((e) => setLoadError(String(e)));
  }, [filePath]);

  useEffect(() => {
    loadFile();
  }, [loadFile]);

  const handleEditorChange = useCallback(
    (value: string) => {
      setMdContent(value);

      if (saveTimer.current) clearTimeout(saveTimer.current);
      saveTimer.current = setTimeout(() => {
        setSaving(true);
        invoke("write_file_text", { path: filePath, content: value })
          .catch((err) => console.error("[NotebookTab] save failed:", err))
          .finally(() => setSaving(false));
      }, 1000);
    },
    [filePath],
  );


  const handleExport = useCallback(async () => {
    if (!filePath || mdContent === null) return;
    const { exportNotebook } = await import("../../lib/notebookExport");
    await exportNotebook(filePath, mdContent);
  }, [filePath, mdContent]);

  if (loadError) {
    return (
      <div className="flex h-full w-full flex-col items-center justify-center gap-2 p-6 text-center">
        <span className="text-xs text-red-400">Failed to load file</span>
        <span className="text-xs text-muted">{loadError}</span>
        <button
          onClick={loadFile}
          className="mt-2 rounded px-3 py-1 text-xs bg-overlay text-secondary hover:text-primary"
        >
          Retry
        </button>
      </div>
    );
  }

  if (mdContent === null) {
    return (
      <div className="flex h-full w-full items-center justify-center text-xs text-muted select-none">
        Loading…
      </div>
    );
  }

  return (
    <div className="flex h-full w-full flex-col overflow-hidden bg-base">
      {/* Toolbar */}
      <div className="flex shrink-0 items-center gap-1 border-b border-border-color bg-surface px-2 py-1">
        <ToolbarBtn onClick={handleExport} title="Export notebook as portable Markdown">
          <IconExport />
          Export
        </ToolbarBtn>
        <div className="flex-1" />
        <ToolbarBtn onClick={loadFile} title="Reload file from disk">
          <IconReload />
        </ToolbarBtn>
        {saving && (
          <span className="text-xs text-muted select-none pr-1">Saving…</span>
        )}
      </div>

      {/* Editor pane */}
      <div className="flex-1 overflow-y-auto px-6 py-4">
        <div className="notebook-prose mx-auto max-w-3xl h-full">
          <WysiwygEditor
            content={mdContent}
            onChange={handleEditorChange}
            mdFilePath={filePath}
          />
        </div>
      </div>
    </div>
  );
}
