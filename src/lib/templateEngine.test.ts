import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { callsTo, mockCommands } from "../test/tauri";
import { handleFileDeleted, handleFileRenamed } from "./tabRouter";
import {
  createEmptyFile,
  createEmptyFolder,
  createFromTemplate,
  deletePath,
  duplicatePath,
  getTemplates,
  renamePath,
  revealInFinder,
  seedDefaultTemplates,
} from "./templateEngine";

// path.join is itself an IPC call in Tauri; stand in with a POSIX join.
vi.mock("@tauri-apps/api/path", () => ({
  join: vi.fn(async (...parts: string[]) => parts.join("/").replace(/\/+/g, "/")),
}));

vi.mock("./tabRouter", () => ({
  handleFileRenamed: vi.fn(),
  handleFileDeleted: vi.fn(),
}));

beforeEach(() => {
  vi.mocked(handleFileRenamed).mockReset();
  vi.mocked(handleFileDeleted).mockReset();
  vi.spyOn(console, "error").mockImplementation(() => {});
});

afterEach(() => {
  vi.useRealTimers();
});

describe("getTemplates / seedDefaultTemplates", () => {
  const templates = [
    { name: "Lecture.md", path: "/w/.templates/Lecture.md", isDir: false },
    { name: "Course", path: "/w/.templates/Course", isDir: true },
  ];

  it.each([
    ["getTemplates", getTemplates, "get_templates", templates],
    ["seedDefaultTemplates", seedDefaultTemplates, "seed_default_templates", ["Lecture.md"]],
  ] as const)("%s returns the Rust result", async (_name, fn, cmd, result) => {
    mockCommands({ [cmd]: () => result });
    await expect(fn()).resolves.toEqual(result);
    expect(callsTo(cmd)).toEqual([{}]);
  });

  it.each([
    ["getTemplates", getTemplates, "get_templates"],
    ["seedDefaultTemplates", seedDefaultTemplates, "seed_default_templates"],
  ] as const)("%s returns [] when Rust rejects", async (_name, fn, cmd) => {
    mockCommands({
      [cmd]: () => {
        throw new Error("No workspace folder is open");
      },
    });
    await expect(fn()).resolves.toEqual([]);
    expect(console.error).toHaveBeenCalled();
  });
});

describe("createFromTemplate", () => {
  it.each([
    // [local date, expected dateStr]
    [new Date(2026, 0, 5, 9, 0), "2026-01-05"],
    [new Date(2026, 11, 31, 23, 59), "2026-12-31"],
    [new Date(2027, 1, 1, 0, 1), "2027-02-01"],
  ])("passes the local date %s as %s", async (now, dateStr) => {
    vi.useFakeTimers({ toFake: ["Date"] });
    vi.setSystemTime(now);
    mockCommands({ apply_template: () => "/w/Lecture 3.md" });

    await expect(createFromTemplate("/w/.templates/Lecture.md", "/w", "  Lecture 3  ", false)).resolves.toBe(
      "/w/Lecture 3.md",
    );

    expect(callsTo("apply_template")).toEqual([
      {
        templatePath: "/w/.templates/Lecture.md",
        targetDir: "/w",
        providedName: "Lecture 3",
        dateStr,
        isDir: false,
      },
    ]);
  });

  it("propagates a Rust refusal", async () => {
    mockCommands({
      apply_template: () => {
        throw new Error("already exists");
      },
    });
    await expect(createFromTemplate("/w/.templates/Course", "/w", "ML", true)).rejects.toThrow("already exists");
  });
});

describe("createEmptyFile", () => {
  it.each([
    ["notes", "/w/notes.md"],
    ["  notes  ", "/w/notes.md"],
    ["Week 1 – intro", "/w/Week 1 – intro.md"],
    ["data.json", "/w/data.json"],
    ["board.excalidraw", "/w/board.excalidraw"],
    ["v1.2 draft", "/w/v1.2 draft"], // has a dot: left as is
    [".gitignore", "/w/.gitignore"],
  ])("%j → %s", async (name, path) => {
    mockCommands({ create_file: () => null });

    await expect(createEmptyFile("/w", name)).resolves.toBe(path);

    expect(callsTo("create_file")).toEqual([{ path, content: "" }]);
  });
});

describe("createEmptyFolder", () => {
  it.each([
    ["Lectures", "/w/Lectures"],
    ["  Week 2  ", "/w/Week 2"],
  ])("%j → %s", async (name, path) => {
    mockCommands({ create_folder: () => null });

    await expect(createEmptyFolder("/w", name)).resolves.toBe(path);

    expect(callsTo("create_folder")).toEqual([{ path }]);
  });
});

describe("renamePath / deletePath", () => {
  it("renames, then syncs tabs", async () => {
    mockCommands({ rename_path: () => null });

    await renamePath("/w/a.md", "/w/b.md");

    expect(callsTo("rename_path")).toEqual([{ oldPath: "/w/a.md", newPath: "/w/b.md" }]);
    expect(handleFileRenamed).toHaveBeenCalledWith("/w/a.md", "/w/b.md");
  });

  it("does not sync tabs when the rename fails", async () => {
    mockCommands({
      rename_path: () => {
        throw new Error("Access denied");
      },
    });

    await expect(renamePath("/w/a.md", "/elsewhere/b.md")).rejects.toThrow("Access denied");
    expect(handleFileRenamed).not.toHaveBeenCalled();
  });

  it("deletes, then closes tabs", async () => {
    mockCommands({ delete_file_or_folder: () => null });

    await deletePath("/w/dir");

    expect(callsTo("delete_file_or_folder")).toEqual([{ path: "/w/dir" }]);
    expect(handleFileDeleted).toHaveBeenCalledWith("/w/dir");
  });

  it("does not close tabs when the delete fails", async () => {
    mockCommands({
      delete_file_or_folder: () => {
        throw new Error("Not allowed on the workspace");
      },
    });

    await expect(deletePath("/w")).rejects.toThrow();
    expect(handleFileDeleted).not.toHaveBeenCalled();
  });
});

describe("duplicatePath / revealInFinder", () => {
  it("returns the duplicate's path", async () => {
    mockCommands({ duplicate_path: () => "/w/a copy.md" });

    await expect(duplicatePath("/w/a.md")).resolves.toBe("/w/a copy.md");
    expect(callsTo("duplicate_path")).toEqual([{ srcPath: "/w/a.md" }]);
  });

  it("reveals the path", async () => {
    mockCommands({ reveal_in_finder: () => null });

    await revealInFinder("/w/a.md");
    expect(callsTo("reveal_in_finder")).toEqual([{ path: "/w/a.md" }]);
  });
});
