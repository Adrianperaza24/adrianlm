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

const { useAssistantStore, toStoredRetrieval, searchedCourse } = await import("./assistantStore");
const { useCourseIndexStore, canAutoUpdate, AUTO_UPDATE_MAX_FILES } = await import("./courseIndexStore");
const { useLlmProviderStore } = await import("./llmProviderStore");
const { indexView, linkPassageTimes, outcomeText, passageRef, retrievedSummary } = await import("../lib/courseSearch");

const tick = (ms = 0) => new Promise((r) => setTimeout(r, ms));
const conv = (k: string) => useAssistantStore.getState().conversations[k];
const COURSE = "/w/LA";

function status(over: Record<string, unknown> = {}) {
  return {
    course: COURSE, name: "LA", exists: true, complete: true, files: 12, chunks: 254, updatedAtMs: 1_000,
    embedding: { providerId: "ollama", model: "qwen3-embedding:4b", dimensions: 1024 }, cloudOptIn: false, stale: null,
    running: false, pending: { new: 0, changed: 0, removed: 0 }, truncated: false, settingsProblem: null, local: true,
    ...over,
  };
}

const retrieval = {
  course: COURSE, mode: "hybrid", warning: null, tokens: 300, budget: 3500, complete: true, stale: null, chunksSearched: 254,
  passages: [
    { path: "LA/week3/notes.md", kind: "note", anchor: "svd", label: "LA/week3/notes.md › SVD", tokens: 120, similarity: 0.7 },
    { path: "LA/week6/lecture.mp4", kind: "transcript", anchor: "t=600", label: "LA/week6/lecture.mp4 · 10:00–14:00", start: 600, end: 840, tokens: 180, similarity: 0.6 },
  ],
};

const outcome = {
  files: 12, chunks: 256, filesIndexed: 2, filesUnchanged: 10, filesRemoved: 0, chunksEmbedded: 3, chunksReused: 4,
  skipped: [], truncated: false, cancelled: false, complete: true,
};

beforeEach(() => {
  listeners.clear();
  useAssistantStore.setState({ conversations: {} });
  useCourseIndexStore.setState({ courses: {} });
  useLlmProviderStore.setState({
    loaded: true,
    providers: [{ id: "ollama", kind: "ollama_native", label: "Ollama", baseUrl: "http://127.0.0.1:11434", defaultModel: "m", numCtx: 16384, hasApiKey: false }],
  });
});

function courseChat(key = "k") {
  const s = useAssistantStore.getState();
  s.ensure(key);
  s.setScope(key, { kind: "course", path: COURSE });
  s.setSearchCourse(key, true);
}

