import ReactMarkdown from "react-markdown";
import remarkGfm from "remark-gfm";
import { remarkExcalidraw } from "../../lib/remarkExcalidraw";
import { ExcalidrawSnippet } from "./ExcalidrawSnippet";
import type { Components } from "react-markdown";
import type { ReactNode } from "react";

interface Props {
  content: string;
  mdFilePath: string;
}

export function MarkdownRenderer({ content, mdFilePath }: Props) {
  const components: Components & {
    "excalidraw-embed"?: (props: { path?: string }) => ReactNode;
  } = {
    // Excalidraw embed — injected by remarkExcalidraw plugin
    "excalidraw-embed": ({ path }) => {
      if (!path) return null;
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
      remarkPlugins={[remarkGfm, remarkExcalidraw]}
      components={components as Components}
    >
      {content}
    </ReactMarkdown>
  );
}
