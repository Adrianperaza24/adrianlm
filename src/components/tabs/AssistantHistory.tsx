import { useEffect, useRef, useState } from "react";
import { listChats, relativeTime, renameChat, sameScope, scopeLabel, type ChatScope, type ChatSummary } from "../../lib/chats";
import { useAssistantStore, type Conversation } from "../../store/assistantStore";
import { useFileSystemStore } from "../../store/fileSystemStore";

/**
 * Saved chats of the conversation's course (L7), opened from the assistant
 * header. Switch between the course and global chats, open, rename, delete.
 */
export function AssistantHistory({ convKey, conv }: { convKey: string; conv: Conversation }) {
  const openChat = useAssistantStore((s) => s.openChat);
  const deleteChat = useAssistantStore((s) => s.deleteChat);
  const renamed = useAssistantStore((s) => s.renamed);
  const hasWorkspace = useFileSystemStore((s) => !!s.rootPath);

  const [open, setOpen] = useState(false);
  const [view, setView] = useState<ChatScope | null>(null);
  const [chats, setChats] = useState<ChatSummary[] | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [editing, setEditing] = useState<{ id: string; title: string } | null>(null);
  const [confirmDelete, setConfirmDelete] = useState<string | null>(null);
  const ref = useRef<HTMLDivElement>(null);

  const courseScope = conv.scope?.kind === "course" ? conv.scope : null;
  const shown = view ?? conv.scope;

  const refresh = (scope: ChatScope | null) => {
    if (!scope) return;
    setError(null);
    listChats(scope)
      .then(setChats)
      .catch((e) => {
        setChats([]);
        setError(e instanceof Error ? e.message : String(e));
      });
  };

  useEffect(() => {
    if (open) refresh(shown);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [open, shown?.kind, shown && shown.kind === "course" ? shown.path : null, conv.savedCount]);

  useEffect(() => {
    if (!open) return;
    const close = (e: MouseEvent) => {
      if (ref.current && !ref.current.contains(e.target as Node)) setOpen(false);
    };
    document.addEventListener("mousedown", close);
    return () => document.removeEventListener("mousedown", close);
  }, [open]);

  const toggle = () => {
    setView(null);
    setEditing(null);
    setConfirmDelete(null);
    setOpen((v) => !v);
  };

  const fail = (e: unknown) => setError(e instanceof Error ? e.message : String(e));

  const saveTitle = async () => {
    if (!editing || !shown) return;
    try {
      const title = await renameChat(shown, editing.id, editing.title);
      renamed(shown, editing.id, title);
      setChats((cs) => cs?.map((c) => (c.id === editing.id ? { ...c, title } : c)) ?? cs);
      setEditing(null);
    } catch (e) {
      fail(e);
    }
  };

  const tab = (scope: ChatScope, label: string) => (
    <button
      type="button"
      className={`truncate rounded px-1.5 py-0.5 ${sameScope(shown, scope) ? "bg-hover text-primary" : "text-muted hover:text-primary"}`}
      onClick={() => {
        setView(scope);
        setChats(null);
      }}
    >
      {label}
    </button>
  );

  return (
    <div ref={ref} className="relative shrink-0">
      <button
        type="button"
        title="Saved chats"
        aria-expanded={open}
        disabled={!conv.scope}
        className="rounded px-1.5 py-1 text-xs text-secondary hover:bg-hover hover:text-primary disabled:opacity-40"
        onClick={toggle}
      >
        History
      </button>
      {open && shown && (
        <div className="absolute right-0 top-full z-30 mt-1 flex max-h-96 w-80 flex-col rounded border border-color bg-overlay shadow-xl">
          <div className="flex items-center gap-1 border-b border-subtle px-2 py-1.5 text-[11px]">
            {courseScope && tab(courseScope, `Course · ${scopeLabel(courseScope)}`)}
            {(hasWorkspace || conv.scope?.kind === "global") && tab({ kind: "global" }, "Global")}
          </div>
          <div className="flex-1 overflow-y-auto py-1">
            {error && <p role="alert" className="px-3 py-2 text-xs text-red-400 break-words">{error}</p>}
            {chats === null && !error && <p className="px-3 py-2 text-xs text-muted">Loading…</p>}
            {chats?.length === 0 && !error && (
              <p className="px-3 py-2 text-xs text-muted">No saved chats here yet. Chats are saved after each reply.</p>
            )}
            {chats?.map((c) => {
              const current = c.id === conv.chatId && sameScope(shown, conv.scope);
              if (editing?.id === c.id) {
                return (
                  <form
                    key={c.id}
                    className="flex items-center gap-1 px-2 py-1"
                    onSubmit={(e) => {
                      e.preventDefault();
                      void saveTitle();
                    }}
                  >
                    <input
                      autoFocus
                      aria-label="Chat title"
                      className="min-w-0 flex-1 rounded border border-subtle bg-hover px-1.5 py-0.5 text-xs text-primary focus:border-accent focus:outline-none"
                      value={editing.title}
                      onChange={(e) => setEditing({ id: c.id, title: e.target.value })}
                      onKeyDown={(e) => e.key === "Escape" && setEditing(null)}
                    />
                    <button type="submit" className="rounded px-1.5 py-0.5 text-[11px] text-secondary hover:bg-hover hover:text-primary">
                      Save
                    </button>
                  </form>
                );
              }
              return (
                <div key={c.id} className={`group flex items-center gap-1 px-2 py-1 ${current ? "bg-hover" : "hover:bg-hover"}`}>
                  <button
                    type="button"
                    className="min-w-0 flex-1 text-left"
                    disabled={!!conv.requestId}
                    title={conv.requestId ? "Stop the reply first" : c.title}
                    onClick={() =>
                      openChat(convKey, shown, c.id)
                        .then(() => setOpen(false))
                        .catch(fail)
                    }
                  >
                    <span className={`block truncate text-xs ${current ? "text-primary" : "text-secondary"}`}>{c.title}</span>
                    <span className="block text-[10px] text-muted">
                      {relativeTime(c.updatedAt)} · {c.messageCount} messages{c.model ? ` · ${c.model}` : ""}
                    </span>
                  </button>
                  {confirmDelete === c.id ? (
                    <button
                      type="button"
                      className="shrink-0 rounded px-1.5 py-0.5 text-[11px] text-red-400 hover:bg-red-500/10"
                      onClick={() =>
                        deleteChat(shown, c.id)
                          .then(() => {
                            setConfirmDelete(null);
                            setChats((cs) => cs?.filter((x) => x.id !== c.id) ?? cs);
                          })
                          .catch(fail)
                      }
                    >
                      Delete?
                    </button>
                  ) : (
                    <span className="flex shrink-0 gap-0.5 opacity-0 group-hover:opacity-100 focus-within:opacity-100">
                      <button
                        type="button"
                        className="rounded px-1 py-0.5 text-[11px] text-muted hover:text-primary"
                        onClick={() => setEditing({ id: c.id, title: c.title })}
                      >
                        Rename
                      </button>
                      <button
                        type="button"
                        className="rounded px-1 py-0.5 text-[11px] text-muted hover:text-red-400"
                        onClick={() => setConfirmDelete(c.id)}
                      >
                        Delete
                      </button>
                    </span>
                  )}
                </div>
              );
            })}
          </div>
        </div>
      )}
    </div>
  );
}
