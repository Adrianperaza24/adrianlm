import { beforeEach, describe, expect, it, vi, type Mock } from "vitest";
import { DockLocation, IJsonModel, Model, TabNode, TabSetNode } from "flexlayout-react";
import { useLayoutStore } from "../store/layoutStore";
import {
  canRoute,
  handleFileDeleted,
  handleFileRenamed,
  healTabsetPanelTypes,
  isAffinityViolation,
  routeFile,
} from "./tabRouter";

// ── fixtures ──────────────────────────────────────────────────────────────

type TabSpec = { id: string; component: string; filePath?: string; extra?: Record<string, unknown> };

function tab({ id, component, filePath, extra }: TabSpec) {
  return {
    type: "tab" as const,
    id,
    name: id,
    component,
    ...(filePath ? { config: { filePath, ...extra } } : {}),
  };
}

function tabset(id: string, panelType: string | undefined, tabs: TabSpec[], active = false) {
  return {
    type: "tabset" as const,
    id,
    ...(panelType ? { config: { panelType } } : {}),
    ...(active ? { active: true } : {}),
    children: tabs.map(tab),
  };
}

function makeModel(tabsets: ReturnType<typeof tabset>[]): Model {
  const json: IJsonModel = {
    global: {},
    borders: [],
    layout: { type: "row", children: tabsets },
  };
  return Model.fromJson(json);
}

/** media + notebook tabsets, each with a blank tab; notebook is active. */
function standardModel(): Model {
  return makeModel([
    tabset("media", "media", [{ id: "m-blank", component: "blank" }]),
    tabset("notebook", "notebook", [{ id: "n-blank", component: "blank" }], true),
  ]);
}

let persistLayout: Mock<() => Promise<void>>;

function useModel(model: Model | null): void {
  persistLayout = vi.fn(async () => {});
  useLayoutStore.setState({ model, persistLayout });
}

function tabsetOf(model: Model, id: string): TabSetNode {
  return model.getNodeById(id) as TabSetNode;
}

function tabNode(model: Model, id: string): TabNode {
  return model.getNodeById(id) as TabNode;
}

function fileTabs(model: Model): Array<{ tabset: string; name: string; component: string; filePath: string }> {
  const out: Array<{ tabset: string; name: string; component: string; filePath: string }> = [];
  model.visitNodes((node) => {
    if (node.getType() !== "tab") return;
    const t = node as TabNode;
    const filePath = t.getConfig()?.filePath;
    if (!filePath) return;
    out.push({
      tabset: t.getParent()!.getId(),
      name: t.getName(),
      component: t.getComponent()!,
      filePath,
    });
  });
  return out;
}

// ── routeFile ─────────────────────────────────────────────────────────────

describe("routeFile", () => {
  it.each([
    ["/w/lec.mp4", "videoplayer", "media", "lec.mp4"],
    ["/w/LEC.MP4", "videoplayer", "media", "LEC.MP4"],
    ["/w/talk.mp3", "audioplayer", "media", "talk.mp3"],
    ["/w/talk.wav", "audioplayer", "media", "talk.wav"],
    ["/w/talk.m4a", "audioplayer", "media", "talk.m4a"],
    ["/w/talk.flac", "audioplayer", "media", "talk.flac"],
    ["/w/talk.ogg", "audioplayer", "media", "talk.ogg"],
    ["/w/Talk.M4A", "audioplayer", "media", "Talk.M4A"],
    ["/w/paper.pdf", "pdfviewer", "media", "paper.pdf"],
    ["/w/notes.md", "notebook", "notebook", "notes.md"],
    ["/w/board.excalidraw", "excalidraw", "notebook", "board.excalidraw"],
    ["/w/Café — Week 1/lec.v2.mp4", "videoplayer", "media", "lec.v2.mp4"],
  ])("%s → %s in %s tabset", (filePath, component, tabsetId, name) => {
    const model = standardModel();
    useModel(model);

    routeFile(filePath);

    expect(fileTabs(model)).toEqual([{ tabset: tabsetId, name, component, filePath }]);
  });

  it.each([
    ["unknown extension", "/w/data.csv"],
    ["no extension", "/w/Makefile"],
    ["dot only in folder name", "/w/v1.0/README"],
    ["empty path", ""],
  ])("ignores %s (%s)", (_label, filePath) => {
    const model = standardModel();
    useModel(model);

    routeFile(filePath);

    expect(fileTabs(model)).toEqual([]);
  });

  it("selects the existing tab instead of opening a duplicate", () => {
    const model = makeModel([
      tabset("media", "media", [
        { id: "v1", component: "videoplayer", filePath: "/w/a.mp4" },
        { id: "v2", component: "videoplayer", filePath: "/w/b.mp4" },
      ]),
    ]);
    useModel(model);
    expect(tabsetOf(model, "media").getSelectedNode()?.getId()).toBe("v1");

    routeFile("/w/b.mp4");

    expect(fileTabs(model)).toHaveLength(2);
    expect(tabsetOf(model, "media").getSelectedNode()?.getId()).toBe("v2");
  });

  it("falls back to the active tabset when no tabset has the panel type", () => {
    const model = makeModel([
      tabset("media", "media", [{ id: "m-blank", component: "blank" }]),
      tabset("plain", undefined, [{ id: "p-blank", component: "blank" }], true),
    ]);
    useModel(model);

    routeFile("/w/notes.md");

    expect(fileTabs(model)).toEqual([
      { tabset: "plain", name: "notes.md", component: "notebook", filePath: "/w/notes.md" },
    ]);
  });

  it("does nothing without a layout model", () => {
    useModel(null);
    expect(() => routeFile("/w/notes.md")).not.toThrow();
  });
});

