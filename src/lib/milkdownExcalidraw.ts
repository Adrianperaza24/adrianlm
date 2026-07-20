import { $node, $remark } from "@milkdown/utils";
import { remarkExcalidraw } from "./remarkExcalidraw";

export const excalidrawRemarkPlugin = $remark("remarkExcalidraw", () => remarkExcalidraw as any);

export const excalidrawNode = $node("excalidraw", () => ({
  group: "block",
  atom: true,
  isolating: true,
  marks: "",
  attrs: {
    path: { default: "" },
  },
  parseDOM: [
    {
      tag: "div[data-type='excalidraw']",
      getAttrs: (dom) => ({
        path: (dom as HTMLElement).getAttribute("data-path"),
      }),
    },
  ],
  toDOM: (node) => [
    "div",
    {
      "data-type": "excalidraw",
      "data-path": node.attrs.path,
    },
  ],
  parseMarkdown: {
    match: (node) => node.type === "excalidraw",
    runner: (state, node, type) => {
      state.addNode(type, { path: (node as any).path as string });
    },
  },
  toMarkdown: {
    match: (node) => node.type.name === "excalidraw",
    runner: (state, node) => {
      state.addNode("code", undefined, node.attrs.path, { lang: "excalidraw" });
    },
  },
}));

export const excalidrawPlugin = [excalidrawRemarkPlugin, excalidrawNode];
