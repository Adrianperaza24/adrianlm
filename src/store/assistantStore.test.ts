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

function emit(name: string, payload: unknown) {
  listeners.get(name)?.forEach((h) => h({ payload }));
}

const { useAssistantStore, conversationKey, historyFor, sameRef, refLabel } = await import("./assistantStore");
const { useLlmProviderStore } = await import("./llmProviderStore");

const tick = (ms = 60) => new Promise((r) => setTimeout(r, ms));
const conv = (key: string) => useAssistantStore.getState().conversations[key];

beforeEach(() => {
  listeners.clear();
  useAssistantStore.setState({ conversations: {} });
  useLlmProviderStore.setState({
    loaded: true,
    providers: [
      { id: "ollama", kind: "ollama_native", label: "Ollama", baseUrl: "http://127.0.0.1:11434", defaultModel: "gemma4:e4b", numCtx: 16384, hasApiKey: false },
    ],
  });
});

describe("assistant store", () => {
  it("keys a tab by its conversationId config, else its node id", () => {
    expect(conversationKey({ getConfig: () => ({ conversationId: "conv-1" }), getId: () => "n1" })).toBe("conv-1");
    expect(conversationKey({ getConfig: () => undefined, getId: () => "sidebar-panel" })).toBe("sidebar-panel");
  });

  it("leaves failed and empty replies out of the history", () => {
    const m = (role: "user" | "assistant", content: string, status: "done" | "error" | "cancelled" = "done") =>
      ({ id: content, role, content, reasoning: "", status });
    expect(
      historyFor([m("user", "q1"), m("assistant", "", "error"), m("user", "q2"), m("assistant", "partial", "cancelled"), m("assistant", " ", "done")]),
    ).toEqual([
      { role: "user", content: "q1" },
      { role: "user", content: "q2" },
      { role: "assistant", content: "partial" },
    ]);
  });

  it("new conversations default to the provider's default model", () => {
    useAssistantStore.getState().ensure("k");
    expect(conv("k")).toMatchObject({ providerId: "ollama", model: "gemma4:e4b", messages: [] });
  });

  it("streams a reply with reasoning, then records the outcome", async () => {
    mockCommands({ llm_chat: () => ({ model: "gemma4:e4b", warning: "A transcription is running" }) });
    const s = useAssistantStore.getState();
    s.ensure("k");
    s.send("k", "  Hello  ");
    await tick(0);

    const reqId = conv("k").requestId!;
    expect(reqId).toBeTruthy();
    expect(callsTo("llm_chat")[0]).toMatchObject({
      providerId: "ollama",
      model: "gemma4:e4b",
      messages: [{ role: "user", content: "Hello" }],
    });

    emit("llm:chunk", { requestId: reqId, delta: "thinking", channel: "reasoning" });
    emit("llm:chunk", { requestId: reqId, delta: "Hi ", channel: "content" });
    emit("llm:chunk", { requestId: reqId, delta: "there", channel: "content" });
    await tick();
    const streaming = conv("k").messages[1];
    expect(streaming).toMatchObject({ role: "assistant", content: "Hi there", reasoning: "thinking", status: "streaming" });

    emit("llm:done", { requestId: reqId, finishReason: "stop", usage: { inputTokens: 3, outputTokens: 2 }, cancelled: false });
    await tick(0);
    expect(conv("k").requestId).toBeNull();
    expect(conv("k").warning).toBe("A transcription is running");
    expect(conv("k").messages[1]).toMatchObject({ status: "done", model: "gemma4:e4b", usage: { outputTokens: 2 } });

    // Second turn sends the whole history.
    s.send("k", "More");
    await tick(0);
    expect(callsTo("llm_chat")[1].messages).toEqual([
      { role: "user", content: "Hello" },
      { role: "assistant", content: "Hi there" },
      { role: "user", content: "More" },
    ]);
  });

  it("stop cancels the request; a cancelled reply keeps its partial text", async () => {
    mockCommands({ llm_chat: () => ({ model: "m", warning: null }), llm_cancel: () => true });
    const s = useAssistantStore.getState();
    s.ensure("k");
    s.send("k", "long");
    await tick(0);
    const reqId = conv("k").requestId!;
    s.send("k", "ignored while streaming");
    expect(conv("k").messages).toHaveLength(2);

    emit("llm:chunk", { requestId: reqId, delta: "1 2 3", channel: "content" });
    s.stop("k");
    await tick(0);
    expect(callsTo("llm_cancel")).toEqual([{ requestId: reqId }]);
    emit("llm:done", { requestId: reqId, finishReason: null, usage: null, cancelled: true });
    await tick(0);
    expect(conv("k").messages[1]).toMatchObject({ content: "1 2 3", status: "cancelled" });
  });

  it("shows provider errors on the reply", async () => {
    mockCommands({
      llm_chat: () => {
        throw new Error("Connection failed: connection refused");
      },
    });
    const s = useAssistantStore.getState();
    s.ensure("k");
    s.send("k", "hi");
    await tick(0);
    expect(conv("k").messages[1]).toMatchObject({ status: "error", error: "Connection failed: connection refused" });
    expect(conv("k").requestId).toBeNull();
  });

  it("dispose forgets the conversation", () => {
    const s = useAssistantStore.getState();
    s.ensure("k");
    s.dispose("k");
    expect(conv("k")).toBeUndefined();
  });
});

