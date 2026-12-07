import { beforeEach, describe, expect, it, vi } from "vitest";
import { callsTo, mockCommands } from "../test/tauri";

type Handler = (e: { payload: unknown }) => void;
const listeners = new Map<string, Set<Handler>>();
vi.mock("@tauri-apps/api/event", () => ({
  listen: vi.fn(async (name: string, h: Handler) => {
    if (!listeners.has(name)) listeners.set(name, new Set());
    listeners.get(name)!.add(h);
    return () => listeners.get(name)!.delete(h);
  }),
}));
const emit = (name: string, payload: unknown) => listeners.get(name)?.forEach((h) => h({ payload }));

const { useAssistantStore } = await import("./assistantStore");
const { useLlmProviderStore } = await import("./llmProviderStore");
const { useFileSystemStore } = await import("./fileSystemStore");
const { defaultChatScope } = await import("../lib/assistantActions");
const { relativeTime, sameScope, scopeLabel } = await import("../lib/chats");

const tick = (ms = 0) => new Promise((r) => setTimeout(r, ms));
const conv = (k: string) => useAssistantStore.getState().conversations[k];
const course = { kind: "course" as const, path: "/w/Course A" };

let saved: Record<string, unknown>[] = [];
function chatCommands(extra: Record<string, (a: Record<string, unknown>) => unknown> = {}) {
  mockCommands({
    llm_chat: () => ({ model: "m", warning: null }),
    chat_append: (a) => {
      saved.push(a);
      const msgs = a.messages as { role: string; content: string }[];
      return { id: a.id, title: "What is a monad?", createdAt: 1, updatedAt: 2, messageCount: msgs.length, model: "m" };
    },
    ...extra,
  });
}

async function turn(key: string, text: string, reply: string) {
  useAssistantStore.getState().send(key, text);
  await tick();
  const id = conv(key).requestId!;
  emit("llm:chunk", { requestId: id, delta: reply, channel: "content" });
  emit("llm:done", { requestId: id, finishReason: "stop", usage: { inputTokens: 1, outputTokens: 2 }, cancelled: false });
  await tick(60);
}

beforeEach(() => {
  listeners.clear();
  saved = [];
  useAssistantStore.setState({ conversations: {} });
  useLlmProviderStore.setState({
    loaded: true,
    providers: [{ id: "ollama", kind: "ollama_native", label: "Ollama", baseUrl: "http://127.0.0.1:11434", defaultModel: "m", numCtx: 16384, hasApiKey: false }],
  });
});

