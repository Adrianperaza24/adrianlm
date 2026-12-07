import { useEffect, useLayoutEffect, useRef, useState } from "react";
import type { TabNode } from "flexlayout-react";
import { MarkdownRenderer } from "../notebook/MarkdownRenderer";
import { conversationKey, useAssistantStore, type ChatMsg } from "../../store/assistantStore";
import { useLlmProviderStore } from "../../store/llmProviderStore";
import { listModels } from "../../lib/llm";
import { executeCommand } from "../../commands/commandRegistry";
import { AssistantContextBar } from "./AssistantContextBar";
import { AssistantHistory } from "./AssistantHistory";
import { chatTabName, defaultChatScope, patchTabConfig } from "../../lib/assistantActions";
import { sameScope, type ChatScope } from "../../lib/chats";
import { insertIntoNote, useNoteTarget } from "../../store/noteEditorStore";
import type { SummaryProgress } from "../../lib/llm";
import { linkBareRefs, linkTimestamps } from "../../lib/references";
import { useMentions } from "./AssistantMentions";
import { AssistantCourseBar } from "./AssistantCourseBar";
import { RefLink } from "../notebook/RefLink";
import { linkPassageTimes, passageRef, retrievedSummary } from "../../lib/courseSearch";
import type { StoredRetrieval } from "../../lib/chats";

/**
 * Assistant tab (roadmap L3). All state lives in `assistantStore`, keyed by
 * the tab's conversation id, so moving the tab does not lose the chat.
 */

const selectClass =
  "min-w-0 px-2 py-1 bg-hover border border-subtle rounded text-xs text-primary focus:outline-none focus:border-accent";

function formatUsage(m: ChatMsg): string | null {
  const parts: string[] = [];
  if (m.model) parts.push(m.model);
  if (m.parts && m.parts > 1) parts.push(`${m.parts} parts`);
  if (m.usage?.outputTokens != null) parts.push(`${m.usage.outputTokens} tokens`);
  if (m.status === "cancelled") parts.push("stopped");
  return parts.length ? parts.join(" · ") : null;
}

/** Status line for a running transcript summary. */
export function progressLabel(p: SummaryProgress): string {
  switch (p.stage) {
    case "map":
      return p.done < p.total ? `Reading part ${p.done + 1} of ${p.total}…` : `Read all ${p.total} parts`;
    case "reduce":
      return p.done < p.total ? `Merging notes ${p.done + 1} of ${p.total}…` : "Notes merged";
    case "final":
      return "Writing the summary…";
  }
}

const baseName = (p: string) => p.split("/").pop() ?? p;

function MessageActions({ content }: { content: string }) {
  const target = useNoteTarget();
  const [note, setNote] = useState<string | null>(null);
  useEffect(() => {
    if (!note) return;
    const t = setTimeout(() => setNote(null), 2500);
    return () => clearTimeout(t);
  }, [note]);

  const btn = "rounded px-1.5 py-0.5 text-[11px] text-muted hover:bg-hover hover:text-primary disabled:opacity-40 disabled:hover:bg-transparent";
  return (
    <div className="flex items-center gap-1">
      <button
        type="button"
        className={btn}
        disabled={!target}
        title={target ? `Insert at the cursor in ${baseName(target.path)}` : "Open a note and click where the text should go"}
        // Keep focus (and the note's cursor) where it is.
        onMouseDown={(e) => e.preventDefault()}
        onClick={() => {
          const path = insertIntoNote(content);
          setNote(path ? `Inserted into ${baseName(path)}` : "No note to insert into");
        }}
      >
        Insert into note
      </button>
      <button
        type="button"
        className={btn}
        onClick={() =>
          navigator.clipboard.writeText(content).then(
            () => setNote("Copied"),
            () => setNote("Copy failed"),
          )
        }
      >
        Copy
      </button>
      {note && <span role="status" className="text-[11px] text-muted">{note}</span>}
    </div>
  );
}