describe("attachments (L4)", () => {
  it("dedupes, detaches, and sends refs with every turn", async () => {
    mockCommands({
      llm_chat: () => ({
        model: "m",
        warning: null,
        context: { items: [], contextWindow: 16384, historyTokens: 1, availableTokens: 15000, usedTokens: 10, overBudget: false },
      }),
    });
    const s = useAssistantStore.getState();
    s.ensure("k");
    const note = { kind: "file" as const, path: "/w/week1.md" };
    const tr = { kind: "transcript" as const, mediaPath: "/w/lecture.mp4" };
    s.attach("k", note);
    s.attach("k", { ...note });
    s.attach("k", tr);
    s.attach("k", { kind: "selection", path: "/w/week1.md", text: "loss" });
    expect(conv("k").attachments).toHaveLength(3);
    s.detach("k", 2);
    expect(conv("k").attachments).toEqual([note, tr]);

    s.send("k", "Summarise");
    await tick(0);
    expect(callsTo("llm_chat")[0].contextRefs).toEqual([note, tr]);
    expect(conv("k").lastContext?.usedTokens).toBe(10);
  });

  it("labels and identity", () => {
    expect(refLabel({ kind: "file", path: "/w/a/week1.md" })).toBe("week1.md");
    expect(refLabel({ kind: "transcript", mediaPath: "/w/l.mp4" })).toBe("l.mp4 · transcript");
    expect(refLabel({ kind: "selection", path: "/w/n.md", text: " abc " })).toBe("Selection · 3 chars · n.md");
    expect(sameRef({ kind: "transcript", mediaPath: "/a", startSec: 1 }, { kind: "transcript", mediaPath: "/a" })).toBe(false);
    expect(sameRef({ kind: "file", path: "/a" }, { kind: "transcript", mediaPath: "/a" })).toBe(false);
  });
});

describe("transcript summary (L5)", () => {
  it("adds a request and a reply that shows progress, then the summary", async () => {
    mockCommands({
      llm_summarize_transcript: () => ({ model: "gemma4:e4b", warning: null, parts: 5, transcriptTokens: 25000, contextWindow: 16384 }),
    });
    const s = useAssistantStore.getState();
    s.ensure("k");
    s.summarize("k", "/w/course/lecture 3.mp4");
    await tick(0);
    const reqId = conv("k").requestId!;
    expect(callsTo("llm_summarize_transcript")[0]).toMatchObject({ providerId: "ollama", model: "gemma4:e4b", mediaPath: "/w/course/lecture 3.mp4" });
    expect(conv("k").messages[0]).toMatchObject({ role: "user", content: "Summarize the transcript of lecture 3.mp4" });

    s.summarize("k", "/w/other.mp4"); // ignored while running
    expect(conv("k").messages).toHaveLength(2);

    emit("llm:progress", { requestId: reqId, stage: "map", done: 2, total: 5 });
    await tick(0);
    expect(conv("k").messages[1]).toMatchObject({ status: "streaming", parts: 5, progress: { stage: "map", done: 2, total: 5 } });

    emit("llm:chunk", { requestId: reqId, delta: "## Summary\n", channel: "content" });
    emit("llm:done", { requestId: reqId, finishReason: "stop", usage: { inputTokens: 30000, outputTokens: 4000 }, cancelled: false });
    await tick(0);
    expect(conv("k").messages[1]).toMatchObject({ status: "done", content: "## Summary\n", progress: null, model: "gemma4:e4b" });
    expect(conv("k").requestId).toBeNull();

    // A follow-up question sees the summary in the history.
    mockCommands({ llm_chat: () => ({ model: "m", warning: null }) });
    s.send("k", "What was the deadline?");
    await tick(0);
    expect(callsTo("llm_chat")[0].messages).toEqual([
      { role: "user", content: "Summarize the transcript of lecture 3.mp4" },
      { role: "assistant", content: "## Summary\n" },
      { role: "user", content: "What was the deadline?" },
    ]);
  });

  it("a missing transcript is an error on the reply", async () => {
    mockCommands({
      llm_summarize_transcript: () => {
        throw new Error("No transcript yet; transcribe the file first");
      },
    });
    const s = useAssistantStore.getState();
    s.ensure("k");
    s.summarize("k", "/w/a.mp4");
    await tick(0);
    expect(conv("k").messages[1]).toMatchObject({ status: "error", error: "No transcript yet; transcribe the file first" });
  });
});
