import { describe, expect, it } from "vitest";
import type { Code, Content, Root } from "mdast";
import { remarkExcalidraw } from "./remarkExcalidraw";

const transform = (remarkExcalidraw as unknown as () => (tree: Root) => void)();

function code(lang: string | null, meta: string | null, value = ""): Code {
  return { type: "code", lang, meta, value };
}

function embed(path: string) {
  return {
    type: "mdxJsxFlowElement",
    data: { hName: "excalidraw-embed", hProperties: { path } },
    children: [],
  };
}

function run(...children: Content[]): Root {
  const tree: Root = { type: "root", children };
  transform(tree);
  return tree;
}

describe("remarkExcalidraw", () => {
  it.each([
    ["path in meta", code("excalidraw", "./assets/a.excalidraw"), "./assets/a.excalidraw"],
    ["meta is trimmed", code("excalidraw", "  ./a.excalidraw  "), "./a.excalidraw"],
    ["absolute path", code("excalidraw", "/w/a.excalidraw"), "/w/a.excalidraw"],
    ["UTF-8 and spaces", code("excalidraw", "./Café diagram.excalidraw"), "./Café diagram.excalidraw"],
    ["no meta: path from body", code("excalidraw", null, "./b.excalidraw\n"), "./b.excalidraw"],
  ])("replaces a fence with an embed: %s", (_label, node, path) => {
    expect(run(node).children).toEqual([embed(path)]);
  });

  it.each([
    ["other language", code("js", "./a.excalidraw")],
    ["no language", code(null, "./a.excalidraw")],
    ["language is case-sensitive", code("Excalidraw", "./a.excalidraw")],
    ["no path at all", code("excalidraw", null, "")],
    ["whitespace-only path", code("excalidraw", null, "   \n")],
  ])("leaves the node alone: %s", (_label, node) => {
    const original = structuredClone(node);
    expect(run(node).children).toEqual([original]);
  });

  it("replaces nested fences and keeps sibling order", () => {
    const para = { type: "paragraph" as const, children: [{ type: "text" as const, value: "between" }] };
    const tree = run(
      code("excalidraw", "./one.excalidraw"),
      para,
      {
        type: "blockquote",
        children: [code("excalidraw", "./quoted.excalidraw"), code("python", null, "print()")],
      },
      code("excalidraw", "./two.excalidraw"),
    );

    expect(tree.children).toEqual([
      embed("./one.excalidraw"),
      para,
      { type: "blockquote", children: [embed("./quoted.excalidraw"), code("python", null, "print()")] },
      embed("./two.excalidraw"),
    ]);
  });
});
