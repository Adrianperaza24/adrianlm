import { beforeEach, describe, expect, it, vi } from "vitest";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import ReactMarkdown from "react-markdown";
import remarkGfm from "remark-gfm";
import { callsTo, mockCommands } from "../test/tauri";
import headingSlugs from "./__fixtures__/heading_slugs.json";

const routed: string[] = [];
vi.mock("./tabRouter", () => ({
  canRoute: (p: string) => /\.(md|mp4|mp3|pdf)$/.test(p),
  routeFile: (p: string) => routed.push(p),
}));

const {
  slugify,
  parseTime,
  parseRef,
  refHref,
  linkTimestamps,
  linkBareRefs,
  checkRef,
  clearRefCache,
  openReference,
  useReferenceStore,
  findHeading,
} = await import("./references");
const { useTranscriptionStore } = await import("../store/transcriptionStore");
const { useFileSystemStore } = await import("../store/fileSystemStore");
const { usePdfNavStore } = await import("./pdf");

beforeEach(() => {
  routed.length = 0;
  clearRefCache();
  useReferenceStore.setState({ pending: null });
  useTranscriptionStore.getState().clearSeekRequest();
  usePdfNavStore.getState().clearPageRequest();
});

describe("slugify", () => {
  it("lowercases, drops punctuation and hyphenates spaces", () => {
    expect(slugify("2. Eigenvalues & Eigenvectors!")).toBe("2-eigenvalues-eigenvectors");
    expect(slugify("  Introducción  a la Física ")).toBe("introducción-a-la-física");
    expect(slugify("a -- b")).toBe("a-b");
    expect(slugify("???")).toBe("");
  });
});

