import { forwardRef, useCallback, useEffect, useImperativeHandle, useRef, useState } from "react";
import { Editor, rootCtx, defaultValueCtx, editorViewCtx, schemaCtx } from "@milkdown/core";
import { commonmark, blockquoteAttr, toggleStrongCommand, toggleEmphasisCommand, toggleInlineCodeCommand, wrapInHeadingCommand, wrapInBlockquoteCommand, wrapInBulletListCommand, wrapInOrderedListCommand, createCodeBlockCommand } from "@milkdown/preset-commonmark";
import { gfm, toggleStrikethroughCommand, insertTableCommand } from "@milkdown/preset-gfm";
import { listener, listenerCtx } from "@milkdown/plugin-listener";
import { prism } from "@milkdown/plugin-prism";
import { math } from "@milkdown/plugin-math";
import { indent } from "@milkdown/plugin-indent";
import { nord } from "@milkdown/theme-nord";
import { useEditor, Milkdown, MilkdownProvider } from "@milkdown/react";
import { ProsemirrorAdapterProvider, useNodeViewFactory, useNodeViewContext } from "@prosemirror-adapter/react";
import { excalidrawPlugin, excalidrawNode } from "../../lib/milkdownExcalidraw";
import { ExcalidrawSnippet } from "./ExcalidrawSnippet";
import { $view, replaceAll, callCommand, insert } from "@milkdown/utils";
import { posToDOMRect } from "@milkdown/prose";
import { createExcalidrawDiagram } from "../../lib/notebookAssetService";

export interface WysiwygEditorHandle {
  insertDiagram: (name?: string) => Promise<void>;
  reloadContent: (newContent: string) => void;
  /** Insert Markdown at the cursor (replacing any selection). */
  insertMarkdown: (markdown: string) => boolean;
}

interface WysiwygEditorProps {
  content: string;
  onChange: (markdown: string) => void;
  mdFilePath: string;
}

const ExcalidrawNodeView = ({ mdFilePath }: { mdFilePath: string }) => {
  const { node } = useNodeViewContext();
  return <ExcalidrawSnippet path={node.attrs.path} mdFilePath={mdFilePath} />;
};

interface SlashOption {
  id: string;
  title: string;
  desc: string;
  icon: string;
  action: (view: any, schema: any, editor: Editor) => void | Promise<void>;
}

interface InnerProps extends WysiwygEditorProps {
  onHandleReady: (handle: WysiwygEditorHandle) => void;
}