describe("chat persistence (L7)", () => {
  it("saves each finished turn once, under one chat id", async () => {
    chatCommands();
    const s = useAssistantStore.getState();
    s.ensure("k");
    s.setScope("k", course);
    await turn("k", "What is a monad?", "A monoid…");

    expect(saved).toHaveLength(1);
    const first = saved[0];
    expect(first.scope).toEqual(course);
    expect(first.meta).toEqual({ providerId: "ollama", model: "m", attachments: [], searchCourse: false });
    expect((first.messages as { role: string; status: string }[]).map((m) => [m.role, m.status])).toEqual([
      ["user", "done"],
      ["assistant", "done"],
    ]);
    expect(conv("k")).toMatchObject({ chatId: first.id, title: "What is a monad?", savedCount: 2 });

    await turn("k", "Example?", "Maybe.");
    expect(saved).toHaveLength(2);
    expect(saved[1].id).toBe(first.id);
    expect((saved[1].messages as { content: string }[]).map((m) => m.content)).toEqual(["Example?", "Maybe."]);
    expect(conv("k").savedCount).toBe(4);
  });

  it("does not save before the scope is known, and reports save failures", async () => {
    chatCommands({
      chat_append: () => {
        throw new Error("Cannot save chat: disk full");
      },
    });
    const s = useAssistantStore.getState();
    s.ensure("k");
    await turn("k", "hi", "hello");
    expect(callsTo("chat_append")).toHaveLength(0);

    s.setScope("k", course);
    await s.persist("k"); // the earlier turn is saved once the scope is known
    expect(callsTo("chat_append")).toHaveLength(1);
    expect(conv("k").warning).toBe("Chat not saved: Cannot save chat: disk full");
    expect(conv("k").savedCount).toBe(0);
  });

  it("New starts a new chat; switching course starts over", async () => {
    chatCommands();
    const s = useAssistantStore.getState();
    s.ensure("k");
    s.setScope("k", course);
    await turn("k", "q", "a");
    const first = conv("k").chatId;
    s.clear("k");
    expect(conv("k")).toMatchObject({ chatId: null, savedCount: 0, messages: [] });
    await turn("k", "q2", "a2");
    expect(conv("k").chatId).not.toBe(first);

    s.setScope("k", { kind: "course", path: "/w/Other" });
    expect(conv("k")).toMatchObject({ chatId: null, messages: [], scope: { path: "/w/Other" } });
  });

  it("opens a saved chat and keeps appending to it", async () => {
    chatCommands({
      chat_load: () => ({
        version: 1,
        id: "chat-old",
        title: "Week 3 recap",
        createdAt: 1,
        updatedAt: 2,
        providerId: "ollama",
        model: "gemma4:e4b",
        attachments: [{ kind: "file", path: "/w/a.md" }],
        messages: [
          { id: "m1", role: "user", content: "Summarize", reasoning: "", status: "done" },
          { id: "m2", role: "assistant", content: "## Summary", reasoning: "", status: "done", parts: 6, model: "gemma4:e4b" },
        ],
      }),
    });
    const s = useAssistantStore.getState();
    s.ensure("k");
    await s.openChat("k", course, "chat-old");
    expect(callsTo("chat_load")[0]).toEqual({ scope: course, id: "chat-old" });
    expect(conv("k")).toMatchObject({
      chatId: "chat-old",
      title: "Week 3 recap",
      savedCount: 2,
      model: "gemma4:e4b",
      attachments: [{ kind: "file", path: "/w/a.md" }],
    });
    expect(conv("k").messages[1]).toMatchObject({ content: "## Summary", parts: 6, status: "done" });

    await turn("k", "More detail?", "Sure.");
    expect(saved[0].id).toBe("chat-old");
    expect(callsTo("llm_chat")[0].messages).toEqual([
      { role: "user", content: "Summarize" },
      { role: "assistant", content: "## Summary" },
      { role: "user", content: "More detail?" },
    ]);
  });

  it("deleting the open chat clears every tab showing it", async () => {
    chatCommands({ chat_delete: () => null });
    const s = useAssistantStore.getState();
    s.ensure("a");
    s.ensure("b");
    s.setScope("a", course);
    s.setScope("b", course);
    await turn("a", "q", "a");
    const id = conv("a").chatId!;
    await s.deleteChat(course, id);
    expect(callsTo("chat_delete")[0]).toEqual({ scope: course, id });
    expect(conv("a")).toMatchObject({ chatId: null, messages: [] });
    s.renamed(course, "nope", "x"); // unrelated: no change
    expect(conv("b").title).toBeNull();
  });
});

describe("chat scope", () => {
  it("no workspace → global; else the course of the hinted or active file", async () => {
    useFileSystemStore.setState({ rootPath: null });
    expect(await defaultChatScope("/w/x.mp4")).toEqual({ kind: "global" });

    useFileSystemStore.setState({ rootPath: "/w" });
    mockCommands({ resolve_course: (a) => (a.path === "/w/gone.mp4" ? Promise.reject(new Error("missing")) : "/w/Course A") });
    expect(await defaultChatScope("/w/Course A/week1/l.mp4")).toEqual(course);
    // A path that cannot be resolved falls back to the workspace root.
    expect(await defaultChatScope("/w/gone.mp4")).toEqual(course);
    expect(callsTo("resolve_course").map((c) => c.path)).toEqual(["/w/Course A/week1/l.mp4", "/w/gone.mp4", "/w"]);
  });

  it("labels, identity and times", () => {
    expect(scopeLabel(course)).toBe("Course A");
    expect(scopeLabel({ kind: "global" })).toBe("Global chats");
    expect(sameScope(course, { kind: "course", path: "/w/Course A" })).toBe(true);
    expect(sameScope(course, { kind: "global" })).toBe(false);
    expect(sameScope(null, null)).toBe(true);
    const now = 1_000_000_000_000;
    expect(relativeTime(now - 10_000, now)).toBe("just now");
    expect(relativeTime(now - 5 * 60_000, now)).toBe("5 min ago");
    expect(relativeTime(now - 3 * 3_600_000, now)).toBe("3 h ago");
    expect(relativeTime(now - 30 * 3_600_000, now)).toBe("yesterday");
  });
});
