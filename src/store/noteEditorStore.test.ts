import { beforeEach, describe, expect, it } from "vitest";
import { insertIntoNote, noteEditorFocused, noteTarget, registerNoteEditor, useNoteEditorStore } from "./noteEditorStore";
import { insertBlock } from "../components/notebook/MarkdownSourceEditor";

function fakeEditor() {
  const inserted: string[] = [];
  return { inserted, editor: { insertMarkdown: (md: string) => (inserted.push(md), true) } };
}

describe("note editor registry (L5)", () => {
  beforeEach(() => useNoteEditorStore.setState({ lastFocused: null }));

  it("targets the last focused note, else the only one", () => {
    const a = fakeEditor();
    const b = fakeEditor();
    const offA = registerNoteEditor("tab-a", "/w/a.md", a.editor);
    expect(noteTarget()).toEqual({ tabId: "tab-a", path: "/w/a.md" });

    const offB = registerNoteEditor("tab-b", "/w/b.md", b.editor);
    expect(noteTarget()).toBeNull(); // two notes, none focused: ambiguous
    expect(insertIntoNote("x")).toBeNull();

    noteEditorFocused("tab-b");
    expect(insertIntoNote("## Summary")).toBe("/w/b.md");
    expect(b.inserted).toEqual(["## Summary"]);

    offB(); // focused note closed: falls back to the only one left
    expect(noteTarget()?.path).toBe("/w/a.md");
    offA();
    expect(noteTarget()).toBeNull();
  });

  it("a stale unregister does not remove a newer editor for the same tab", () => {
    const off1 = registerNoteEditor("t", "/w/a.md", fakeEditor().editor);
    const off2 = registerNoteEditor("t", "/w/a.md", fakeEditor().editor);
    off1();
    expect(noteTarget()?.tabId).toBe("t");
    off2();
  });
});

describe("source-mode insertion", () => {
  it("puts the block on its own lines", () => {
    expect(insertBlock("", "## S", "")).toEqual({ value: "## S\n", caret: 5 });
    expect(insertBlock("intro", " ## S \n", "outro").value).toBe("intro\n\n## S\n\noutro");
    expect(insertBlock("intro\n", "## S", "\noutro").value).toBe("intro\n\n## S\n\noutro");
    expect(insertBlock("intro\n\n", "## S", "\n\noutro").value).toBe("intro\n\n## S\n\noutro");
    const r = insertBlock("a\n\n", "B", "");
    expect(r.value.slice(0, r.caret)).toBe("a\n\nB\n");
  });
});
