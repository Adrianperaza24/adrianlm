import { useEffect, useMemo, useState, type KeyboardEvent, type RefObject } from "react";
import { activeMention, completeMention, isMediaName, mentionRef, rankMentions, type ActiveMention } from "../../lib/mentions";
import { useAssistantStore } from "../../store/assistantStore";
import { useFileIndexStore } from "../../store/fileIndexStore";
import { useFileSystemStore } from "../../store/fileSystemStore";

const LIMIT = 8;

function Highlighted({ text, positions }: { text: string; positions: number[] }) {
  // Runs of matched / unmatched characters, so the name stays one piece of text.
  const set = new Set(positions);
  const chars = [...text];
  const runs: { hit: boolean; text: string }[] = [];
  chars.forEach((ch, i) => {
    const hit = set.has(i);
    const last = runs[runs.length - 1];
    if (last && last.hit === hit) last.text += ch;
    else runs.push({ hit, text: ch });
  });
  return (
    <>
      {runs.map((r, i) => (r.hit ? <mark key={i} className="bg-transparent text-accent">{r.text}</mark> : r.text))}
    </>
  );
}

/**
 * `@`-mention attach for the assistant composer (L9): typing `@lec` lists
 * workspace files; picking one attaches it (media as its transcript).
 */
export function useMentions({
  convKey,
  draft,
  setDraft,
  inputRef,
}: {
  convKey: string;
  draft: string;
  setDraft: (s: string) => void;
  inputRef: RefObject<HTMLTextAreaElement | null>;
}) {
  const attach = useAssistantStore((s) => s.attach);
  const hasWorkspace = useFileSystemStore((s) => !!s.rootPath);
  const { root, entries, status, truncated, ensureLoaded } = useFileIndexStore();

  const [caret, setCaret] = useState(0);
  const [active, setActive] = useState(0);
  // Escape hides the menu for this mention (by its `@` position).
  const [dismissedAt, setDismissedAt] = useState<number | null>(null);

  const mention: ActiveMention | null = useMemo(() => activeMention(draft, caret), [draft, caret]);
  const open = !!mention && mention.start !== dismissedAt;

  useEffect(() => {
    if (open && hasWorkspace) void ensureLoaded();
  }, [open, hasWorkspace, ensureLoaded]);

  const results = useMemo(
    () => (open && mention ? rankMentions(mention.query, entries, LIMIT) : []),
    [open, mention, entries],
  );

  useEffect(() => setActive(0), [mention?.query]);
  useEffect(() => {
    if (!mention) setDismissedAt(null);
  }, [mention]);

  const syncCaret = () => {
    const el = inputRef.current;
    if (el) setCaret(el.selectionStart ?? el.value.length);
  };

  const pick = (i: number) => {
    const r = results[i];
    if (!r || !mention || !root) return;
    attach(convKey, mentionRef(root, r.entry));
    const next = completeMention(draft, mention, r.entry.name);
    setDraft(next.text);
    setCaret(next.caret);
    requestAnimationFrame(() => {
      const el = inputRef.current;
      if (!el) return;
      el.focus();
      el.setSelectionRange(next.caret, next.caret);
    });
  };

  /** True when the key was used by the menu. */
  const onKeyDown = (e: KeyboardEvent<HTMLTextAreaElement>): boolean => {
    if (!open || e.nativeEvent.isComposing) return false;
    if (e.key === "Escape") {
      setDismissedAt(mention!.start);
      return true;
    }
    if (results.length === 0) return false;
    if (e.key === "ArrowDown" || e.key === "ArrowUp") {
      const d = e.key === "ArrowDown" ? 1 : -1;
      setActive((a) => (a + d + results.length) % results.length);
      return true;
    }
    if ((e.key === "Enter" && !e.shiftKey) || e.key === "Tab") {
      pick(active);
      return true;
    }
    return false;
  };

  let hint: string | null = null;
  if (open && results.length === 0) {
    if (!hasWorkspace) hint = "Open a folder to mention its files";
    else if (status === "error") hint = "Could not list the workspace files";
    else if (status === "loading" && entries.length === 0) hint = "Listing files…";
    else if (!mention!.query) hint = "Type to search workspace files";
    else hint = `No file matches “${mention!.query}”`;
  }

  const menu = open ? (
    <div
      role="listbox"
      aria-label="Mention a file"
      className="absolute bottom-full left-2 right-2 z-30 mb-1 overflow-hidden rounded border border-color bg-overlay py-1 shadow-xl"
    >
      {hint && <p className="px-3 py-1.5 text-xs text-muted">{hint}</p>}
      {results.map((r, i) => {
        const media = isMediaName(r.entry.name);
        const dir = r.entry.rel_path.slice(0, r.entry.rel_path.length - r.entry.name.length).replace(/\/$/, "");
        const offset = r.entry.rel_path.length - r.entry.name.length;
        return (
          <button
            key={r.entry.rel_path}
            type="button"
            role="option"
            aria-selected={i === active}
            aria-label={`${r.entry.rel_path}${media ? " (transcript)" : ""}`}
            className={`flex w-full items-baseline gap-2 px-3 py-1 text-left text-xs ${i === active ? "bg-hover text-primary" : "text-secondary"}`}
            onMouseEnter={() => setActive(i)}
            onMouseDown={(e) => e.preventDefault() /* keep the textarea focused */}
            onClick={() => pick(i)}
          >
            <span className="shrink-0 text-muted">{media ? "▶" : "≡"}</span>
            <span className="truncate">
              <Highlighted text={r.entry.name} positions={r.positions.filter((p) => p >= offset).map((p) => p - offset)} />
            </span>
            {dir && <span className="min-w-0 flex-1 truncate text-right text-[10px] text-muted">{dir}</span>}
            {media && <span className="shrink-0 text-[10px] text-muted">transcript</span>}
          </button>
        );
      })}
      {truncated && results.length > 0 && (
        <p className="px-3 pt-1 text-[10px] text-muted">Large workspace: only the first 50,000 entries are searched.</p>
      )}
    </div>
  ) : null;

  return { menu, onKeyDown, syncCaret };
}
