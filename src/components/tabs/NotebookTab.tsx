import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { TabNode } from "flexlayout-react";
import { invoke } from "@tauri-apps/api/core";
import { WysiwygEditor, type WysiwygEditorHandle } from "../notebook/WysiwygEditor";
import { MarkdownSourceEditor, type MarkdownSourceEditorHandle } from "../notebook/MarkdownSourceEditor";
import { noteEditorFocused, registerNoteEditor } from "../../store/noteEditorStore";
import { DocumentOutline } from "../notebook/DocumentOutline";
import { createExcalidrawDiagram } from "../../lib/notebookAssetService";
import { findHeading, useReferenceStore } from "../../lib/references";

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

function IconWidth() {
  return (
    <svg width="14" height="14" viewBox="0 0 14 14" fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" strokeLinejoin="round">
      <path d="M1.5 7h11M4 4.5L1.5 7 4 9.5M10 4.5l2.5 2.5-2.5 2.5" />
    </svg>
  );
}

function IconDiagram() {
  return (
    <svg width="14" height="14" viewBox="0 0 14 14" fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" strokeLinejoin="round">
      <rect x="2" y="2" width="10" height="10" rx="2" />
      <path d="M4.5 9.5l2.5-3 2 2.5 1-1" />
      <circle cx="5" cy="5" r="1" />
    </svg>
  );
}

function IconOutline() {
  return (
    <svg width="14" height="14" viewBox="0 0 14 14" fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" strokeLinejoin="round">
      <path d="M2 3.5h10M2 7h7M2 10.5h9" />
    </svg>
  );
}

