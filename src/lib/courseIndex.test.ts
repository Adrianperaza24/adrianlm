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

const { updateIndex, indexStatus, cancelIndex, searchCourse, IndexError } = await import("./courseIndex");

const outcome = {
  files: 3, chunks: 40, filesIndexed: 1, filesUnchanged: 2, filesRemoved: 0,
  chunksEmbedded: 5, chunksReused: 2, skipped: [], truncated: false, cancelled: false, complete: true,
};

beforeEach(() => listeners.clear());

describe("course index (R3)", () => {
  it("passes the argument names the Rust commands expect", async () => {
    mockCommands({ index_status: () => ({ course: "/w/LA", exists: false }), index_cancel: () => true });
    expect((await indexStatus("/w/LA/week1/a.md")).course).toBe("/w/LA");
    expect(await cancelIndex("/w/LA")).toBe(true);
    expect(callsTo("index_status")).toEqual([{ path: "/w/LA/week1/a.md" }]);
    expect(callsTo("index_cancel")).toEqual([{ path: "/w/LA" }]);
  });

  it("follows only its course's events, including ones sent before the command returned", async () => {
    let release!: () => void;
    const gate = new Promise<void>((r) => (release = r));
    mockCommands({
      index_update: async () => {
        // Rust may emit before the invoke resolves.
        emit("index:progress", { course: "/w/LA", stage: "scan", filesDone: 0, filesTotal: 0, chunksEmbedded: 0, chunksReused: 0, current: null, paused: false });
        await gate;
        return { course: "/w/LA", warning: null };
      },
    });
    const progress: string[] = [];
    const h = updateIndex({ path: "/w/LA/a.md", onProgress: (p) => progress.push(`${p.stage}:${p.filesDone}`) });
    await vi.waitFor(() => expect(callsTo("index_update")).toHaveLength(1));
    expect(callsTo("index_update")[0]).toEqual({ path: "/w/LA/a.md", rebuild: false, allowCloud: false });
    release();
    expect(await h.started).toEqual({ course: "/w/LA", warning: null });

    emit("index:progress", { course: "/w/Other", stage: "embed", filesDone: 9 });
    emit("index:progress", { course: "/w/LA", stage: "embed", filesDone: 1 });
    emit("index:done", { course: "/w/LA", ...outcome });
    expect(await h.done).toEqual(outcome);
    expect(progress).toEqual(["scan:0", "embed:1"]);
    expect([...listeners.values()].every((s) => s.size === 0)).toBe(true);
  });

  it("turns command and event errors into IndexError with a code", async () => {
    mockCommands({ index_update: () => Promise.reject({ code: "cloud_consent", message: "confirm" }) });
    const h = updateIndex({ path: "/w/LA", allowCloud: false });
    const err = await h.done.catch((e) => e);
    expect(err).toBeInstanceOf(IndexError);
    expect((err as InstanceType<typeof IndexError>).code).toBe("cloud_consent");
    await expect(h.started).rejects.toThrow("confirm");

    mockCommands({ index_update: () => ({ course: "/w/LA", warning: "A transcription is running" }) });
    const h2 = updateIndex({ path: "/w/LA", rebuild: true, allowCloud: true });
    expect((await h2.started).warning).toMatch(/transcription/);
    expect(callsTo("index_update").slice(-1)[0]).toEqual({ path: "/w/LA", rebuild: true, allowCloud: true });
    emit("index:error", { course: "/w/LA", code: "stale", message: "rebuild" });
    await expect(h2.done).rejects.toMatchObject({ code: "stale", message: "rebuild" });
  });

  it("searches with the argument names Rust expects and maps errors", async () => {
    const response = { course: "/w/LA", hits: [], mode: "keyword", warning: "offline", tokens: 0, complete: true, stale: null, chunksSearched: 12 };
    mockCommands({ index_search: () => response });
    expect(await searchCourse({ path: "/w/LA/a.md", query: "SVD" })).toEqual(response);
    expect(await searchCourse({ path: "/w/LA", query: "q", k: 3, budget: 500 })).toEqual(response);
    expect(callsTo("index_search")).toEqual([
      { path: "/w/LA/a.md", query: "SVD", k: null, budget: null },
      { path: "/w/LA", query: "q", k: 3, budget: 500 },
    ]);

    mockCommands({ index_search: () => Promise.reject({ code: "no_index", message: "index first" }) });
    const err = await searchCourse({ path: "/w/LA", query: "q" }).catch((e) => e);
    expect(err).toBeInstanceOf(IndexError);
    expect(err).toMatchObject({ code: "no_index", message: "index first" });
  });
});