describe("Search course in the assistant (R5)", () => {
  it("searches the chat's course and keeps the passages with the reply", async () => {
    const st = status();
    const saved: Record<string, unknown>[] = [];
    mockCommands({
      index_status: () => st,
      llm_chat: () => ({ model: "m", warning: null, context: null, retrieval }),
      chat_append: (a) => {
        saved.push(a);
        return { id: a.id, title: "t", createdAt: 1, updatedAt: 2, messageCount: 2, model: "m" };
      },
    });
    courseChat();
    useAssistantStore.getState().send("k", "What is the SVD?");
    expect(conv("k").messages[1].note).toBe("Checking the course index…");
    expect(conv("k").requestId).toMatch(/^prep-/); // no second send meanwhile
    await tick(10);

    expect(callsTo("index_update")).toHaveLength(0);
    expect(callsTo("llm_chat")[0]).toMatchObject({ retrieval: { path: COURSE }, messages: [{ role: "user", content: "What is the SVD?" }] });
    const id = conv("k").requestId!;
    expect(conv("k").messages[1]).toMatchObject({ note: null, retrieved: { mode: "hybrid", tokens: 300 } });
    expect(conv("k").messages[1].retrieved!.passages[1]).toEqual({ path: "LA/week6/lecture.mp4", kind: "transcript", anchor: "t=600", label: "LA/week6/lecture.mp4 · 10:00–14:00", start: 600, end: 840 });

    emit("llm:chunk", { requestId: id, delta: "See [SVD](adrianlm://open?path=LA/week3/notes.md#svd).", channel: "content" });
    emit("llm:done", { requestId: id, finishReason: "stop", usage: null, cancelled: false });
    await tick(60);
    expect(saved[0].meta).toMatchObject({ searchCourse: true });
    const msgs = saved[0].messages as { retrieved?: unknown }[];
    expect(msgs[1].retrieved).toEqual(toStoredRetrieval(retrieval as never));

    // Off, or a global chat: no retrieval.
    useAssistantStore.getState().setSearchCourse("k", false);
    useAssistantStore.getState().send("k", "Thanks");
    await tick(10);
    expect(callsTo("llm_chat")[1].retrieval).toBeNull();
    expect(callsTo("index_status")).toHaveLength(1);
    expect(searchedCourse({ searchCourse: true, scope: { kind: "global" } })).toBeNull();
  });

  it("brings the index up to date first when a few files changed", async () => {
    let statusCalls = 0;
    mockCommands({
      index_status: () => (statusCalls++ === 0 ? status({ pending: { new: 1, changed: 1, removed: 0 } }) : status()),
      index_update: () => ({ course: COURSE, warning: null }),
      llm_chat: () => ({ model: "m", warning: null, context: null, retrieval }),
    });
    courseChat();
    useAssistantStore.getState().send("k", "What is the SVD?");
    await tick(10);
    expect(conv("k").messages[1].note).toBe("Updating the course index (2 files changed)…");
    expect(callsTo("index_update")).toEqual([{ path: COURSE, rebuild: false, allowCloud: false }]);
    expect(callsTo("llm_chat")).toHaveLength(0);

    emit("index:progress", { course: COURSE, stage: "embed", filesDone: 1, filesTotal: 2, chunksEmbedded: 2, chunksReused: 0, current: "a.md", paused: false });
    expect(useCourseIndexStore.getState().get(COURSE).progress).toMatchObject({ filesDone: 1 });
    emit("index:done", { course: COURSE, ...outcome });
    await tick(10);
    expect(callsTo("llm_chat")).toHaveLength(1);
    expect(useCourseIndexStore.getState().get(COURSE)).toMatchObject({ running: false, outcome, progress: null });
  });

  it("stop while the index updates cancels the job and sends nothing", async () => {
    mockCommands({
      index_status: () => status({ pending: { new: 0, changed: 3, removed: 0 } }),
      index_update: () => ({ course: COURSE, warning: null }),
      index_cancel: () => {
        queueMicrotask(() => emit("index:done", { course: COURSE, ...outcome, cancelled: true, complete: false }));
        return true;
      },
      llm_chat: () => ({ model: "m", warning: null, context: null, retrieval }),
      chat_append: (a) => ({ id: a.id, title: "t", createdAt: 1, updatedAt: 2, messageCount: 2, model: "m" }),
    });
    courseChat();
    useAssistantStore.getState().send("k", "q");
    await tick(10);
    useAssistantStore.getState().stop("k");
    await tick(10);
    expect(callsTo("index_cancel")).toEqual([{ path: COURSE }]);
    expect(callsTo("llm_chat")).toHaveLength(0);
    expect(conv("k").messages[1]).toMatchObject({ status: "cancelled", note: null });
    expect(conv("k").requestId).toBeNull();
  });

  it("many changed files, a stale index or a cloud embedder without consent are not updated on the fly", async () => {
    expect(canAutoUpdate(status({ pending: { new: AUTO_UPDATE_MAX_FILES + 1, changed: 0, removed: 0 } }) as never)).toBe(false);
    expect(canAutoUpdate(status({ pending: { new: 1, changed: 0, removed: 0 }, stale: "model changed" }) as never)).toBe(false);
    expect(canAutoUpdate(status({ pending: { new: 1, changed: 0, removed: 0 }, local: false }) as never)).toBe(false);
    expect(canAutoUpdate(status({ pending: { new: 1, changed: 0, removed: 0 }, local: false, cloudOptIn: true }) as never)).toBe(true);
    expect(canAutoUpdate(status() as never)).toBe(false);

    mockCommands({
      index_status: () => status({ pending: { new: 30, changed: 0, removed: 0 } }),
      llm_chat: () => ({ model: "m", warning: null, context: null, retrieval }),
    });
    courseChat();
    useAssistantStore.getState().send("k", "q");
    await tick(10);
    expect(callsTo("index_update")).toHaveLength(0);
    expect(callsTo("llm_chat")).toHaveLength(1);
    expect(conv("k").warning).toMatch(/30 files changed/);
  });

  it("asks before sending a course to a cloud embedder", async () => {
    mockCommands({
      index_status: () => status({ exists: false, local: false }),
      index_update: () => Promise.reject({ code: "cloud_consent", message: "confirm" }),
    });
    const idx = useCourseIndexStore.getState();
    await idx.refresh(COURSE);
    await expect(idx.start(COURSE)).rejects.toMatchObject({ code: "cloud_consent" });
    await tick(10);
    expect(useCourseIndexStore.getState().get(COURSE)).toMatchObject({ needsConsent: true, running: false });
    useCourseIndexStore.getState().dismissConsent(COURSE);
    expect(useCourseIndexStore.getState().get(COURSE)).toMatchObject({ needsConsent: false, error: null });
  });
});

