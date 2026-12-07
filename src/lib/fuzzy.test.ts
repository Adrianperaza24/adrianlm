import { describe, expect, it } from "vitest";
import { fuzzyMatch, rankFiles, scoreFile } from "./fuzzy";

const file = (rel_path: string) => ({ rel_path, name: rel_path.split("/").pop()! });

describe("fuzzyMatch", () => {
  it.each([
    ["xyz", "lecture.md"],
    ["abcd", "abc"],
    ["ba", "ab"], // order matters
    ["lecc", "lecture.md"],
    ["é", "cafe.md"], // no accent folding
  ])("%j does not match %j", (q, t) => {
    expect(fuzzyMatch(q, t)).toBeNull();
  });

  it.each([
    // [query, target, positions]
    ["lec", "notes/lecture.md", [6, 7, 8]],
    ["LEC", "notes/lecture.md", [6, 7, 8]], // case-insensitive
    ["lec", "LECTURE.md", [0, 1, 2]],
    ["ml", "machine-learning.md", [0, 8]], // word starts, not "...ning.md"
    ["nb", "course/NoteBook.md", [7, 11]], // camelCase hump
    ["cmd", "course/my-doc.md", [0, 7, 10]],
    ["caf", "Café — Week 1.md", [0, 1, 2]],
    ["l1", "lecture 1.mp4", [0, 8]],
  ])("%j in %j at %j", (q, t, positions) => {
    expect(fuzzyMatch(q, t)?.positions).toEqual(positions);
  });

  it("returns an empty match for an empty query", () => {
    expect(fuzzyMatch("", "x.md")).toEqual({ score: 0, positions: [] });
  });

  it.each([
    // [query, better, worse]
    ["lec", "lecture.md", "l_e_c.md"], // consecutive beats separated
    ["lec", "lecture.md", "electives.md"], // start of name beats middle
    ["ml", "machine-learning.md", "html.md"], // word boundaries beat a run mid-word
    ["nb", "NoteBook.md", "unbound.md"], // camelCase beats mid-word run
    ["intro", "intro.md", "intro-to-ml.md"], // exact name beats prefix
    ["w1", "week-1.md", "wiki/notes1.md"],
  ])("%j: %j outranks %j", (q, better, worse) => {
    expect(fuzzyMatch(q, better)!.score).toBeGreaterThan(fuzzyMatch(q, worse)!.score);
  });
});

describe("scoreFile", () => {
  it("prefers a match inside the file name and maps positions to rel_path", () => {
    const r = scoreFile("notes", file("course/week1/notes.md"))!;
    expect(r.positions).toEqual([13, 14, 15, 16, 17]);
  });

  it("falls back to a match across folders", () => {
    const r = scoreFile("cwl", file("course/week1/lecture.md"))!;
    expect(r.positions).toEqual([0, 7, 13]);
  });

  it("returns null when the path does not match", () => {
    expect(scoreFile("zzz", file("course/a.md"))).toBeNull();
  });
});

describe("rankFiles", () => {
  const entries = [
    "notes/a.md",
    "a/notes.md",
    "course/lecture 1.mp4",
    "course/lecture 2.mp4",
    "lecture.md",
    "electives/overview.md",
    "archive/2023/l/e/c.md",
    "Lectures/intro.md",
  ].map(file);

  const ranked = (q: string, limit = 50) => rankFiles(q, entries, limit).map((r) => r.entry.rel_path);

  it.each([
    ["notes", ["a/notes.md", "notes/a.md"]],
    ["lecture", ["lecture.md", "course/lecture 1.mp4", "course/lecture 2.mp4", "Lectures/intro.md"]],
    ["lec2", ["course/lecture 2.mp4"]],
    ["intro", ["Lectures/intro.md"]],
    ["lecture.md", ["lecture.md", "Lectures/intro.md"]], // L-e-c-t-u-r-e…/….md is a subsequence
  ])("%j → %j", (q, want) => {
    expect(ranked(q)).toEqual(want);
  });

  it("trims the query", () => {
    expect(ranked("  lecture.md  ")).toEqual(ranked("lecture.md"));
  });

  it("puts the closest matches first for a loose query", () => {
    expect(ranked("lec").slice(0, 3)).toEqual(["lecture.md", "course/lecture 1.mp4", "course/lecture 2.mp4"]);
    expect(ranked("lec")).toContain("archive/2023/l/e/c.md");
  });

  it("breaks score ties by shorter path, then alphabetically", () => {
    const tied = ["b/x.md", "a/x.md", "long/x.md"].map(file);
    expect(rankFiles("x.md", tied, 10).map((r) => r.entry.rel_path)).toEqual(["a/x.md", "b/x.md", "long/x.md"]);
  });

  it("respects the limit", () => {
    expect(ranked("e", 3)).toHaveLength(3);
  });

  it.each(["", "   "])("returns nothing for %j", (q) => {
    expect(ranked(q)).toEqual([]);
  });
});