/** "Retrieved: 8 passages" above a reply (R5): what "Search course" put into the prompt. */
function RetrievedRow({ r }: { r: StoredRetrieval }) {
  return (
    <details className="group text-xs text-muted">
      <summary className="cursor-pointer select-none list-none hover:text-secondary">
        <span className="inline-block transition-transform group-open:rotate-90 mr-1">›</span>
        {retrievedSummary(r)}
        {r.warning && <span className="ml-1 text-amber-400" title={r.warning}>⚠</span>}
      </summary>
      <div className="mt-1 flex flex-col gap-0.5 pl-3 border-l border-subtle">
        {r.warning && <span className="text-amber-400">{r.warning}</span>}
        {r.passages.length === 0 && r.mode !== "none" && <span>Nothing in the course matched the question.</span>}
        {r.passages.map((p, i) => (
          <span key={`${p.path}#${p.anchor ?? ""}#${i}`} className="truncate" title={p.label}>
            <span className="mr-1 text-[10px] uppercase tracking-wide">{p.kind === "transcript" ? "▶" : p.kind === "pdf" ? "▤" : "¶"}</span>
            <RefLink parsed={passageRef(p)}>{p.label}</RefLink>
          </span>
        ))}
      </div>
    </details>
  );
}

function AssistantMessage({ m }: { m: ChatMsg }) {
  const thinking = m.status === "streaming" && !m.content;
  const p = m.status === "streaming" && !m.content ? m.progress : null;
  return (
    <div className="flex flex-col gap-1.5">
      {m.retrieved && <RetrievedRow r={m.retrieved} />}
      {m.reasoning && (
        <details className="group text-xs text-muted" open={thinking}>
          <summary className="cursor-pointer select-none list-none hover:text-secondary">
            <span className="inline-block transition-transform group-open:rotate-90 mr-1">›</span>
            {thinking ? "Thinking…" : "Reasoning"}
          </summary>
          <div className="mt-1 pl-3 border-l border-subtle whitespace-pre-wrap leading-relaxed">{m.reasoning}</div>
        </details>
      )}
      {m.content ? (
        <div className="chat-prose notebook-prose select-text">
          <MarkdownRenderer
            content={linkBareRefs(m.source ? linkTimestamps(m.content, m.source) : m.retrieved ? linkPassageTimes(m.content, m.retrieved) : m.content)}
            references
          />
        </div>
      ) : (
        m.status === "streaming" &&
        !m.reasoning &&
        (p ? (
          <div className="flex flex-col gap-1">
            <span className="text-xs text-muted animate-pulse">{progressLabel(p)}</span>
            {p.stage === "map" && p.total > 1 && (
              <div className="h-1 w-40 overflow-hidden rounded-full bg-overlay">
                <div className="h-full rounded-full bg-accent transition-all" style={{ width: `${(p.done / p.total) * 100}%` }} />
              </div>
            )}
          </div>
        ) : (
          <span className="text-xs text-muted animate-pulse">{m.note ?? "Waiting for the model…"}</span>
        ))
      )}
      {m.status === "error" && (
        <p role="alert" className="text-xs text-red-400 break-words">{m.error}</p>
      )}
      {m.status !== "streaming" && m.content.trim() && <MessageActions content={m.content} />}
      {m.status !== "streaming" && formatUsage(m) && (
        <span className="text-[11px] text-muted">{formatUsage(m)}</span>
      )}
    </div>
  );
}