/** A heading's text as the browser would show it (`textContent`), rendered through remark like the notebook. */
function renderedHeadingText(markdown: string): string {
  const html = renderToStaticMarkup(createElement(ReactMarkdown, { remarkPlugins: [remarkGfm] }, `## ${markdown}`));
  const inner = /^<h2>([\s\S]*)<\/h2>$/.exec(html)?.[1] ?? "";
  return inner
    .replace(/<[^>]*>/g, "")
    .replace(/&#x([0-9a-f]+);/gi, (_, h) => String.fromCodePoint(parseInt(h, 16)))
    .replace(/&#(\d+);/g, (_, d) => String.fromCodePoint(Number(d)))
    .replace(/&quot;/g, '"')
    .replace(/&lt;/g, "<")
    .replace(/&gt;/g, ">")
    .replace(/&amp;/g, "&");
}

describe("heading slug fixture (shared with the Rust chunker, R2)", () => {
  it.each(headingSlugs.cases)("$markdown → $slug", ({ markdown, text, slug }) => {
    expect(renderedHeadingText(markdown)).toBe(text);
    expect(slugify(text)).toBe(slug);
  });
});

describe("parseTime", () => {
  it("reads seconds, mm:ss and h:mm:ss", () => {
    expect(parseTime("750")).toBe(750);
    expect(parseTime("12:30")).toBe(750);
    expect(parseTime("1:02:03")).toBe(3723);
    expect(parseTime("12:3")).toBeNull();
    expect(parseTime("abc")).toBeNull();
  });
});

describe("parseRef", () => {
  it("reads the path and a heading anchor", () => {
    expect(parseRef("adrianlm://open?path=week%201/notes%20%C3%A1.md#Matrix-Rank")).toEqual({
      path: "week 1/notes á.md",
      anchor: { kind: "heading", slug: "matrix-rank" },
    });
  });

  it("reads a time anchor in seconds or mm:ss", () => {
    expect(parseRef("adrianlm://open?path=lec.mp4#t=750")?.anchor).toEqual({ kind: "time", seconds: 750 });
    expect(parseRef("adrianlm://open?path=lec.mp4#t=12:30")?.anchor).toEqual({ kind: "time", seconds: 750 });
    expect(parseRef("adrianlm://open?path=lec.mp4#t=soon")?.anchor).toBeNull();
  });

  it("reads a page anchor (R7)", () => {
    expect(parseRef("adrianlm://open?path=books/BDA3.pdf#page=40")).toEqual({ path: "books/BDA3.pdf", anchor: { kind: "page", page: 40 } });
    expect(parseRef("adrianlm://open?path=a.pdf#page=0")?.anchor).toBeNull();
    expect(parseRef("adrianlm://open?path=a.pdf#page=x")?.anchor).toEqual({ kind: "heading", slug: "pagex" });
    expect(parseRef(refHref("a b.pdf", { kind: "page", page: 7 }))).toEqual({ path: "a b.pdf", anchor: { kind: "page", page: 7 } });
    expect(refHref("a.pdf", { kind: "page", page: 7 })).toBe("adrianlm://open?path=a.pdf#page=7");
  });

  it("has no anchor without a fragment", () => {
    expect(parseRef("adrianlm://open?path=a.md")).toEqual({ path: "a.md", anchor: null });
  });

  it("rejects other links and links without a path", () => {
    expect(parseRef("https://example.com")).toBeNull();
    expect(parseRef("adrianlm://open?x=1")).toBeNull();
    expect(parseRef("adrianlm://delete?path=a.md")).toBeNull();
    expect(parseRef(undefined)).toBeNull();
  });

  it("keeps malformed escapes as they are", () => {
    expect(parseRef("adrianlm://open?path=100%.md")?.path).toBe("100%.md");
  });

  it("round-trips refHref", () => {
    const href = refHref("a b/c#d.md", { kind: "heading", slug: "x" });
    expect(parseRef(href)).toEqual({ path: "a b/c#d.md", anchor: { kind: "heading", slug: "x" } });
    expect(parseRef(refHref("v.mp4", { kind: "time", seconds: 61.7 }))?.anchor).toEqual({ kind: "time", seconds: 61 });
  });
});

describe("linkBareRefs", () => {
  it("turns bracketed or bare reference URLs into links, leaving links and code alone", () => {
    const u = "adrianlm://open?path=A%20B/lec%203.mp4#t=1004";
    expect(linkBareRefs(`Counts [${u}].`)).toBe(`Counts [16:44](${u}).`);
    expect(linkBareRefs(`See ${u}. Next`)).toBe(`See [16:44](${u}). Next`);
    expect(linkBareRefs("[adrianlm://open?path=w/n.md#matrix-rank]")).toBe("[matrix-rank](adrianlm://open?path=w/n.md#matrix-rank)");
    expect(linkBareRefs("[adrianlm://open?path=w/n.md]")).toBe("[n.md](adrianlm://open?path=w/n.md)");
    expect(linkBareRefs("[adrianlm://open?path=l.mp4#t=4000]")).toBe("[1:06:40](adrianlm://open?path=l.mp4#t=4000)");
    expect(linkBareRefs("adrianlm://open?path=b.pdf#page=12")).toBe("[p. 12](adrianlm://open?path=b.pdf#page=12)");
    // Label and URL inside one pair of brackets (gemma4:e4b, R7 live check).
    const pdf = "adrianlm://open?path=S%20C/books/stan.pdf#page=126";
    expect(linkBareRefs(`Marginalize. [S C/books/stan.pdf (${pdf})]\n`)).toBe(`Marginalize. [S C/books/stan.pdf](${pdf})\n`);
    expect(linkBareRefs(`[p. 5 (${pdf})](${pdf})`)).toBe(`[p. 5 (${pdf})](${pdf})`);
    const kept = `[Rank](${u}) <${u}> \`${u}\` [${u}](${u})`;
    expect(linkBareRefs(kept)).toBe(kept);
  });
});

describe("linkTimestamps", () => {
  it("links bracketed timestamps to the media", () => {
    expect(linkTimestamps("Intro [0:45], proof [1:02:03].", "lec 1.mp4")).toBe(
      "Intro [0:45](adrianlm://open?path=lec%201.mp4#t=45), proof [1:02:03](adrianlm://open?path=lec%201.mp4#t=3723).",
    );
  });

  it("leaves links, escapes and code alone", () => {
    const md = "[1:00](https://x) \\[2:00] `[3:00]`\n```\n[4:00]\n```\n[5:00]";
    const out = linkTimestamps(md, "v.mp4");
    expect(out).toContain("[1:00](https://x)");
    expect(out).toContain("\\[2:00]");
    expect(out).toContain("`[3:00]`");
    expect(out).toContain("\n[4:00]\n");
    expect(out).toContain("[5:00](adrianlm://open?path=v.mp4#t=300)");
  });
});

describe("checkRef", () => {
  it("batches paths into one call and caches answers", async () => {
    mockCommands({
      llm_check_refs: ({ paths }) =>
        (paths as string[]).map((p) => ({ path: p, abs: p.endsWith(".env") ? null : `/w/${p}` })),
    });
    const [a, b, c] = await Promise.all([checkRef("a.md"), checkRef(".env"), checkRef("a.md")]);
    expect([a, b, c]).toEqual(["/w/a.md", null, "/w/a.md"]);
    expect(callsTo("llm_check_refs")).toEqual([{ paths: ["a.md", ".env"] }]);
    await checkRef("a.md");
    expect(callsTo("llm_check_refs")).toHaveLength(1);
  });

  it("splits large batches", async () => {
    mockCommands({ llm_check_refs: ({ paths }) => (paths as string[]).map((p) => ({ path: p, abs: p })) });
    await Promise.all(Array.from({ length: 70 }, (_, i) => checkRef(`n${i}.md`)));
    expect(callsTo("llm_check_refs").map((a) => (a.paths as string[]).length)).toEqual([64, 6]);
  });

  it("answers null on failure and asks again next time", async () => {
    mockCommands({});
    expect(await checkRef("a.md")).toBeNull();
    mockCommands({ llm_check_refs: () => [{ path: "a.md", abs: "/w/a.md" }] });
    expect(await checkRef("a.md")).toBe("/w/a.md");
  });

  it("forgets answers when the workspace changes", async () => {
    mockCommands({ llm_check_refs: () => [{ path: "a.md", abs: "/w/a.md" }] });
    await checkRef("a.md");
    useFileSystemStore.setState({ rootPath: "/other" });
    await checkRef("a.md");
    expect(callsTo("llm_check_refs")).toHaveLength(2);
  });
});

describe("openReference", () => {
  it("opens a note and leaves the heading for the tab", () => {
    expect(openReference("/w/a.md", { kind: "heading", slug: "rank" })).toBe(true);
    expect(routed).toEqual(["/w/a.md"]);
    expect(useReferenceStore.getState().pending).toEqual({ path: "/w/a.md", slug: "rank" });
  });

  it("opens media and asks for a seek", () => {
    openReference("/w/v.mp4", { kind: "time", seconds: 90 });
    expect(routed).toEqual(["/w/v.mp4"]);
    expect(useTranscriptionStore.getState().seekRequest).toEqual({ filePath: "/w/v.mp4", time: 90 });
  });

  it("opens a PDF and asks the reader for the page (R7)", () => {
    expect(openReference("/w/books/BDA3.pdf", { kind: "page", page: 40 })).toBe(true);
    expect(routed).toEqual(["/w/books/BDA3.pdf"]);
    expect(usePdfNavStore.getState().pageRequest).toEqual({ path: "/w/books/BDA3.pdf", page: 40 });
    expect(useReferenceStore.getState().pending).toBeNull();
  });

  it("refuses files no tab can show", () => {
    expect(openReference("/w/a.txt", null)).toBe(false);
    expect(routed).toEqual([]);
  });
});

describe("findHeading", () => {
  it("matches the exact slug first, then a prefix", () => {
    // No DOM in these tests: a root that only answers the heading query.
    const hs = [
      { tagName: "H2", textContent: "Rank and nullity" },
      { tagName: "H3", textContent: "Rank" },
    ];
    const root = { querySelectorAll: () => hs } as unknown as ParentNode;
    expect(findHeading(root, "rank")?.tagName).toBe("H3");
    expect(findHeading(root, "rank-and")?.tagName).toBe("H2");
    expect(findHeading(root, "trace")).toBeNull();
  });
});
