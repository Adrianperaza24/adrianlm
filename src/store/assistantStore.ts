import { create } from "zustand";
import type { TabNode } from "flexlayout-react";
import {
  streamChat,
  summarizeTranscript,
  type Channel,
  type ChatHandle,
  type ChatMessage,
  type ContextRef,
  type ContextReport,
  type Retrieval,
  type SummaryProgress,
  type Usage,
} from "../lib/llm";
import { AUTO_UPDATE_MAX_FILES, canAutoUpdate, pendingFiles, useCourseIndexStore } from "./courseIndexStore";
import { useLlmProviderStore } from "./llmProviderStore";
import {
  appendChat,
  deleteChat as deleteChatFile,
  loadChat as loadChatFile,
  newChatId,
  sameScope,
  type ChatScope,
  type StoredMessage,
  type StoredRetrieval,
} from "../lib/chats";

/**
 * Assistant conversations (roadmap L3), kept outside the tab component so a
 * conversation, including a stream in progress, survives the tab being
 * moved, popped out or docked back (FlexLayout remounts the component).
 * Each finished turn is saved through Rust (L7): per course in
 * `<course>/.adrianlm/chats/`, or globally without a workspace.
 */

export type MsgStatus = "streaming" | "done" | "cancelled" | "error";

export interface ChatMsg {
  id: string;
  role: "user" | "assistant";
  content: string;
  /** Thinking-model reasoning, shown collapsed. */
  reasoning: string;
  status: MsgStatus;
  error?: string;
  model?: string;
  usage?: Usage | null;
  /** Transcript summary (L5): where the map-reduce is while it runs. */
  progress?: SummaryProgress | null;
  /** Summary: number of transcript parts. */
  parts?: number;
  /** Summary (L8): the media file its [mm:ss] timestamps link to. */
  source?: string;
  /** "Search course" (R5): the passages put into the prompt. */
  retrieved?: StoredRetrieval;
  /** What happens before the reply starts (e.g. updating the course index). */
  note?: string | null;
}

export interface Conversation {
  providerId: string | null;
  model: string | null;
  messages: ChatMsg[];
  /** Set while a reply streams. */
  requestId: string | null;
  /** Non-blocking warning from the last request (e.g. transcription running). */
  warning: string | null;
  /** Attached context (L4). Stays attached for every turn until removed;
   *  Rust re-reads the files on each send. */
  attachments: ContextRef[];
  /** What the last send actually included. */
  lastContext: ContextReport | null;
  /** Where the chat is saved (L7). Null until resolved; nothing is saved before. */
  scope: ChatScope | null;
  /** Saved chat id; set on the first save. */
  chatId: string | null;
  title: string | null;
  /** Messages already written (the rest are saved after the next turn). */
  savedCount: number;
  /** Search the course index for each question (R5); course chats only. */
  searchCourse: boolean;
}

/** Same source (selections: same text from the same file). */
export function sameRef(a: ContextRef, b: ContextRef): boolean {
  if (a.kind !== b.kind) return false;
  if (a.kind === "file" && b.kind === "file") return a.path === b.path;
  if (a.kind === "transcript" && b.kind === "transcript")
    return a.mediaPath === b.mediaPath && (a.startSec ?? null) === (b.startSec ?? null) && (a.endSec ?? null) === (b.endSec ?? null);
  if (a.kind === "selection" && b.kind === "selection") return a.path === b.path && a.text === b.text;
  return false;
}

const baseName = (p: string) => p.split("/").pop() ?? p;

/** Chip text before Rust has reported on the attachment. */
export function refLabel(r: ContextRef): string {
  switch (r.kind) {
    case "file":
      return baseName(r.path);
    case "transcript":
      return `${baseName(r.mediaPath)} · transcript`;
    case "selection":
      return `Selection · ${r.text.trim().length} chars${r.path ? ` · ${baseName(r.path)}` : ""}`;
  }
}