export function AssistantTab({ node }: { node: TabNode }) {
  const key = conversationKey(node);
  const conv = useAssistantStore((s) => s.conversations[key]);
  const { ensure, setProvider, setModel, send, stop, clear, setScope, openChat } = useAssistantStore();
  const { providers, loaded, load } = useLlmProviderStore();

  const [draft, setDraft] = useState("");
  const [models, setModels] = useState<string[]>([]);
  const scrollRef = useRef<HTMLDivElement>(null);
  const stickToBottom = useRef(true);
  const inputRef = useRef<HTMLTextAreaElement>(null);
  const mentions = useMentions({ convKey: key, draft, setDraft, inputRef });

  useEffect(() => {
    if (!loaded) void load().catch(() => {});
  }, [loaded, load]);

  // Create after providers are known, so the default provider is filled in.
  useEffect(() => {
    if (loaded) ensure(key);
  }, [loaded, key, ensure]);

  // Saved chat (L7): after a restart the conversation is gone from memory;
  // the tab config still names its chat, so load it. A new tab gets the
  // course of the file being worked on.
  const cfg = node.getConfig() as { chatId?: unknown; scope?: ChatScope } | undefined;
  const restoring = useRef(false);
  useEffect(() => {
    if (!conv || conv.scope || restoring.current) return;
    restoring.current = true;
    const savedScope = cfg?.scope;
    const savedId = typeof cfg?.chatId === "string" ? cfg.chatId : null;
    if (savedScope && (savedScope.kind === "global" || savedScope.kind === "course")) {
      setScope(key, savedScope);
      if (savedId && conv.messages.length === 0) {
        openChat(key, savedScope, savedId)
          .catch(() => {}) // deleted or moved: start empty in the same course
          .finally(() => (restoring.current = false));
        return;
      }
      restoring.current = false;
    } else {
      defaultChatScope()
        .then((s) => setScope(key, s))
        .finally(() => (restoring.current = false));
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [conv?.scope, key]);

  // Keep the tab config pointing at the current chat, so it survives restarts.
  const chatId = conv?.chatId ?? null;
  const scope = conv?.scope ?? null;
  const title = conv?.title ?? null;
  useEffect(() => {
    if (!scope || restoring.current) return;
    const curId = typeof cfg?.chatId === "string" ? cfg.chatId : null;
    const name = chatTabName(title);
    const nodeName = (node as { getName?: () => string }).getName?.();
    if (curId === chatId && sameScope(cfg?.scope ?? null, scope) && nodeName === name) return;
    patchTabConfig(node, { chatId, scope }, name);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [chatId, scope, title]);

  // A conversation created before any provider existed: adopt the first one.
  useEffect(() => {
    if (conv && !conv.providerId && providers.length) setProvider(key, (providers.find((p) => p.defaultModel) ?? providers[0]).id);
  }, [conv, providers, key, setProvider]);

  const providerId = conv?.providerId ?? null;
  useEffect(() => {
    setModels([]);
    if (!providerId) return;
    let live = true;
    listModels(providerId)
      .then((m) => live && setModels(m))
      .catch(() => {}); // unreachable provider: free text still works
    return () => {
      live = false;
    };
  }, [providerId]);

  const messages = conv?.messages ?? [];
  const last = messages[messages.length - 1];
  useLayoutEffect(() => {
    const el = scrollRef.current;
    if (el && stickToBottom.current) el.scrollTop = el.scrollHeight;
  }, [messages.length, last?.content, last?.reasoning, last?.status]);

  const streaming = !!conv?.requestId;

  const submit = () => {
    if (!conv || streaming || !draft.trim()) return;
    stickToBottom.current = true;
    send(key, draft);
    setDraft("");
  };

  if (!loaded || !conv) {
    return <div className="flex h-full items-center justify-center text-xs text-muted bg-surface">Loading…</div>;
  }

  return (
    <div className="flex h-full flex-col bg-surface text-primary">
      {/* Header: provider + model */}
      <div className="flex items-center gap-1.5 border-b border-subtle px-2 py-1.5">
        <select
          aria-label="Provider"
          className={`${selectClass} max-w-[40%]`}
          value={providerId ?? ""}
          disabled={streaming || providers.length === 0}
          onChange={(e) => setProvider(key, e.target.value)}
        >
          {providers.length === 0 && <option value="">No providers</option>}
          {providers.map((p) => (
            <option key={p.id} value={p.id}>{p.label}</option>
          ))}
        </select>
        <input
          aria-label="Model"
          className={`${selectClass} flex-1`}
          list={`assistant-models-${key}`}
          placeholder="Model"
          spellCheck={false}
          disabled={streaming}
          value={conv.model ?? ""}
          onChange={(e) => setModel(key, e.target.value)}
        />
        <datalist id={`assistant-models-${key}`}>
          {models.map((m) => (
            <option key={m} value={m} />
          ))}
        </datalist>
        <AssistantHistory convKey={key} conv={conv} />
        <button
          type="button"
          title="New chat"
          className="shrink-0 rounded px-1.5 py-1 text-xs text-secondary hover:bg-hover hover:text-primary disabled:opacity-40"
          disabled={messages.length === 0}
          onClick={() => clear(key)}
        >
          New
        </button>
      </div>

      <AssistantCourseBar convKey={key} conv={conv} />

      {conv.warning && (
        <div className="border-b border-subtle bg-amber-500/10 px-3 py-1.5 text-[11px] text-amber-400">{conv.warning}</div>
      )}

      {/* Messages */}
      <div
        ref={scrollRef}
        className="flex-1 overflow-y-auto px-3 py-3"
        onScroll={(e) => {
          const el = e.currentTarget;
          stickToBottom.current = el.scrollHeight - el.scrollTop - el.clientHeight < 40;
        }}
      >
        {messages.length === 0 ? (
          <div className="flex h-full flex-col items-center justify-center gap-2 text-center text-xs text-muted">
            {providers.length === 0 ? (
              <>
                <span>No AI provider configured.</span>
                <button
                  type="button"
                  className="rounded border border-subtle px-2.5 py-1 text-secondary hover:bg-hover hover:text-primary"
                  onClick={() => executeCommand("settings.aiProviders")}
                >
                  Add a provider
                </button>
              </>
            ) : (
              <span>Ask anything, or summarize a transcript from + Attach. Enter sends, Shift+Enter adds a line.</span>
            )}
          </div>
        ) : (
          <div className="flex flex-col gap-4">
            {messages.map((m) =>
              m.role === "user" ? (
                <div key={m.id} className="self-end max-w-[85%] rounded-lg bg-hover px-3 py-2 text-[13px] whitespace-pre-wrap break-words select-text">
                  {m.content}
                </div>
              ) : (
                <AssistantMessage key={m.id} m={m} />
              ),
            )}
          </div>
        )}
      </div>

      {/* Attachments + composer */}
      <div className="border-t border-subtle">
        <AssistantContextBar convKey={key} conv={conv} />
      </div>
      <form
        className="relative p-2"
        onSubmit={(e) => {
          e.preventDefault();
          submit();
        }}
      >
        {mentions.menu}
        <div className="flex items-end gap-2 rounded border border-subtle bg-hover px-2 py-1.5 focus-within:border-accent">
          <textarea
            ref={inputRef}
            aria-label="Message"
            rows={Math.min(8, Math.max(1, draft.split("\n").length))}
            className="flex-1 resize-none bg-transparent text-[13px] text-primary placeholder:text-muted focus:outline-none"
            placeholder={conv.providerId ? "Message the assistant (@ to attach a file)" : "Add a provider first"}
            value={draft}
            onChange={(e) => {
              setDraft(e.target.value);
              mentions.syncCaret();
            }}
            onSelect={mentions.syncCaret}
            onKeyDown={(e) => {
              if (mentions.onKeyDown(e)) {
                e.preventDefault();
                return;
              }
              if (e.key === "Enter" && !e.shiftKey && !e.nativeEvent.isComposing) {
                e.preventDefault();
                submit();
              }
            }}
          />
          {streaming ? (
            <button
              type="button"
              className="shrink-0 rounded border border-subtle px-2.5 py-1 text-xs text-primary hover:bg-surface"
              onClick={() => stop(key)}
            >
              Stop
            </button>
          ) : (
            <button
              type="submit"
              disabled={!draft.trim() || !conv.providerId}
              className="shrink-0 rounded bg-accent px-2.5 py-1 text-xs font-medium text-white hover:bg-accent/85 disabled:opacity-50 disabled:cursor-not-allowed"
            >
              Send
            </button>
          )}
        </div>
      </form>
    </div>
  );
}
