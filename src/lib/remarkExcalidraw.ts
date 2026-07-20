import { visit } from "unist-util-visit";
import type { Root, Code } from "mdast";
import type { Plugin } from "unified";

/**
 * Remark plugin that transforms fenced code blocks tagged with the
 * "excalidraw" language into custom hast nodes renderable by React-Markdown.
 *
 * Markdown syntax:
 *   ```excalidraw ./assets/lecture-01/arch-diagram.excalidraw
 *   ```
 *
 * The file path sits in `node.meta` (the info string after the language tag).
 * Falls back to the code body (`node.value`) if meta is absent, for flexibility.
 *
 * The resulting hast node is picked up by react-markdown's `components` map
 * under the key "excalidraw-embed".
 */
export const remarkExcalidraw: Plugin<[], Root> = () => {
  return (tree) => {
    visit(tree, "code", (node: Code, index, parent) => {
      if (node.lang !== "excalidraw") return;

      const filePath = (node.meta ?? node.value ?? "").trim();

      if (!filePath || !parent || index === undefined) return;

      // Replace the code node with a custom hast element node
      parent.children.splice(index, 1, {
        type: "mdxJsxFlowElement" as never, // typed as never to satisfy mdast Root
        data: {
          hName: "excalidraw-embed",
          hProperties: { path: filePath },
        },
        children: [],
      } as unknown as Code);
    });
  };
};