/** Tab → conversation key: the tab's `conversationId` config, else its node id. */
export function conversationKey(node: Pick<TabNode, "getConfig" | "getId">): string {
  const id = (node.getConfig() as { conversationId?: unknown } | undefined)?.conversationId;
  return typeof id === "string" && id ? id : node.getId();
}

export function newConversationId(): string {
  return `conv-${crypto.randomUUID()}`;
}

/** Messages sent to the model: failed or empty replies are left out. */
export function historyFor(messages: ChatMsg[]): ChatMessage[] {
  return messages
    .filter((m) => m.role === "user" || (m.status !== "error" && m.content.trim() !== ""))
    .map((m) => ({ role: m.role, content: m.content }));
}

/** Delay between UI updates while streaming (deltas are batched). */
const FLUSH_MS = 40;

const cancels = new Map<string, () => Promise<boolean>>();
const pending = new Map<string, { content: string; reasoning: string; timer: ReturnType<typeof setTimeout> | null }>();

function msgId(): string {
  return crypto.randomUUID();
}

function emptyConversation(): Conversation {
  const providers = useLlmProviderStore.getState().providers;
  const p = providers.find((x) => x.defaultModel) ?? providers[0];
  return {
    providerId: p?.id ?? null,
    model: p?.defaultModel ?? null,
    messages: [],
    requestId: null,
    warning: null,
    attachments: [],
    lastContext: null,
    scope: null,
    chatId: null,
    title: null,
    savedCount: 0,
    searchCourse: false,
  };
}

/** The part of a retrieval report kept with the reply (and saved). */
export function toStoredRetrieval(r: Retrieval): StoredRetrieval {
  return {
    mode: r.mode,
    tokens: r.tokens,
    ...(r.warning ? { warning: r.warning } : {}),
    passages: r.passages.map((p) => ({
      path: p.path,
      kind: p.kind,
      label: p.label,
      ...(p.anchor ? { anchor: p.anchor } : {}),
      ...(p.start != null ? { start: p.start } : {}),
      ...(p.end != null ? { end: p.end } : {}),
    })),
  };
}

/** The course "Search course" searches, or null when it is off or the chat is global. */
export function searchedCourse(c: Pick<Conversation, "searchCourse" | "scope">): string | null {
  return c.searchCourse && c.scope?.kind === "course" ? c.scope.path : null;
}

function toStored(m: ChatMsg): StoredMessage {
  return {
    id: m.id,
    role: m.role,
    content: m.content,
    reasoning: m.reasoning,
    status: m.status === "streaming" ? "cancelled" : m.status,
    ...(m.error ? { error: m.error } : {}),
    ...(m.model ? { model: m.model } : {}),
    ...(m.usage ? { usage: m.usage } : {}),
    ...(m.parts ? { parts: m.parts } : {}),
    ...(m.source ? { source: m.source } : {}),
    ...(m.retrieved ? { retrieved: m.retrieved } : {}),
  };
}

function fromStored(m: StoredMessage): ChatMsg {
  return {
    id: m.id,
    role: m.role,
    content: m.content,
    reasoning: m.reasoning ?? "",
    status: m.status,
    ...(m.error ? { error: m.error } : {}),
    ...(m.model ? { model: m.model } : {}),
    ...(m.usage ? { usage: m.usage } : {}),
    ...(m.parts ? { parts: m.parts } : {}),
    ...(m.source ? { source: m.source } : {}),
    ...(m.retrieved ? { retrieved: m.retrieved } : {}),
  };
}