function WysiwygEditorInner({ content, onChange, mdFilePath, onHandleReady }: InnerProps) {
  const nodeViewFactory = useNodeViewFactory();
  const editorRef = useRef<Editor | null>(null);
  const containerRef = useRef<HTMLDivElement>(null);

  // Slash menu state
  const [slashMenu, setSlashMenu] = useState<{ x: number; y: number; from: number; to: number; filter: string } | null>(null);
  const [slashIndex, setSlashIndex] = useState(0);

  // Tooltip bubble menu state
  const [tooltip, setTooltip] = useState<{ x: number; y: number; text: string } | null>(null);

  // Insert Excalidraw node helper
  const insertExcalidrawNode = useCallback((relPath: string) => {
    const editor = editorRef.current;
    if (!editor) return;
    editor.action((ctx) => {
      const view = ctx.get(editorViewCtx);
      const schema = ctx.get(schemaCtx);
      const nodeType = schema.nodes["excalidraw"];
      if (!nodeType) return;
      const node = nodeType.create({ path: relPath });
      const tr = view.state.tr.replaceSelectionWith(node);
      view.dispatch(tr);
      view.focus();
    });
  }, []);

  // Expose methods to parent
  useEffect(() => {
    onHandleReady({
      insertDiagram: async (name?: string) => {
        try {
          const relPath = await createExcalidrawDiagram(mdFilePath, name);
          insertExcalidrawNode(relPath);
        } catch (err) {
          console.error("[WysiwygEditor] Failed to insert diagram:", err);
        }
      },
      insertMarkdown: (markdown: string) => {
        const editor = editorRef.current ?? get();
        if (!editor) return false;
        editor.action((ctx) => {
          insert(markdown)(ctx);
          const view = ctx.get(editorViewCtx);
          view.dispatch(view.state.tr.scrollIntoView());
          view.focus();
        });
        return true;
      },
      reloadContent: (newContent: string) => {
        const editor = editorRef.current;
        if (!editor) return;
        editor.action((ctx) => {
          replaceAll(newContent)(ctx);
        });
      },
    });
  }, [mdFilePath, insertExcalidrawNode, onHandleReady]);

  const slashOptions: SlashOption[] = [
    {
      id: "diagram",
      title: "Excalidraw Diagram",
      desc: "Insert co-located interactive whiteboard",
      icon: "🎨",
      action: async () => {
        const relPath = await createExcalidrawDiagram(mdFilePath);
        insertExcalidrawNode(relPath);
      },
    },
    {
      id: "h1",
      title: "Heading 1",
      desc: "Large section header",
      icon: "H1",
      action: (_view, _schema, editor) => {
        editor.action(callCommand(wrapInHeadingCommand.key as any, 1));
      },
    },
    {
      id: "h2",
      title: "Heading 2",
      desc: "Medium subsection header",
      icon: "H2",
      action: (_view, _schema, editor) => {
        editor.action(callCommand(wrapInHeadingCommand.key as any, 2));
      },
    },
    {
      id: "h3",
      title: "Heading 3",
      desc: "Small header",
      icon: "H3",
      action: (_view, _schema, editor) => {
        editor.action(callCommand(wrapInHeadingCommand.key as any, 3));
      },
    },
    {
      id: "bullet",
      title: "Bullet List",
      desc: "Simple unnumbered list",
      icon: "•",
      action: (_view, _schema, editor) => {
        editor.action(callCommand(wrapInBulletListCommand.key as any));
      },
    },
    {
      id: "ordered",
      title: "Numbered List",
      desc: "Sequential numbered list",
      icon: "1.",
      action: (_view, _schema, editor) => {
        editor.action(callCommand(wrapInOrderedListCommand.key as any));
      },
    },
    {
      id: "code",
      title: "Code Block",
      desc: "Syntax-highlighted code block",
      icon: "</>",
      action: (_view, _schema, editor) => {
        editor.action(callCommand(createCodeBlockCommand.key as any));
      },
    },
    {
      id: "quote",
      title: "Quote / Callout",
      desc: "Blockquote or [!NOTE] callout",
      icon: "“",
      action: (_view, _schema, editor) => {
        editor.action(callCommand(wrapInBlockquoteCommand.key as any));
      },
    },
    {
      id: "table",
      title: "Table",
      desc: "GFM markdown table",
      icon: "▦",
      action: (_view, _schema, editor) => {
        editor.action(callCommand(insertTableCommand.key as any));
      },
    },
  ];

  const filteredOptions = slashMenu
    ? slashOptions.filter(
        (opt) =>
          opt.title.toLowerCase().includes(slashMenu.filter.toLowerCase()) ||
          opt.id.toLowerCase().includes(slashMenu.filter.toLowerCase())
      )
    : [];

  const executeSlashOption = useCallback(
    (option: SlashOption) => {
      if (!slashMenu || !editorRef.current) return;
      const editor = editorRef.current;
      editor.action((ctx) => {
        const view = ctx.get(editorViewCtx);
        const schema = ctx.get(schemaCtx);
        // Remove the slash and typed filter text
        const tr = view.state.tr.delete(slashMenu.from, slashMenu.to);
        view.dispatch(tr);
        setSlashMenu(null);
        option.action(view, schema, editor);
      });
    },
    [slashMenu]
  );

  const { get, loading } = useEditor((root) => {
    const editor = Editor.make()
      .config((ctx) => {
        ctx.set(rootCtx, root);
        ctx.set(defaultValueCtx, content);

        // Configure callouts: attach class and data-callout to blockquotes
        ctx.set(blockquoteAttr.key, (node) => {
          let calloutType = "";
          const firstChild = node.firstChild;
          if (firstChild && firstChild.textContent) {
            const match = firstChild.textContent.match(/^\[!(NOTE|TIP|IMPORTANT|WARNING|CAUTION)\]/i);
            if (match) {
              calloutType = match[1].toLowerCase();
            }
          }
          return {
            class: calloutType ? `callout callout-${calloutType}` : undefined,
            "data-callout": calloutType || undefined,
          };
        });

        // Listen for updates to persist markdown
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
      .use(prism as any)
      .use(math as any)
      .use(indent as any)
      .use(excalidrawPlugin[0])
      .use(excalidrawPlugin[1])
      .use(
        $view(excalidrawNode, () =>
          nodeViewFactory({
            component: () => <ExcalidrawNodeView mdFilePath={mdFilePath} />,
          })
        )
      );

    return editor;
  });

  // `get()` is undefined until the editor has loaded; `get` itself does not
  // change, so also run when loading finishes.
  useEffect(() => {
    const instance = get();
    if (instance) {
      editorRef.current = instance;
    }
  }, [get, loading]);

  // Handle selection updates for Tooltip and Slash Menu
  const handleEditorUpdate = useCallback(() => {
    const editor = editorRef.current;
    if (!editor) return;

    editor.action((ctx) => {
      const view = ctx.get(editorViewCtx);
      const { state } = view;
      const { selection } = state;
      const { from, to, empty } = selection;

      // 1. Check Tooltip (selection bubble menu)
      if (!empty && to - from > 1) {
        const text = state.doc.textBetween(from, to);
        if (text.trim().length > 0) {
          const rect = posToDOMRect(view, from, to);
          const containerRect = containerRef.current?.getBoundingClientRect();
          if (containerRect) {
            setTooltip({
              x: rect.left + rect.width / 2 - containerRect.left,
              y: rect.top - containerRect.top - 42,
              text,
            });
          }
        } else {
          setTooltip(null);
        }
      } else {
        setTooltip(null);
      }

      // 2. Check Slash Command Trigger
      if (empty) {
        const $pos = selection.$from;
        const lineText = $pos.parent.textBetween(0, $pos.parentOffset, undefined, "\uFFFC");
        const slashIdx = lineText.lastIndexOf("/");
        if (slashIdx !== -1 && (slashIdx === 0 || /\s/.test(lineText[slashIdx - 1]))) {
          const filter = lineText.slice(slashIdx + 1);
          const slashPos = $pos.start() + slashIdx;
          const rect = posToDOMRect(view, slashPos, $pos.pos);
          const containerRect = containerRef.current?.getBoundingClientRect();
          if (containerRect) {
            setSlashMenu({
              x: rect.left - containerRect.left,
              y: rect.bottom - containerRect.top + 6,
              from: slashPos,
              to: $pos.pos,
              filter,
            });
            setSlashIndex(0);
            return;
          }
        }
      }
      setSlashMenu(null);
    });
  }, []);

  // Keyboard navigation for slash menu
  const handleKeyDown = (e: React.KeyboardEvent) => {
    if (slashMenu && filteredOptions.length > 0) {
      if (e.key === "ArrowDown") {
        e.preventDefault();
        setSlashIndex((prev) => (prev + 1) % filteredOptions.length);
        return;
      }
      if (e.key === "ArrowUp") {
        e.preventDefault();
        setSlashIndex((prev) => (prev - 1 + filteredOptions.length) % filteredOptions.length);
        return;
      }
      if (e.key === "Enter") {
        e.preventDefault();
        const selected = filteredOptions[slashIndex];
        if (selected) executeSlashOption(selected);
        return;
      }
      if (e.key === "Escape") {
        e.preventDefault();
        setSlashMenu(null);
        return;
      }
    }
  };

  // Drag and drop for .excalidraw diagram files
  const handleDrop = (e: React.DragEvent) => {
    const data = e.dataTransfer.getData("text/plain");
    if (!data) return;

    if (data.endsWith(".excalidraw")) {
      e.preventDefault();
      e.stopPropagation();

      const mdDir = mdFilePath.substring(0, mdFilePath.lastIndexOf("/"));
      let relPath = data;
      if (data.startsWith(mdDir + "/")) {
        relPath = "." + data.substring(mdDir.length);
      }
      insertExcalidrawNode(relPath);
    }
  };

  const handleDragOver = (e: React.DragEvent) => {
    if (e.dataTransfer.types.includes("text/plain")) {
      e.preventDefault();
    }
  };

  // Format action helpers for tooltip bubble menu
  const formatText = (cmd: any, payload?: any) => {
    const editor = editorRef.current;
    if (!editor) return;
    editor.action(callCommand(cmd, payload));
    setTooltip(null);
  };

  return (
    <div
      ref={containerRef}
      className="relative h-full w-full"
      onKeyUp={handleEditorUpdate}
      onMouseUp={handleEditorUpdate}
      onKeyDown={handleKeyDown}
      onDrop={handleDrop}
      onDragOver={handleDragOver}
    >
      <Milkdown />

      {/* Floating Selection Bubble Menu (Tooltip) */}
      {tooltip && (
        <div
          className="absolute z-50 flex items-center gap-0.5 rounded-md border border-border-color bg-surface px-1 py-0.5 shadow-xl animate-in fade-in zoom-in-95 duration-100"
          style={{ left: `${Math.max(10, tooltip.x - 120)}px`, top: `${tooltip.y}px` }}
          onMouseDown={(e) => e.preventDefault()}
        >
          <button
            onClick={() => formatText(toggleStrongCommand.key as any)}
            className="rounded px-2 py-1 text-xs font-bold text-secondary hover:bg-hover hover:text-primary transition-colors"
            title="Bold"
          >
            B
          </button>
          <button
            onClick={() => formatText(toggleEmphasisCommand.key as any)}
            className="rounded px-2 py-1 text-xs italic text-secondary hover:bg-hover hover:text-primary transition-colors"
            title="Italic"
          >
            I
          </button>
          <button
            onClick={() => formatText(toggleStrikethroughCommand.key as any)}
            className="rounded px-2 py-1 text-xs line-through text-secondary hover:bg-hover hover:text-primary transition-colors"
            title="Strikethrough"
          >
            S
          </button>
          <button
            onClick={() => formatText(toggleInlineCodeCommand.key as any)}
            className="rounded px-2 py-1 text-xs font-mono text-secondary hover:bg-hover hover:text-primary transition-colors"
            title="Inline Code"
          >
            &lt;/&gt;
          </button>
          <button
            onClick={() => formatText(wrapInHeadingCommand.key as any, 2)}
            className="rounded px-2 py-1 text-xs text-secondary hover:bg-hover hover:text-primary transition-colors"
            title="Heading 2"
          >
            H2
          </button>
          <button
            onClick={() => formatText(wrapInBlockquoteCommand.key as any)}
            className="rounded px-2 py-1 text-xs text-secondary hover:bg-hover hover:text-primary transition-colors"
            title="Quote"
          >
            “
          </button>
        </div>
      )}

      {/* Slash Command Palette */}
      {slashMenu && filteredOptions.length > 0 && (
        <div
          className="absolute z-50 w-64 max-h-72 overflow-y-auto rounded-lg border border-border-color bg-surface p-1 shadow-2xl animate-in fade-in zoom-in-95 duration-100"
          style={{ left: `${Math.min(slashMenu.x, window.innerWidth - 300)}px`, top: `${slashMenu.y}px` }}
          onMouseDown={(e) => e.preventDefault()}
        >
          <div className="px-2 py-1 text-[10px] font-semibold uppercase tracking-wider text-muted">
            Insert Blocks
          </div>
          {filteredOptions.map((opt, i) => (
            <button
              key={opt.id}
              onClick={() => executeSlashOption(opt)}
              onMouseEnter={() => setSlashIndex(i)}
              className={`flex w-full items-center gap-2.5 rounded-md px-2 py-1.5 text-left text-xs transition-colors ${
                i === slashIndex ? "bg-hover text-primary" : "text-secondary hover:bg-hover hover:text-primary"
              }`}
            >
              <span className="flex h-6 w-6 shrink-0 items-center justify-center rounded bg-overlay text-xs font-mono font-bold text-accent">
                {opt.icon}
              </span>
              <div className="flex flex-col truncate">
                <span className="font-medium text-primary">{opt.title}</span>
                <span className="text-[10px] text-muted truncate">{opt.desc}</span>
              </div>
            </button>
          ))}
        </div>
      )}
    </div>
  );
}

export const WysiwygEditor = forwardRef<WysiwygEditorHandle, WysiwygEditorProps>(
  (props, ref) => {
    const handleRef = useRef<WysiwygEditorHandle | null>(null);

    useImperativeHandle(ref, () => ({
      insertDiagram: (name?: string) => handleRef.current?.insertDiagram(name) ?? Promise.resolve(),
      reloadContent: (newContent: string) => handleRef.current?.reloadContent(newContent),
      insertMarkdown: (markdown: string) => handleRef.current?.insertMarkdown(markdown) ?? false,
    }));

    return (
      <MilkdownProvider>
        <ProsemirrorAdapterProvider>
          <div className="milkdown-wrapper notebook-prose h-full w-full overflow-y-auto bg-base p-4">
            <WysiwygEditorInner
              {...props}
              onHandleReady={(h) => {
                handleRef.current = h;
              }}
            />
          </div>
        </ProsemirrorAdapterProvider>
      </MilkdownProvider>
    );
  }
);
