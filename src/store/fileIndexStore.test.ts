import { beforeEach, describe, expect, it } from "vitest";
import { callsTo, mockCommands } from "../test/tauri";
import { useFileSystemStore } from "./fileSystemStore";
import { useFileIndexStore } from "./fileIndexStore";

const listing = (...paths: string[]) => ({
  entries: paths.map((p) => ({ rel_path: p, name: p.split("/").pop()!, kind: "file" as const })),
  truncated: false,
});

function setRoot(rootPath: string | null) {
  useFileSystemStore.setState({ rootPath });
}

beforeEach(() => {
  useFileSystemStore.setState({ rootPath: null, refreshKey: 0 });
  useFileIndexStore.setState({ root: null, entries: [], truncated: false, status: "idle", error: null });
});

describe("fileIndexStore", () => {
  it("loads once per root and caches", async () => {
    setRoot("/w");
    mockCommands({ list_workspace_files: () => listing("a.md", "b/c.mp4") });

    await useFileIndexStore.getState().ensureLoaded();
    await useFileIndexStore.getState().ensureLoaded();

    const s = useFileIndexStore.getState();
    expect(s.status).toBe("ready");
    expect(s.root).toBe("/w");
    expect(s.entries.map((e) => e.rel_path)).toEqual(["a.md", "b/c.mp4"]);
    expect(callsTo("list_workspace_files")).toHaveLength(1);
  });

  it("is invalidated by the explorer refresh signal and reloads", async () => {
    setRoot("/w");
    let files = ["a.md"];
    mockCommands({ list_workspace_files: () => listing(...files) });
    await useFileIndexStore.getState().ensureLoaded();

    files = ["a.md", "new.md"];
    useFileSystemStore.getState().triggerRefresh(); // create / rename / delete
    expect(useFileIndexStore.getState().status).toBe("idle");
    // Stale entries stay visible until the reload lands.
    expect(useFileIndexStore.getState().entries).toHaveLength(1);

    await useFileIndexStore.getState().ensureLoaded();
    expect(useFileIndexStore.getState().entries.map((e) => e.rel_path)).toEqual(["a.md", "new.md"]);
    expect(callsTo("list_workspace_files")).toHaveLength(2);
  });

  it("drops the old listing when another folder is opened", async () => {
    setRoot("/w1");
    mockCommands({ list_workspace_files: () => listing("one.md") });
    await useFileIndexStore.getState().ensureLoaded();

    setRoot("/w2");
    expect(useFileIndexStore.getState().status).toBe("idle");
    let resolve!: (v: unknown) => void;
    mockCommands({ list_workspace_files: () => new Promise((r) => (resolve = r)) });
    const loading = useFileIndexStore.getState().ensureLoaded();
    expect(useFileIndexStore.getState().entries).toEqual([]); // not /w1's files under /w2
    resolve(listing("two.md"));
    await loading;
    expect(useFileIndexStore.getState().entries.map((e) => e.rel_path)).toEqual(["two.md"]);
  });

  it("ignores a response that arrives after an invalidation", async () => {
    setRoot("/w");
    let resolve!: (v: unknown) => void;
    mockCommands({ list_workspace_files: () => new Promise((r) => (resolve = r)) });
    const stale = useFileIndexStore.getState().ensureLoaded();
    useFileIndexStore.getState().invalidate();
    resolve(listing("old.md"));
    await stale;
    expect(useFileIndexStore.getState().status).toBe("idle");
    expect(useFileIndexStore.getState().entries).toEqual([]);
  });

  it("reports errors", async () => {
    setRoot("/w");
    mockCommands({
      list_workspace_files: () => {
        throw new Error("No workspace folder is open");
      },
    });
    await useFileIndexStore.getState().ensureLoaded();
    expect(useFileIndexStore.getState()).toMatchObject({ status: "error", entries: [] });
    expect(useFileIndexStore.getState().error).toContain("No workspace folder is open");
  });

  it("stays empty without a workspace", async () => {
    await useFileIndexStore.getState().ensureLoaded();
    expect(useFileIndexStore.getState()).toMatchObject({ status: "idle", entries: [], root: null });
    expect(callsTo("list_workspace_files")).toHaveLength(0);
  });
});
