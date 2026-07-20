import { Editor, rootCtx, defaultValueCtx } from "@milkdown/core";
import { commonmark } from "@milkdown/preset-commonmark";
import { gfm } from "@milkdown/preset-gfm";
import { listener, listenerCtx } from "@milkdown/plugin-listener";
import { nord } from "@milkdown/theme-nord";
import { useEditor, Milkdown, MilkdownProvider } from "@milkdown/react";
import { ProsemirrorAdapterProvider, useNodeViewFactory } from "@prosemirror-adapter/react";
import { excalidrawPlugin, excalidrawNode } from "../../lib/milkdownExcalidraw";
import { ExcalidrawSnippet } from "./ExcalidrawSnippet";
import { $view } from "@milkdown/utils";

interface WysiwygEditorProps {
  content: string;
  onChange: (markdown: string) => void;
  mdFilePath: string;
}

import { useNodeViewContext } from "@prosemirror-adapter/react";

const ExcalidrawNodeView = ({ mdFilePath }: { mdFilePath: string }) => {
  const { node } = useNodeViewContext();
  return <ExcalidrawSnippet path={node.attrs.path} mdFilePath={mdFilePath} />;
};

function WysiwygEditorInner({ content, onChange, mdFilePath }: WysiwygEditorProps) {
  const nodeViewFactory = useNodeViewFactory();

  useEditor((root) =>
    Editor.make()
      .config((ctx) => {
        ctx.set(rootCtx, root);
        ctx.set(defaultValueCtx, content);
        ctx.get(listenerCtx).markdownUpdated((_ctx, markdown, prevMarkdown) => {
          if (markdown !== prevMarkdown) {
            onChange(markdown);
          }
        });
      })
      .config(nord)
      .use(commonmark)
      .use(gfm)
      .use(listener)
      .use(excalidrawPlugin[0])
      .use(excalidrawPlugin[1])
      .use(
        $view(excalidrawNode, () =>
          nodeViewFactory({
            component: () => <ExcalidrawNodeView mdFilePath={mdFilePath} />,
          })
        )
      )
  );

  return <Milkdown />;
}

export function WysiwygEditor(props: WysiwygEditorProps) {
  return (
    <MilkdownProvider>
      <ProsemirrorAdapterProvider>
        <div className="milkdown-wrapper notebook-prose h-full w-full overflow-y-auto bg-base p-4">
          <WysiwygEditorInner {...props} />
        </div>
      </ProsemirrorAdapterProvider>
    </MilkdownProvider>
  );
}