describe("course bar and Retrieved row text", () => {
  const base = { status: null, progress: null, running: false, outcome: null, error: null, needsConsent: false };

  it("index states", () => {
    const now = 1_000 + 5 * 60_000;
    expect(indexView({ ...base, status: status({ exists: false }) } as never)).toMatchObject({ actions: ["index"], searchable: false });
    expect(indexView({ ...base, status: status() } as never, now)).toMatchObject({ text: "254 passages · updated 5 min ago", actions: ["rebuild"], searchable: true });
    expect(indexView({ ...base, status: status({ pending: { new: 1, changed: 0, removed: 0 } }) } as never).text).toBe("254 passages · 1 file changed");
    expect(indexView({ ...base, status: status({ complete: false }) } as never)).toMatchObject({ problem: true, actions: ["update", "rebuild"] });
    expect(indexView({ ...base, status: status({ stale: "the embedding model changed" }) } as never)).toMatchObject({ problem: true, actions: ["rebuild"] });
    expect(indexView({ ...base, status: status({ exists: false, settingsProblem: "provider deleted" }) } as never)).toMatchObject({ problem: true, actions: [] });
    const running = indexView({ ...base, running: true, status: status(), progress: { stage: "embed", filesDone: 3, filesTotal: 12, chunksEmbedded: 40, chunksReused: 10, current: null, paused: false } } as never);
    expect(running).toMatchObject({ text: "Indexing 3/12 files · 50 passages", progress: 0.25, actions: ["cancel"] });
    expect(indexView({ ...base, running: true, progress: { stage: "embed", filesDone: 0, filesTotal: 1, chunksEmbedded: 0, chunksReused: 0, current: null, paused: true } } as never).text).toMatch(/transcription/);
  });

  it("outcome, summary and passage links", () => {
    expect(outcomeText({ ...base, outcome: { ...outcome, skipped: [{ path: "a.md", reason: "not UTF-8" }] } } as never)).toBe("Indexed 2 files · 1 file skipped");
    expect(outcomeText({ ...base, outcome: { ...outcome, cancelled: true } } as never)).toMatch(/^Stopped: 3 passages/);
    expect(outcomeText({ ...base, error: { code: "failed", message: "offline" } } as never)).toBe("offline");
    expect(outcomeText({ ...base, error: { code: "cloud_consent", message: "x" } } as never)).toBeNull();

    const stored = toStoredRetrieval(retrieval as never);
    expect(retrievedSummary(stored)).toBe("Retrieved: 2 passages");
    expect(retrievedSummary({ ...stored, mode: "keyword", passages: stored.passages.slice(0, 1) })).toBe("Retrieved: 1 passage · keyword search");
    expect(retrievedSummary({ mode: "none", tokens: 0, passages: [] })).toBe("Course not searched");

    expect(passageRef({ path: "LA/week 3/notas.md", anchor: "regresión-logística" })).toEqual({ path: "LA/week 3/notas.md", anchor: { kind: "heading", slug: "regresión-logística" } });
    expect(passageRef({ path: "LA/lecture.mp4", anchor: "t=600" })).toEqual({ path: "LA/lecture.mp4", anchor: { kind: "time", seconds: 600 } });
    expect(passageRef({ path: "B/books/BDA3.pdf", anchor: "page=40" })).toEqual({ path: "B/books/BDA3.pdf", anchor: { kind: "page", page: 40 } });
    expect(passageRef({ path: "LA/a.md" })).toEqual({ path: "LA/a.md", anchor: null });

    // Bare timestamps inside exactly one lecture's passage become links.
    const two = {
      mode: "hybrid" as const, tokens: 0,
      passages: [
        { path: "LA/w6/a b.mp4", kind: "transcript" as const, label: "a", start: 600, end: 840 },
        { path: "LA/w7/c.mp4", kind: "transcript" as const, label: "c", start: 800, end: 900 },
        { path: "LA/n.md", kind: "note" as const, label: "n" },
      ],
    };
    expect(linkPassageTimes("At [10:15] and [13:50], not [20:00], [x](y), `[10:15]`", two)).toBe(
      "At [10:15](adrianlm://open?path=LA/w6/a%20b.mp4#t=615) and [13:50], not [20:00], [x](y), `[10:15]`",
    );
    expect(linkPassageTimes("[14:55]", two)).toBe("[14:55](adrianlm://open?path=LA/w7/c.mp4#t=895)");
    expect(linkPassageTimes("[10:15]", { mode: "hybrid", tokens: 0, passages: [two.passages[2]] })).toBe("[10:15]");
  });
});
