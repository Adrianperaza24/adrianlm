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
  type SummaryProgress,
  type Usage,
} from "../lib/llm";
import { useLlmProviderStore } from "./llmProviderStore";

/**
 * Assistant conversations (roadmap L3), kept outside the tab component so a
 * conversation, including a stream in progress, survives the tab being
 * moved, popped out or docked back (FlexLayout remounts the component).
 * In memory only; persistence per course is L7.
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
  send: (key: string, text: string) => void;
  /** Summarize a media file's transcript into this conversation (L5). */
  summarize: (key: string, mediaPath: string) => void;
  stop: (key: string) => void;
  clear: (key: string) => void;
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
        patchMsg(key, replyId, () => ({ status: outcome.cancelled ? "cancelled" : "done", usage: outcome.usage, progress: null }));
      })
      .catch((e: unknown) => {
        flush(key, replyId);
        patchMsg(key, replyId, () => ({ status: "error", error: e instanceof Error ? e.message : String(e), progress: null }));
      })
      .finally(() => {
        cancels.delete(key);
        patch(key, (cur) => (cur.requestId === h.requestId ? { requestId: null } : {}));
      });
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

    send: (key, text) => {
      const c = get().conversations[key];
      const body = text.trim();
      if (!c || !body || c.requestId) return;
      const reply = begin(key, c, body);
      if (!reply) return;
      const h = streamChat({
        providerId: c.providerId!,
        model: c.model ?? undefined,
        // The new user message; the empty reply is left out.
        messages: historyFor(get().conversations[key].messages),
        contextRefs: c.attachments,
        onDelta: (delta, channel) => queue(key, reply.id, delta, channel),
      });
      track(key, reply.id, h, (s) => {
        patchMsg(key, reply.id, () => ({ model: s.model }));
        patch(key, () => ({ lastContext: s.context, ...(s.warning ? { warning: s.warning } : {}) }));
      });
    },

    summarize: (key, mediaPath) => {
      const c = get().conversations[key];
      if (!c || c.requestId) return;
      const reply = begin(key, c, `Summarize the transcript of ${baseName(mediaPath)}`);
      if (!reply) return;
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
      patch(key, () => ({ messages: [], warning: null, lastContext: null }));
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
