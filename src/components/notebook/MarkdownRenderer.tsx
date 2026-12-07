import ReactMarkdown from "react-markdown";
import remarkGfm from "remark-gfm";
import { remarkExcalidraw } from "../../lib/remarkExcalidraw";
import { ExcalidrawSnippet } from "./ExcalidrawSnippet";
import type { Components } from "react-markdown";
import type { ReactNode } from "react";

interface Props {
  content: string;
  /** The note's path, used to resolve Excalidraw embeds. Omit for text that is
   *  not a note (assistant replies): embeds are then not expanded. */
  mdFilePath?: string;
}

export function MarkdownRenderer({ content, mdFilePath }: Props) {
  const components: Components & {
    "excalidraw-embed"?: (props: { path?: string }) => ReactNode;
  } = {
    // Excalidraw embed — injected by remarkExcalidraw plugin
    "excalidraw-embed": ({ path }) => {
      if (!path || !mdFilePath) return null;
      return <ExcalidrawSnippet path={path} mdFilePath={mdFilePath} />;
    },

    // Code blocks — pass through with syntax class, no Excalidraw (already handled)
    code({ className, children }) {
      return (
        <code className={className}>
          {children}
        </code>
      );
    },

    // Prevent in-WebView navigation — links are display-only in the notebook
    a({ href, children }) {
      return (
        <a
          href={href}
          onClick={(e) => e.preventDefault()}
          title={href}
        >
          {children}
        </a>
      );
    },
  };

  return (
    <ReactMarkdown
      remarkPlugins={mdFilePath ? [remarkGfm, remarkExcalidraw] : [remarkGfm]}
      components={components as Components}
    >
      {content}
    </ReactMarkdown>
  );
}
