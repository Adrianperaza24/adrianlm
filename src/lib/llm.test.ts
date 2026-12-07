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

const { streamChat, listModels, testConnection } = await import("./llm");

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
      onDelta: (d) => deltas.push(d),
    });
    expect(await h.started).toEqual({ model: "m", warning: null });
    expect(callsTo("llm_chat")[0]).toMatchObject({ requestId: h.requestId, providerId: "ollama", model: null });

    emit("llm:chunk", { requestId: h.requestId, delta: "Hel" });
    emit("llm:chunk", { requestId: "other", delta: "X" });
    emit("llm:chunk", { requestId: h.requestId, delta: "lo" });
    emit("llm:done", { requestId: h.requestId, finishReason: "stop", usage: null, cancelled: false });

    expect(await h.done).toEqual({ finishReason: "stop", usage: null, cancelled: false });
    expect(deltas.join("")).toBe("Hello");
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
});
