import { useEffect, useRef, useState } from "react";
import { previewContext, type ContextItemReport, type ContextRef, type ContextReport } from "../../lib/llm";
import { isMediaTab, isNoteTab, openFileTabs, type OpenFileTab } from "../../lib/openTabs";
import { historyFor, refLabel, useAssistantStore, type Conversation } from "../../store/assistantStore";
import { useLayoutStore } from "../../store/layoutStore";
import { useSelectionStore } from "../../store/selectionStore";
import { openReference } from "../../lib/references";
import { canRoute } from "../../lib/tabRouter";

/**
 * Attached context for one conversation (L4): chips, an attach menu and the
 * token-budget warning. Rust computes the budget (`llm_preview_context`);
 * the same numbers apply when the message is sent.
 */

function fmtTokens(n: number): string {
  return n < 1000 ? `${n}` : `${(n / 1000).toFixed(n < 10_000 ? 1 : 0)}k`;
}

/** The file a chip opens (L8): the note, the media of a transcript, or the selection's file. */
function chipTarget(r: ContextRef): string | null {
  const p = r.kind === "transcript" ? r.mediaPath : r.path;
  return p && canRoute(p) ? p : null;
}

function chipTitle(r: ContextRef, item: ContextItemReport | undefined): string {
  const src = r.kind === "file" ? r.path : r.kind === "transcript" ? r.mediaPath : r.text.slice(0, 300);
  if (!item) return src;
  if (item.error) return `${src}\n${item.error}`;
  const size = `~${fmtTokens(item.tokens)} tokens`;
  return item.truncated ? `${src}\n${size}, only ~${fmtTokens(item.usedTokens)} fit` : `${src}\n${size}`;
}

function MenuItem({ label, hint, onClick }: { label: string; hint?: string; onClick: () => void }) {
  return (
    <button
      type="button"
      onClick={onClick}
      className="flex w-full items-center gap-2 px-3 py-1.5 text-left text-xs text-secondary hover:bg-hover hover:text-primary"
    >
      <span className="flex-1 truncate">{label}</span>
      {hint && <span className="shrink-0 text-[10px] text-muted">{hint}</span>}
    </button>
  );
}