interface AssistantStore {
  conversations: Record<string, Conversation>;
  /** Create the conversation for `key` if missing. */
  ensure: (key: string) => void;
  setProvider: (key: string, providerId: string) => void;
  setModel: (key: string, model: string) => void;
  attach: (key: string, ref: ContextRef) => void;
  detach: (key: string, index: number) => void;
  /** Turn "Search course" on or off (R5). */
  setSearchCourse: (key: string, on: boolean) => void;
  send: (key: string, text: string) => void;
  /** Summarize a media file's transcript into this conversation (L5). */
  summarize: (key: string, mediaPath: string) => void;
  stop: (key: string) => void;
  clear: (key: string) => void;
  /** Where new turns are saved. Starts a new chat if the scope changes. */
  setScope: (key: string, scope: ChatScope) => void;
  /** Write unsaved messages (called after every turn). */
  persist: (key: string) => Promise<void>;
  /** Replace the conversation with a saved chat. */
  openChat: (key: string, scope: ChatScope, id: string) => Promise<void>;
  /** Delete a saved chat; a conversation showing it starts over. */
  deleteChat: (scope: ChatScope, id: string) => Promise<void>;
  /** A chat was renamed in the history list. */
  renamed: (scope: ChatScope, id: string, title: string) => void;
  /** Tab closed: stop any stream and forget the conversation. */
  dispose: (key: string) => void;
}