// ── canRoute ──────────────────────────────────────────────────────────────

describe("canRoute", () => {
  it.each([
    ["/w/a.md", true],
    ["notes/Lecture.MP4", true],
    ["talk.m4a", true],
    ["board.excalidraw", true],
    ["data.csv", false],
    [".gitignore", false],
    ["Makefile", false],
    ["v1.0/README", false],
    ["", false],
  ])("%j → %s", (path, want) => {
    expect(canRoute(path)).toBe(want);
  });
});

// ── isAffinityViolation ───────────────────────────────────────────────────

describe("isAffinityViolation", () => {
  function affinityModel(): Model {
    return makeModel([
      tabset("media", "media", [{ id: "video", component: "videoplayer", filePath: "/w/a.mp4" }]),
      tabset("notebook", "notebook", [
        { id: "note", component: "notebook", filePath: "/w/a.md" },
        { id: "board", component: "excalidraw", filePath: "/w/a.excalidraw" },
      ]),
      tabset("any", "any", [{ id: "blank", component: "blank" }]),
      tabset("untyped", undefined, [{ id: "side", component: "sidebar" }]),
    ]);
  }

  it.each([
    // [tab, drop target id, location, violation]
    ["video", "notebook", DockLocation.CENTER, true],
    ["video", "note", DockLocation.CENTER, true], // dropped on a tab inside the notebook tabset
    ["video", "media", DockLocation.CENTER, false],
    ["note", "media", DockLocation.CENTER, true],
    ["board", "media", DockLocation.CENTER, true],
    ["board", "notebook", DockLocation.CENTER, false],
    ["video", "notebook", DockLocation.LEFT, false], // splits always allowed
    ["video", "notebook", DockLocation.BOTTOM, false],
    ["video", "any", DockLocation.CENTER, false],
    ["video", "untyped", DockLocation.CENTER, false],
    ["blank", "media", DockLocation.CENTER, false], // "any" affinity
    ["side", "notebook", DockLocation.CENTER, false],
  ] as const)("%s → %s (%s) = %s", (tabId, targetId, location, expected) => {
    const model = affinityModel();
    const target = model.getNodeById(targetId)!;
    expect(isAffinityViolation(tabNode(model, tabId), target, location, model)).toBe(expected);
  });
});

// ── healTabsetPanelTypes ──────────────────────────────────────────────────

describe("healTabsetPanelTypes", () => {
  it("infers panelType from the first typed tab and leaves others alone", () => {
    const model = makeModel([
      tabset("split-a", undefined, [
        { id: "b1", component: "blank" },
        { id: "n1", component: "notebook", filePath: "/w/a.md" },
        { id: "v1", component: "videoplayer", filePath: "/w/a.mp4" },
      ]),
      tabset("split-b", undefined, [{ id: "a1", component: "audioplayer", filePath: "/w/a.mp3" }]),
      tabset("blank-only", undefined, [{ id: "b2", component: "blank" }]),
      tabset("typed", "media", [{ id: "n2", component: "notebook", filePath: "/w/b.md" }]),
    ]);

    healTabsetPanelTypes(model);

    const panelType = (id: string) => tabsetOf(model, id).getConfig()?.panelType;
    expect(panelType("split-a")).toBe("notebook");
    expect(panelType("split-b")).toBe("media");
    expect(panelType("blank-only")).toBeUndefined();
    expect(panelType("typed")).toBe("media");
  });
});