function ToolbarBtn({
  onClick,
  title,
  children,
  active = false,
  disabled = false,
}: {
  onClick: () => void;
  title: string;
  children: React.ReactNode;
  active?: boolean;
  disabled?: boolean;
}) {
  return (
    <button
      onClick={onClick}
      title={title}
      disabled={disabled}
      className={`flex items-center gap-1.5 rounded px-2 py-1 text-xs transition-colors select-none disabled:opacity-40 ${
        active
          ? "bg-accent/20 text-accent font-medium"
          : "text-secondary hover:bg-overlay hover:text-primary"
      }`}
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
  const [isDirty, setIsDirty] = useState(false);
  const [isReadableWidth, setIsReadableWidth] = useState(true);
  const [viewMode, setViewMode] = useState<"live" | "source">("live");
  const [showOutline, setShowOutline] = useState(false);

  const editorHandleRef = useRef<WysiwygEditorHandle | null>(null);
  const sourceHandleRef = useRef<MarkdownSourceEditorHandle | null>(null);
  const viewModeRef = useRef(viewMode);
  viewModeRef.current = viewMode;
  const tabId = node.getId();

  // "Insert into note" target (L5): whichever editor is showing.
  useEffect(() => {
    if (!filePath) return;
    return registerNoteEditor(tabId, filePath, {
      insertMarkdown: (md) =>
        (viewModeRef.current === "source" ? sourceHandleRef.current : editorHandleRef.current)?.insertMarkdown(md) ?? false,
    });
  }, [tabId, filePath]);
  const saveTimer = useRef<ReturnType<typeof setTimeout> | null>(null);

  const loadFile = useCallback(() => {
    if (!filePath) return;
    setLoadError(null);
    invoke<string>("read_file_text", { path: filePath })
      .then((text) => {
        setMdContent(text);
        setIsDirty(false);
        editorHandleRef.current?.reloadContent(text);
      })
      .catch((e) => setLoadError(String(e)));
  }, [filePath]);

  useEffect(() => {
    loadFile();
  }, [loadFile]);

  const handleEditorChange = useCallback(
    (value: string) => {
      setMdContent(value);
      setIsDirty(true);

      if (saveTimer.current) clearTimeout(saveTimer.current);
      saveTimer.current = setTimeout(() => {
        setSaving(true);
        invoke("write_file_text", { path: filePath, content: value })
          .then(() => setIsDirty(false))
          .catch((err) => console.error("[NotebookTab] save failed:", err))
          .finally(() => setSaving(false));
      }, 1000);
    },
    [filePath]
  );

  const handleInsertDiagram = useCallback(async () => {
    if (!filePath) return;
    if (viewMode === "source") {
      const rel = await createExcalidrawDiagram(filePath);
      const snippet = `\n\`\`\`excalidraw ${rel}\n\`\`\`\n`;
      handleEditorChange((mdContent || "") + snippet);
    } else {
      await editorHandleRef.current?.insertDiagram();
    }
  }, [filePath, viewMode, mdContent, handleEditorChange]);

  const handleExport = useCallback(async () => {
    if (!filePath || mdContent === null) return;
    const { exportNotebook } = await import("../../lib/notebookExport");
    await exportNotebook(filePath, mdContent);
  }, [filePath, mdContent]);

  // Document statistics
  const stats = useMemo(() => {
    if (!mdContent) return { words: 0, chars: 0, readTime: 0 };
    const words = mdContent.trim().split(/\s+/).filter(Boolean).length;
    const chars = mdContent.length;
    const readTime = Math.max(1, Math.ceil(words / 200));
    return { words, chars, readTime };
  }, [mdContent]);

  // A reference opened this note at a heading (L8). The editor renders
  // after the content loads, so look for the heading for a short while.
  const proseRef = useRef<HTMLDivElement | null>(null);
  const pendingSlug = useReferenceStore((s) => (s.pending?.path === filePath ? s.pending.slug : null));
  const loaded = mdContent !== null;
  useEffect(() => {
    if (!pendingSlug || !loaded) return;
    let tries = 0;
    let timer: ReturnType<typeof setTimeout> | undefined;
    const attempt = () => {
      const root = proseRef.current;
      const h = root ? findHeading(root, pendingSlug) : null;
      if (h || ++tries >= 15) {
        h?.scrollIntoView({ behavior: "smooth", block: "start" });
        useReferenceStore.setState({ pending: null });
        return;
      }
      timer = setTimeout(attempt, 150);
    };
    attempt();
    return () => clearTimeout(timer);
  }, [pendingSlug, loaded, viewMode]);

  const handleSelectHeading = (text: string) => {
    setShowOutline(false);
    const headings = document.querySelectorAll(
      ".notebook-prose h1, .notebook-prose h2, .notebook-prose h3, .notebook-prose h4"
    );
    for (const h of headings) {
      if (h.textContent?.includes(text)) {
        h.scrollIntoView({ behavior: "smooth", block: "start" });
        break;
      }
    }
  };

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
    <div
      className="flex h-full w-full flex-col overflow-hidden bg-base relative"
      data-context-source={filePath}
      onFocusCapture={() => noteEditorFocused(tabId)}
    >
      {/* Toolbar */}
      <div className="flex shrink-0 items-center gap-1 border-b border-border-color bg-surface px-2 py-1 select-none">
        {/* Mode switcher: Live vs Source */}
        <div className="flex items-center rounded bg-overlay p-0.5 mr-1 border border-border-color/60">
          <button
            onClick={() => setViewMode("live")}
            className={`rounded px-2 py-0.5 text-xs transition-colors ${
              viewMode === "live" ? "bg-accent text-white font-medium shadow-sm" : "text-secondary hover:text-primary"
            }`}
          >
            Live
          </button>
          <button
            onClick={() => setViewMode("source")}
            className={`rounded px-2 py-0.5 text-xs transition-colors ${
              viewMode === "source" ? "bg-accent text-white font-medium shadow-sm" : "text-secondary hover:text-primary"
            }`}
          >
            Source
          </button>
        </div>

        {/* Add Excalidraw Diagram */}
        <ToolbarBtn onClick={handleInsertDiagram} title="Insert co-located Excalidraw diagram">
          <IconDiagram />
          + Diagram
        </ToolbarBtn>

        {/* Outline / TOC */}
        <ToolbarBtn
          onClick={() => setShowOutline((prev) => !prev)}
          title="Document Outline / Table of Contents"
          active={showOutline}
        >
          <IconOutline />
          Outline
        </ToolbarBtn>

        {/* Readable width toggle */}
        <ToolbarBtn
          onClick={() => setIsReadableWidth((w) => !w)}
          title={isReadableWidth ? "Switch to Full Width" : "Switch to Centered Readable Width"}
        >
          <IconWidth />
          {isReadableWidth ? "Full Width" : "Readable Width"}
        </ToolbarBtn>

        {/* Export */}
        <ToolbarBtn onClick={handleExport} title="Export notebook as portable Markdown">
          <IconExport />
          Export
        </ToolbarBtn>

        <div className="flex-1" />

        {/* Live Document Statistics */}
        <div className="flex items-center gap-2 text-[11px] text-muted pr-2">
          <span>{stats.words} words</span>
          <span>•</span>
          <span>{stats.readTime} min read</span>
        </div>

        {/* Reload button */}
        <ToolbarBtn onClick={loadFile} title="Reload file from disk">
          <IconReload />
        </ToolbarBtn>

        {/* Save State Indicator Badge */}
        <div className="flex items-center gap-1.5 pl-1 pr-1.5 py-0.5 text-[11px] rounded bg-overlay/50 border border-border-color/50">
          {saving ? (
            <>
              <span className="h-1.5 w-1.5 rounded-full bg-accent animate-pulse" />
              <span className="text-accent font-medium">Saving…</span>
            </>
          ) : isDirty ? (
            <>
              <span className="h-1.5 w-1.5 rounded-full bg-amber-400" />
              <span className="text-amber-400">Unsaved</span>
            </>
          ) : (
            <>
              <span className="h-1.5 w-1.5 rounded-full bg-emerald-400" />
              <span className="text-muted">Saved</span>
            </>
          )}
        </div>
      </div>

      {/* Document Outline Popover */}
      {showOutline && (
        <DocumentOutline
          content={mdContent}
          onSelectHeading={handleSelectHeading}
          onClose={() => setShowOutline(false)}
        />
      )}

      {/* Editor pane */}
      <div ref={proseRef} className="flex-1 overflow-y-auto min-h-0">
        {viewMode === "live" ? (
          <div className="h-full px-4 py-4">
            <div
              className={`notebook-prose h-full pb-32 transition-all duration-150 ${
                isReadableWidth ? "max-w-3xl mx-auto px-4" : "w-full px-6"
              }`}
            >
              <WysiwygEditor
                ref={editorHandleRef}
                content={mdContent}
                onChange={handleEditorChange}
                mdFilePath={filePath}
              />
            </div>
          </div>
        ) : (
          <MarkdownSourceEditor
            ref={sourceHandleRef}
            content={mdContent}
            onChange={handleEditorChange}
          />
        )}
      </div>
    </div>
  );
}
