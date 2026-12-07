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

const { streamChat, summarizeTranscript, testEmbeddings, saveEmbeddingSettings, getEmbeddingSettings, listModels, testConnection, saveProvider, deleteProvider, wouldClearKey, urlOrigin, PROVIDER_PRESETS } = await import("./llm");
const { useLlmProviderStore } = await import("../store/llmProviderStore");

beforeEach(() => listeners.clear());

describe("llm commands", () => {
  it("pass the argument names the Rust commands expect", async () => {
    mockCommands({
      llm_list_models: () => ["a"],
      llm_test_connection: () => ({ modelCount: 1, latencyMs: 3 }),
    });
    expect(await listModels("ollama")).toEqual(["a"]);
    expect(await testConnection("ollama")).toEqual({ modelCount: 1, latencyMs: 3 });
    expect(callsTo("llm_list_models")).toEqual([{ providerId: "ollama" }]);
  });

  it("streams only its own chunks and resolves on done", async () => {
    mockCommands({ llm_chat: () => ({ model: "m", warning: null }) });
    const deltas: string[] = [];
    const h = streamChat({
      providerId: "ollama",
      messages: [{ role: "user", content: "hi" }],
      onDelta: (d, ch) => deltas.push(ch === "reasoning" ? `[${d}]` : d),
    });
    expect(await h.started).toEqual({ model: "m", warning: null });
    expect(callsTo("llm_chat")[0]).toMatchObject({ requestId: h.requestId, providerId: "ollama", model: null });

    emit("llm:chunk", { requestId: h.requestId, delta: "hm", channel: "reasoning" });
    emit("llm:chunk", { requestId: h.requestId, delta: "Hel", channel: "content" });
    emit("llm:chunk", { requestId: "other", delta: "X" });
    emit("llm:chunk", { requestId: h.requestId, delta: "lo" });
    emit("llm:done", { requestId: h.requestId, finishReason: "stop", usage: null, cancelled: false });

    expect(await h.done).toEqual({ finishReason: "stop", usage: null, cancelled: false });
    expect(deltas.join("")).toBe("[hm]Hello");
    expect([...listeners.values()].every((s) => s.size === 0)).toBe(true);
  });

  it("rejects done on llm:error and on a refused command", async () => {
    mockCommands({ llm_chat: () => ({ model: "m", warning: null }) });
    const h = streamChat({ providerId: "p", messages: [], onDelta: () => {} });
    await h.started;
    emit("llm:error", { requestId: h.requestId, message: "Connection failed" });
    await expect(h.done).rejects.toThrow("Connection failed");

    mockCommands({
      llm_chat: () => {
        throw new Error("Unknown provider: p");
      },
    });
    const h2 = streamChat({ providerId: "p", messages: [], onDelta: () => {} });
    await expect(h2.done).rejects.toThrow("Unknown provider");
    expect([...listeners.values()].every((s) => s.size === 0)).toBe(true);
  });

  it("summarizeTranscript reports progress, streams the summary and cleans up", async () => {
    const started = { model: "m", warning: null, parts: 3, transcriptTokens: 15000, contextWindow: 16384 };
    mockCommands({ llm_summarize_transcript: () => started });
    const progress: unknown[] = [];
    let text = "";
    const h = summarizeTranscript({
      providerId: "ollama",
      mediaPath: "/w/lecture.mp4",
      onDelta: (d) => (text += d),
      onProgress: (p) => progress.push(p),
    });
    expect(await h.started).toEqual(started);
    expect(callsTo("llm_summarize_transcript")[0]).toEqual({
      requestId: h.requestId,
      providerId: "ollama",
      model: null,
      mediaPath: "/w/lecture.mp4",
    });
    emit("llm:progress", { requestId: h.requestId, stage: "map", done: 0, total: 3 });
    emit("llm:progress", { requestId: "other", stage: "map", done: 2, total: 3 });
    emit("llm:progress", { requestId: h.requestId, stage: "final", done: 0, total: 1 });
    emit("llm:chunk", { requestId: h.requestId, delta: "## Summary", channel: "content" });
    emit("llm:done", { requestId: h.requestId, finishReason: "stop", usage: null, cancelled: false });
    await h.done;
    expect(progress).toEqual([
      { stage: "map", done: 0, total: 3 },
      { stage: "final", done: 0, total: 1 },
    ]);
    expect(text).toBe("## Summary");
    expect([...listeners.values()].every((s) => s.size === 0)).toBe(true);
  });
});

const savedOpenAi = {
  id: "p-1",
  kind: "openai_compatible" as const,
  label: "OpenAI",
  baseUrl: "https://api.openai.com/v1",
  defaultModel: null,
  numCtx: null,
  hasApiKey: true,
};