// ── rename / delete sync ──────────────────────────────────────────────────

function syncModel(): Model {
  return makeModel([
    tabset("media", "media", [
      { id: "vid", component: "videoplayer", filePath: "/w/dir/sub/lec.mp4" },
      { id: "other", component: "videoplayer", filePath: "/w/dir2/lec.mp4" },
    ]),
    tabset("notebook", "notebook", [
      { id: "top", component: "notebook", filePath: "/w/a.md" },
      { id: "inner", component: "notebook", filePath: "/w/dir/x.md" },
      { id: "blank", component: "blank" },
    ]),
  ]);
}

function pathsById(model: Model): Record<string, { name: string; filePath: string }> {
  const out: Record<string, { name: string; filePath: string }> = {};
  model.visitNodes((node) => {
    if (node.getType() !== "tab") return;
    const t = node as TabNode;
    const filePath = t.getConfig()?.filePath;
    if (filePath) out[t.getId()] = { name: t.getName(), filePath };
  });
  return out;
}

describe("handleFileRenamed", () => {
  it.each([
    {
      label: "file",
      from: "/w/a.md",
      to: "/w/b.md",
      changed: { top: { name: "b.md", filePath: "/w/b.md" } },
    },
    {
      label: "folder (descendants at any depth, sibling prefix untouched)",
      from: "/w/dir",
      to: "/w/Course 1",
      changed: {
        vid: { name: "lec.mp4", filePath: "/w/Course 1/sub/lec.mp4" },
        inner: { name: "x.md", filePath: "/w/Course 1/x.md" },
      },
    },
  ])("updates tabs for a renamed $label", ({ from, to, changed }) => {
    const model = syncModel();
    useModel(model);
    const before = pathsById(model);

    handleFileRenamed(from, to);

    expect(pathsById(model)).toEqual({ ...before, ...changed });
    expect(persistLayout).toHaveBeenCalledTimes(1);
  });

  it("keeps other config keys on the renamed tab", () => {
    const model = makeModel([
      tabset("notebook", "notebook", [
        { id: "t", component: "notebook", filePath: "/w/a.md", extra: { mode: "source" } },
      ]),
    ]);
    useModel(model);

    handleFileRenamed("/w/a.md", "/w/b.md");

    expect(tabNode(model, "t").getConfig()).toEqual({ filePath: "/w/b.md", mode: "source" });
  });

  it.each([
    ["unrelated path", "/w/zzz.md"],
    ["prefix without separator", "/w/di"],
  ])("changes nothing for %s", (_label, from) => {
    const model = syncModel();
    useModel(model);
    const before = pathsById(model);

    handleFileRenamed(from, "/w/new");

    expect(pathsById(model)).toEqual(before);
    expect(persistLayout).not.toHaveBeenCalled();
  });
});

describe("handleFileDeleted", () => {
  it.each([
    ["file", "/w/a.md", ["vid", "other", "inner"]],
    ["folder and descendants", "/w/dir", ["other", "top"]],
  ])("closes tabs for a deleted %s", (_label, deleted, remaining) => {
    const model = syncModel();
    useModel(model);

    handleFileDeleted(deleted);

    expect(Object.keys(pathsById(model)).sort()).toEqual([...remaining].sort());
    expect(model.getNodeById("blank")).toBeDefined();
    expect(persistLayout).toHaveBeenCalledTimes(1);
  });

  it.each([
    ["unrelated path", "/w/zzz.md"],
    ["prefix without separator", "/w/di"],
  ])("closes nothing for %s", (_label, deleted) => {
    const model = syncModel();
    useModel(model);

    handleFileDeleted(deleted);

    expect(Object.keys(pathsById(model))).toHaveLength(4);
    expect(persistLayout).not.toHaveBeenCalled();
  });
});

beforeEach(() => {
  useLayoutStore.setState({ model: null });
});
