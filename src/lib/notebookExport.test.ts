import { beforeEach, describe, expect, it, vi } from "vitest";
import { exportToSvg } from "@excalidraw/excalidraw";
import { callsTo, mockCommands } from "../test/tauri";
import { exportNotebook } from "./notebookExport";

// The real package needs a DOM and canvas. The stand-in returns a marker
// object that the XMLSerializer stub below turns into a recognisable string.
vi.mock("@excalidraw/excalidraw", () => ({
  Excalidraw: () => null,
  exportToSvg: vi.fn(async ({ elements }: { elements: Array<{ id: string }> }) => ({
    ids: elements.map((e) => e.id).join(","),
  })),
}));

class FakeXMLSerializer {
  serializeToString(svg: { ids: string }): string {
    return `<svg ids="${svg.ids}"/>`;
  }
}

const NOTE = "/w/course/lecture.md";
const SAVE = "/out/lecture-export.md";

function scene(...ids: string[]): string {
  return JSON.stringify({ elements: ids.map((id) => ({ id })), appState: { viewBackgroundColor: "#fff" } });
}

/** Scripts Rust: files to read, and what the save dialog returns. */
function setup(files: Record<string, string>, savePath: string | null = SAVE) {
  mockCommands({
    read_file_text: ({ path }) => {
      const content = files[path as string];
      if (content === undefined) throw new Error(`Path does not exist: "${path}"`);
      return content;
    },
    write_file_text: () => null,
    pick_save_path: () => savePath,
  });
}

function writes(): Record<string, string> {
  return Object.fromEntries(callsTo("write_file_text").map((a) => [a.path as string, a.content as string]));
}

beforeEach(() => {
  vi.stubGlobal("XMLSerializer", FakeXMLSerializer);
  vi.spyOn(console, "error").mockImplementation(() => {});
  vi.mocked(exportToSvg).mockClear();
});

describe("exportNotebook", () => {
  it("writes a notebook without diagrams unchanged", async () => {
    setup({});
    const md = "# Lecture\n\nSome text.\n";

    await exportNotebook(NOTE, md);

    expect(callsTo("pick_save_path")).toEqual([{ title: "Export Notebook", defaultName: "lecture-export.md" }]);
    expect(writes()).toEqual({ [SAVE]: md });
  });

  it.each([
    // [fence path, file read, svg written, markdown reference]
    ["./diagram.excalidraw", "/w/course/diagram.excalidraw", "/w/course/diagram.svg", "./diagram.svg"],
    ["./assets/d.excalidraw", "/w/course/assets/d.excalidraw", "/w/course/assets/d.svg", "./assets/d.svg"],
    ["assets/d.excalidraw", "/w/course/assets/d.excalidraw", "/w/course/assets/d.svg", "assets/d.svg"],
    ["/abs/d.excalidraw", "/abs/d.excalidraw", "/abs/d.svg", "/abs/d.svg"],
    ["./Café diagram.excalidraw", "/w/course/Café diagram.excalidraw", "/w/course/Café diagram.svg", "./Café diagram.svg"],
  ])("fence %s → reads %s, writes %s, links %s", async (fencePath, readPath, svgPath, ref) => {
    setup({ [readPath]: scene("a", "b") });
    const md = `# L\n\n\`\`\`excalidraw ${fencePath}\n\`\`\`\n\nAfter.\n`;

    await exportNotebook(NOTE, md);

    expect(callsTo("read_file_text")).toEqual([{ path: readPath }]);
    expect(writes()).toEqual({
      [svgPath]: '<svg ids="a,b"/>',
      [SAVE]: `# L\n\n![Diagram](${ref})\n\nAfter.\n`,
    });
  });

  it("exports diagrams in light mode", async () => {
    setup({ "/w/course/d.excalidraw": scene("a") });

    await exportNotebook(NOTE, "```excalidraw ./d.excalidraw\n```");

    expect(exportToSvg).toHaveBeenCalledWith(
      expect.objectContaining({
        appState: expect.objectContaining({ exportWithDarkMode: false, viewBackgroundColor: "#fff" }),
        files: null,
      }),
    );
  });

  it("replaces every fence and keeps a failing one as is", async () => {
    setup({
      "/w/course/one.excalidraw": scene("1"),
      "/w/course/three.excalidraw": scene("3"),
      "/w/course/broken.excalidraw": "{not json",
    });
    const md = [
      "```excalidraw ./one.excalidraw",
      "```",
      "```excalidraw ./missing.excalidraw",
      "```",
      "```excalidraw ./broken.excalidraw",
      "```",
      "```excalidraw ./three.excalidraw",
      "```",
    ].join("\n");

    await exportNotebook(NOTE, md);

    expect(writes()[SAVE]).toBe(
      [
        "![Diagram](./one.svg)",
        "```excalidraw ./missing.excalidraw",
        "```",
        "```excalidraw ./broken.excalidraw",
        "```",
        "![Diagram](./three.svg)",
      ].join("\n"),
    );
    expect(console.error).toHaveBeenCalledTimes(2);
  });

  it.each([
    ["a fence with a body", "```excalidraw ./d.excalidraw\nnot empty\n```"],
    ["another language", "```js ./d.excalidraw\n```"],
    ["an indented fence", "  ```excalidraw ./d.excalidraw\n  ```"],
  ])("leaves %s alone", async (_label, md) => {
    setup({ "/w/course/d.excalidraw": scene("a") });

    await exportNotebook(NOTE, md);

    expect(callsTo("read_file_text")).toEqual([]);
    expect(writes()).toEqual({ [SAVE]: md });
  });

  it("writes SVGs but not the notebook when the save dialog is cancelled", async () => {
    setup({ "/w/course/d.excalidraw": scene("a") }, null);

    await exportNotebook(NOTE, "```excalidraw ./d.excalidraw\n```");

    expect(writes()).toEqual({ "/w/course/d.svg": '<svg ids="a"/>' });
  });

  it.each([
    ["/w/notes.md", "notes-export.md"],
    ["/w/Week 1.md", "Week 1-export.md"],
    ["/w/readme.markdown", "readme.markdown"],
  ])("suggests a file name for %s: %s", async (note, defaultName) => {
    setup({});
    await exportNotebook(note, "x");
    expect(callsTo("pick_save_path")).toEqual([{ title: "Export Notebook", defaultName }]);
  });
});