describe("provider settings (L2)", () => {
  it("save and delete pass the argument names Rust expects", async () => {
    mockCommands({
      llm_save_provider: () => ({ provider: savedOpenAi, keyCleared: false }),
      llm_delete_provider: () => null,
    });
    const input = { id: null, kind: "openai_compatible" as const, label: "OpenAI", baseUrl: "https://api.openai.com/v1", defaultModel: null, numCtx: null };
    await saveProvider(input, { action: "set", value: "sk" });
    await deleteProvider("p-1");
    expect(callsTo("llm_save_provider")).toEqual([{ input, apiKey: { action: "set", value: "sk" } }]);
    expect(callsTo("llm_delete_provider")).toEqual([{ providerId: "p-1" }]);
  });

  it("offers an Anthropic preset that needs a key (L6)", () => {
    expect(PROVIDER_PRESETS.find((p) => p.kind === "anthropic")).toEqual({
      name: "Anthropic",
      kind: "anthropic",
      baseUrl: "https://api.anthropic.com/v1",
      numCtx: 200000,
      needsKey: true,
    });
  });

  it("warns before an origin change would drop the stored key", () => {
    const keep = { action: "keep" } as const;
    expect(wouldClearKey(savedOpenAi, "https://api.openai.com/v2", keep)).toBe(false);
    expect(wouldClearKey(savedOpenAi, "https://evil.example/v1", keep)).toBe(true);
    expect(wouldClearKey(savedOpenAi, "https://api.openai.com:8443/v1", keep)).toBe(true);
    expect(wouldClearKey(savedOpenAi, "https://evil.example/v1", { action: "set", value: "k" })).toBe(false);
    expect(wouldClearKey({ ...savedOpenAi, hasApiKey: false }, "https://evil.example/v1", keep)).toBe(false);
    expect(wouldClearKey(null, "https://x", keep)).toBe(false);
    expect(urlOrigin("not a url")).toBeNull();
  });

  it("store takes Rust's list after save and after a failed delete", async () => {
    let list = [savedOpenAi];
    mockCommands({
      llm_list_providers: () => list,
      llm_save_provider: () => {
        list = [...list, { ...savedOpenAi, id: "p-2", label: "Groq" }];
        return { provider: list[1], keyCleared: false };
      },
      llm_delete_provider: () => {
        list = list.filter((p) => p.id !== "p-1");
        throw new Error("Provider removed, but its API key could not be deleted from the keychain");
      },
    });
    const store = useLlmProviderStore.getState();
    await store.load();
    expect(useLlmProviderStore.getState().providers).toHaveLength(1);
    await store.save({ id: null, kind: "openai_compatible", label: "Groq", baseUrl: "https://api.groq.com/openai/v1", defaultModel: null, numCtx: null }, { action: "keep" });
    expect(useLlmProviderStore.getState().providers.map((p) => p.id)).toEqual(["p-1", "p-2"]);
    await expect(store.remove("p-1")).rejects.toThrow("keychain");
    expect(useLlmProviderStore.getState().providers.map((p) => p.id)).toEqual(["p-2"]);
  });
});

describe("embedding commands (R1)", () => {
  it("pass the argument names the Rust commands expect", async () => {
    const settings = { providerId: "ollama", model: "qwen3-embedding:4b", dimensions: 1024, batchSize: 16 };
    const view = { settings, local: true, problem: null };
    mockCommands({
      llm_get_embedding_settings: () => view,
      llm_save_embedding_settings: () => view,
      llm_test_embeddings: () => ({ providerId: "ollama", model: "qwen3-embedding:4b", dimensions: 1024, count: 3, latencyMs: 9, cancelled: false, similarity: 0.8, local: true, warning: null }),
      llm_cancel: () => true,
    });
    expect(await getEmbeddingSettings()).toEqual(view);
    expect(await saveEmbeddingSettings(settings)).toEqual(view);
    expect(callsTo("llm_save_embedding_settings")).toEqual([{ settings }]);

    const t = testEmbeddings();
    expect((await t.result).dimensions).toBe(1024);
    expect(t.requestId).toMatch(/^embed-[0-9a-f-]+$/);
    expect(callsTo("llm_test_embeddings")).toEqual([{ requestId: t.requestId, settings: null, texts: null }]);
    expect(await t.cancel()).toBe(true);
    expect(callsTo("llm_cancel")).toEqual([{ requestId: t.requestId }]);

    testEmbeddings({ settings, texts: ["a"] });
    expect(callsTo("llm_test_embeddings")[1]).toMatchObject({ settings, texts: ["a"] });
  });
});