export const useAssistantStore = create<AssistantStore>((set, get) => {
  const patch = (key: string, fn: (c: Conversation) => Partial<Conversation>) =>
    set((s) => {
      const c = s.conversations[key];
      return c ? { conversations: { ...s.conversations, [key]: { ...c, ...fn(c) } } } : s;
    });

  const patchMsg = (key: string, id: string, fn: (m: ChatMsg) => Partial<ChatMsg>) =>
    patch(key, (c) => ({ messages: c.messages.map((m) => (m.id === id ? { ...m, ...fn(m) } : m)) }));

  const flush = (key: string, id: string) => {
    const p = pending.get(id);
    if (!p) return;
    if (p.timer) clearTimeout(p.timer);
    pending.delete(id);
    if (p.content || p.reasoning) {
      patchMsg(key, id, (m) => ({ content: m.content + p.content, reasoning: m.reasoning + p.reasoning }));
    }
  };

  const queue = (key: string, id: string, delta: string, channel: Channel) => {
    let p = pending.get(id);
    if (!p) {
      p = { content: "", reasoning: "", timer: null };
      pending.set(id, p);
    }
    if (channel === "reasoning") p.reasoning += delta;
    else p.content += delta;
    if (!p.timer) p.timer = setTimeout(() => flush(key, id), FLUSH_MS);
  };

  /** Append the user message and an empty reply; null (with an error reply) without a provider. */
  const begin = (key: string, c: Conversation, text: string): ChatMsg | null => {
    const user: ChatMsg = { id: msgId(), role: "user", content: text, reasoning: "", status: "done" };
    const reply: ChatMsg = { id: msgId(), role: "assistant", content: "", reasoning: "", status: "streaming" };
    if (!c.providerId) {
      patch(key, () => ({
        messages: [...c.messages, user, { ...reply, status: "error", error: "No provider selected. Add one in AI Providers." }],
      }));
      return null;
    }
    patch(key, () => ({ messages: [...c.messages, user, reply], warning: null }));
    return reply;
  };

  /** Follow a started request until it ends. */
  const track = <S,>(key: string, replyId: string, h: ChatHandle<S>, onStarted: (s: S) => void) => {
    cancels.set(key, h.cancel);
    patch(key, () => ({ requestId: h.requestId }));
    h.started.then(onStarted).catch(() => {}); // reported through `done`
    h.done
      .then((outcome) => {
        flush(key, replyId);
        patchMsg(key, replyId, () => ({ status: outcome.cancelled ? "cancelled" : "done", usage: outcome.usage, progress: null, note: null }));
      })
      .catch((e: unknown) => {
        flush(key, replyId);
        patchMsg(key, replyId, () => ({ status: "error", error: e instanceof Error ? e.message : String(e), progress: null, note: null }));
      })
      .finally(() => {
        cancels.delete(key);
        patch(key, (cur) => (cur.requestId === h.requestId ? { requestId: null } : {}));
        void get().persist(key);
      });
  };

  /**
   * Before a "Search course" question: bring the index up to date when only
   * a few files changed (scope R-D3). Stop works meanwhile. Returns false
   * when the user stopped.
   */
  const prepareIndex = async (key: string, replyId: string, course: string): Promise<boolean> => {
    const prep = `prep-${replyId}`;
    const idx = useCourseIndexStore.getState();
    let stopped = false;
    let updating = false;
    cancels.set(key, async () => {
      stopped = true;
      if (updating) await idx.cancel(course).catch(() => {});
      return true;
    });
    patch(key, () => ({ requestId: prep }));
    patchMsg(key, replyId, () => ({ note: "Checking the course index…" }));
    try {
      const status = await idx.refresh(course);
      const n = pendingFiles(status);
      if (!stopped && canAutoUpdate(status)) {
        patchMsg(key, replyId, () => ({ note: `Updating the course index (${n} ${n === 1 ? "file" : "files"} changed)…` }));
        updating = true;
        await idx.start(course).catch((e: unknown) => {
          patch(key, () => ({ warning: `The course index was not updated: ${e instanceof Error ? e.message : String(e)}` }));
        });
        updating = false;
      } else if (status.exists && !status.stale && !status.running && n > AUTO_UPDATE_MAX_FILES) {
        patch(key, () => ({ warning: `${n} files changed since the course was indexed; Update the index to search them.` }));
      }
    } catch {
      // Status unavailable: llm_chat reports the problem.
    }
    if (cancels.has(key)) cancels.delete(key);
    patch(key, (cur) => (cur.requestId === prep ? { requestId: null } : {}));
    if (stopped) {
      patchMsg(key, replyId, () => ({ status: "cancelled", note: null }));
      void get().persist(key);
      return false;
    }
    patchMsg(key, replyId, () => ({ note: "Searching the course…" }));
    return true;
  };

  return {
    conversations: {},

    ensure: (key) => {
      if (get().conversations[key]) return;
      set((s) => ({ conversations: { ...s.conversations, [key]: emptyConversation() } }));
    },

    setProvider: (key, providerId) => {
      const p = useLlmProviderStore.getState().providers.find((x) => x.id === providerId);
      patch(key, () => ({ providerId, model: p?.defaultModel ?? null }));
    },

    setModel: (key, model) => patch(key, () => ({ model: model.trim() || null })),

    attach: (key, ref) =>
      patch(key, (c) => (c.attachments.some((a) => sameRef(a, ref)) ? {} : { attachments: [...c.attachments, ref] })),

    detach: (key, index) => patch(key, (c) => ({ attachments: c.attachments.filter((_, i) => i !== index) })),

    setSearchCourse: (key, on) => patch(key, () => ({ searchCourse: on })),

    send: (key, text) => {
      const c = get().conversations[key];
      const body = text.trim();
      if (!c || !body || c.requestId) return;
      const reply = begin(key, c, body);
      if (!reply) return;
      const course = searchedCourse(c);
      const go = () => {
        const cur = get().conversations[key];
        if (!cur?.messages.some((m) => m.id === reply.id)) return; // cleared meanwhile
        const h = streamChat({
          providerId: cur.providerId!,
          model: cur.model ?? undefined,
          // The new user message; the empty reply is left out.
          messages: historyFor(cur.messages),
          contextRefs: cur.attachments,
          retrieval: course ? { path: course } : null,
          onDelta: (delta, channel) => queue(key, reply.id, delta, channel),
        });
        track(key, reply.id, h, (s) => {
          patchMsg(key, reply.id, () => ({
            model: s.model,
            note: null,
            ...(s.retrieval ? { retrieved: toStoredRetrieval(s.retrieval) } : {}),
          }));
          patch(key, () => ({ lastContext: s.context, ...(s.warning ? { warning: s.warning } : {}) }));
        });
      };
      if (!course) return go();
      void prepareIndex(key, reply.id, course).then((ok) => ok && go());
    },

    summarize: (key, mediaPath) => {
      const c = get().conversations[key];
      if (!c || c.requestId) return;
      const reply = begin(key, c, `Summarize the transcript of ${baseName(mediaPath)}`);
      if (!reply) return;
      patchMsg(key, reply.id, () => ({ source: mediaPath }));
      const h = summarizeTranscript({
        providerId: c.providerId!,
        model: c.model ?? undefined,
        mediaPath,
        onDelta: (delta, channel) => queue(key, reply.id, delta, channel),
        onProgress: (progress) => patchMsg(key, reply.id, () => ({ progress })),
      });
      track(key, reply.id, h, (s) => {
        patchMsg(key, reply.id, () => ({ model: s.model, parts: s.parts }));
        if (s.warning) patch(key, () => ({ warning: s.warning }));
      });
    },

    stop: (key) => {
      void cancels.get(key)?.();
    },

    clear: (key) => {
      get().stop(key);
      patch(key, () => ({ messages: [], warning: null, lastContext: null, chatId: null, title: null, savedCount: 0 }));
    },

    setScope: (key, scope) =>
      patch(key, (c) =>
        sameScope(c.scope, scope) ? {} : c.chatId ? { scope, chatId: null, title: null, savedCount: 0, messages: [] } : { scope },
      ),

    persist: async (key) => {
      const c = get().conversations[key];
      if (!c?.scope || c.requestId) return;
      const pending = c.messages.slice(c.savedCount);
      if (pending.length === 0 || pending.some((m) => m.status === "streaming")) return;
      const chatId = c.chatId ?? newChatId();
      const scope = c.scope;
      if (!c.chatId) patch(key, () => ({ chatId }));
      try {
        const summary = await appendChat(
          scope,
          chatId,
          { providerId: c.providerId, model: c.model, attachments: c.attachments, searchCourse: c.searchCourse },
          pending.map(toStored),
        );
        // Still the same chat (not cleared or switched meanwhile)?
        patch(key, (cur) =>
          cur.chatId === chatId && sameScope(cur.scope, scope)
            ? { savedCount: Math.max(cur.savedCount, c.savedCount + pending.length), title: summary.title }
            : {},
        );
      } catch (e) {
        patch(key, () => ({ warning: `Chat not saved: ${e instanceof Error ? e.message : String(e)}` }));
      }
    },

    openChat: async (key, scope, id) => {
      const c = get().conversations[key];
      if (!c || c.requestId) return;
      const chat = await loadChatFile(scope, id);
      const providers = useLlmProviderStore.getState().providers;
      const known = chat.providerId && providers.some((p) => p.id === chat.providerId);
      const messages = chat.messages.map(fromStored);
      patch(key, () => ({
        scope,
        chatId: chat.id,
        title: chat.title,
        messages,
        savedCount: messages.length,
        attachments: chat.attachments ?? [],
        searchCourse: chat.searchCourse ?? false,
        lastContext: null,
        warning: null,
        ...(known ? { providerId: chat.providerId, model: chat.model } : {}),
      }));
    },

    deleteChat: async (scope, id) => {
      await deleteChatFile(scope, id);
      for (const [key, c] of Object.entries(get().conversations)) {
        if (c.chatId === id && sameScope(c.scope, scope)) {
          get().stop(key);
          patch(key, () => ({ messages: [], chatId: null, title: null, savedCount: 0, lastContext: null, warning: null }));
        }
      }
    },

    renamed: (scope, id, title) => {
      for (const [key, c] of Object.entries(get().conversations)) {
        if (c.chatId === id && sameScope(c.scope, scope)) patch(key, () => ({ title }));
      }
    },

    dispose: (key) => {
      get().stop(key);
      set((s) => {
        const { [key]: _gone, ...rest } = s.conversations;
        return { conversations: rest };
      });
    },
  };
});