export function AssistantContextBar({ convKey, conv }: { convKey: string; conv: Conversation }) {
  const attach = useAssistantStore((s) => s.attach);
  const summarize = useAssistantStore((s) => s.summarize);
  const detach = useAssistantStore((s) => s.detach);
  const selection = useSelectionStore((s) => s.selection);
  const [menuOpen, setMenuOpen] = useState(false);
  const [tabs, setTabs] = useState<OpenFileTab[]>([]);
  const [report, setReport] = useState<ContextReport | null>(null);
  const menuRef = useRef<HTMLDivElement>(null);

  const { attachments, providerId, messages } = conv;
  const streaming = !!conv.requestId;

  // Budget preview: attachments, provider or conversation length changed.
  const historyKey = `${messages.length}:${messages[messages.length - 1]?.status ?? ""}`;
  useEffect(() => {
    if (!providerId || attachments.length === 0) {
      setReport(null);
      return;
    }
    let live = true;
    const t = setTimeout(() => {
      previewContext(providerId, attachments, historyFor(messages))
        .then((r) => live && setReport(r))
        .catch(() => live && setReport(null));
    }, 200);
    return () => {
      live = false;
      clearTimeout(t);
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [providerId, attachments, historyKey]);

  useEffect(() => {
    if (!menuOpen) return;
    const close = (e: MouseEvent) => {
      if (menuRef.current && !menuRef.current.contains(e.target as Node)) setMenuOpen(false);
    };
    document.addEventListener("mousedown", close);
    return () => document.removeEventListener("mousedown", close);
  }, [menuOpen]);

  const openMenu = () => {
    setTabs(openFileTabs(useLayoutStore.getState().model));
    setMenuOpen((v) => !v);
  };
  const add = (r: ContextRef) => {
    attach(convKey, r);
    setMenuOpen(false);
  };

  const notes = tabs.filter(isNoteTab);
  const media = tabs.filter(isMediaTab);
  const items = report?.items ?? [];
  const problems = items.filter((i) => i.truncated || i.error).length;

  return (
    <div className="flex flex-col gap-1 px-2 pt-2">
      <div className="flex flex-wrap items-center gap-1">
        {attachments.map((r, i) => {
          const item = items[i];
          const target = chipTarget(r);
          const tone = item?.error
            ? "border-red-400/50 text-red-300"
            : item?.truncated
              ? "border-amber-400/50 text-amber-300"
              : "border-subtle text-secondary";
          return (
            <span
              key={i}
              title={chipTitle(r, item)}
              className={`group flex max-w-[220px] items-center gap-1 rounded border bg-hover px-1.5 py-0.5 text-[11px] ${tone}`}
            >
              <span className="text-muted">{r.kind === "transcript" ? "▶" : r.kind === "selection" ? "❝" : "≡"}</span>
              {target ? (
                <button
                  type="button"
                  className="truncate hover:text-primary hover:underline"
                  title={`Open ${target}`}
                  onClick={() =>
                    openReference(
                      target,
                      r.kind === "transcript" && r.startSec ? { kind: "time", seconds: r.startSec } : null,
                    )
                  }
                >
                  {item?.label ?? refLabel(r)}
                </button>
              ) : (
                <span className="truncate">{item?.label ?? refLabel(r)}</span>
              )}
              {item && !item.error && <span className="shrink-0 text-muted">~{fmtTokens(item.usedTokens)}</span>}
              <button
                type="button"
                aria-label="Remove attachment"
                className="shrink-0 px-0.5 text-muted hover:text-primary"
                onClick={() => detach(convKey, i)}
              >
                ×
              </button>
            </span>
          );
        })}

        <div ref={menuRef} className="relative">
          <button
            type="button"
            disabled={streaming}
            onClick={openMenu}
            className="rounded px-1.5 py-0.5 text-[11px] text-muted hover:bg-hover hover:text-primary disabled:opacity-40"
          >
            + Attach
          </button>
          {menuOpen && (
            <div className="absolute bottom-full left-0 z-20 mb-1 max-h-72 w-64 overflow-y-auto rounded border border-color bg-overlay py-1 shadow-xl">
              {selection && (
                <>
                  <div className="px-3 pb-0.5 pt-1 text-[10px] uppercase tracking-wider text-muted">Selection</div>
                  <MenuItem
                    label={`“${selection.text.trim().slice(0, 40)}${selection.text.trim().length > 40 ? "…" : ""}”`}
                    hint={selection.path.split("/").pop()}
                    onClick={() => add({ kind: "selection", path: selection.path, text: selection.text })}
                  />
                </>
              )}
              {notes.length > 0 && (
                <div className="px-3 pb-0.5 pt-1 text-[10px] uppercase tracking-wider text-muted">Notes</div>
              )}
              {notes.map((t) => (
                <MenuItem key={t.filePath} label={t.name} hint={t.visible ? "open" : undefined} onClick={() => add({ kind: "file", path: t.filePath })} />
              ))}
              {media.length > 0 && (
                <div className="px-3 pb-0.5 pt-1 text-[10px] uppercase tracking-wider text-muted">Transcripts</div>
              )}
              {media.map((t) => (
                <MenuItem
                  key={t.filePath}
                  label={t.name}
                  hint={t.visible ? "open" : undefined}
                  onClick={() => add({ kind: "transcript", mediaPath: t.filePath })}
                />
              ))}
              {media.length > 0 && (
                <div className="px-3 pb-0.5 pt-1 text-[10px] uppercase tracking-wider text-muted">Summarize transcript</div>
              )}
              {media.map((t) => (
                <MenuItem
                  key={`sum-${t.filePath}`}
                  label={`Summarize ${t.name}`}
                  hint="map-reduce"
                  onClick={() => {
                    setMenuOpen(false);
                    summarize(convKey, t.filePath);
                  }}
                />
              ))}
              {!selection && notes.length === 0 && media.length === 0 && (
                <p className="px-3 py-2 text-xs text-muted">
                  Open a note or a transcribed media file, or select text in one, to attach it.
                </p>
              )}
            </div>
          )}
        </div>
      </div>

      {report?.overBudget && (
        <p role="status" className="text-[11px] text-amber-400">
          {report.availableTokens === 0
            ? `This conversation already fills the ${fmtTokens(report.contextWindow)}-token context window; attachments are left out. Start a new chat or raise the window in AI Providers.`
            : `Attachments exceed the ${fmtTokens(report.contextWindow)}-token context window: ${problems} will be cut or left out (~${fmtTokens(report.usedTokens)} of ~${fmtTokens(items.reduce((n, i) => n + i.tokens, 0))} tokens fit).`}
        </p>
      )}
      {items.some((i) => i.error && !i.truncated) && (
        <p role="status" className="text-[11px] text-red-400">
          {items.filter((i) => i.error && !i.truncated).map((i) => `${i.label}: ${i.error}`).join(" · ")}
        </p>
      )}
    </div>
  );
}
