import { describe, expect, it } from "vitest";
import { activeMention, completeMention, isMentionable, joinRoot, mentionRef, rankMentions } from "./mentions";
import type { FileIndexEntry } from "../store/fileIndexStore";

const f = (rel_path: string, kind: "file" | "dir" = "file"): FileIndexEntry => ({
  rel_path,
  name: rel_path.split("/").pop()!,
  kind,
});

describe("activeMention", () => {
  it("finds the @ before the caret at the start or after whitespace", () => {
    expect(activeMention("@lec", 4)).toEqual({ start: 0, query: "lec" });
    expect(activeMention("explain @week1/no", 17)).toEqual({ start: 8, query: "week1/no" });
    expect(activeMention("line\n@x", 7)).toEqual({ start: 5, query: "x" });
    expect(activeMention("hi @", 4)).toEqual({ start: 3, query: "" });
  });

  it("ignores e-mail addresses, finished mentions and text after the caret", () => {
    expect(activeMention("mail me@x.com", 13)).toBeNull();
    expect(activeMention("@lec done", 9)).toBeNull();
    expect(activeMention("@lecture", 4)).toEqual({ start: 0, query: "lec" });
    expect(activeMention("no mention", 10)).toBeNull();
  });
});

describe("rankMentions", () => {
  const entries = [
    f("week 1", "dir"),
    f("week 1/lecture 1.mp4"),
    f("week 1/lecture notes.md"),
    f("week 1/slides lecture.pdf"),
    f("archive/old/electric.md"),
  ];

  it("ranks files only, skipping folders and binary files", () => {
    const names = rankMentions("lec", entries).map((r) => r.entry.rel_path);
    expect(names).toContain("week 1/lecture 1.mp4");
    expect(names).toContain("week 1/lecture notes.md");
    expect(names).not.toContain("week 1");
    expect(names).not.toContain("week 1/slides lecture.pdf");
    expect(names.indexOf("week 1/lecture notes.md")).toBeLessThan(names.indexOf("archive/old/electric.md"));
  });

  it("returns nothing for an empty query and respects the limit", () => {
    expect(rankMentions("", entries)).toEqual([]);
    expect(rankMentions("e", entries, 1)).toHaveLength(1);
  });

  it("isMentionable keeps text-like and media files", () => {
    expect(isMentionable(f("a.txt"))).toBe(true);
    expect(isMentionable(f("Makefile"))).toBe(true);
    expect(isMentionable(f("a.M4A"))).toBe(true);
    expect(isMentionable(f("a.png"))).toBe(false);
  });
});

describe("mentionRef", () => {
  it("attaches notes as files and media as transcripts, with absolute paths", () => {
    expect(mentionRef("/w/", f("week 1/notes.md"))).toEqual({ kind: "file", path: "/w/week 1/notes.md" });
    expect(mentionRef("/w", f("lec.MP3"))).toEqual({ kind: "transcript", mediaPath: "/w/lec.MP3" });
  });

  it("joins Windows roots with backslashes", () => {
    expect(joinRoot("C:\\Users\\a\\course", "week 1/n.md")).toBe("C:\\Users\\a\\course\\week 1\\n.md");
  });
});

describe("completeMention", () => {
  it("replaces the typed query with @name and a space", () => {
    const text = "summarize @lec please";
    const m = activeMention(text, 14)!;
    expect(completeMention(text, m, "lecture 1.mp4")).toEqual({
      text: "summarize @lecture 1.mp4 please",
      caret: "summarize @lecture 1.mp4 ".length,
    });
  });

  it("completes at the end of the text", () => {
    const m = activeMention("@no", 3)!;
    expect(completeMention("@no", m, "notes.md")).toEqual({ text: "@notes.md ", caret: 10 });
  });
});
