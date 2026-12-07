import { forwardRef, useEffect, useImperativeHandle, useRef, useState } from "react";

interface MarkdownSourceEditorProps {
  content: string;
  onChange: (value: string) => void;
}

export interface MarkdownSourceEditorHandle {
  /** Insert Markdown at the cursor as its own block (blank lines around it). */
  insertMarkdown: (markdown: string) => boolean;
}

/** `text` inserted between `before` and `after`, separated by blank lines. */
export function insertBlock(before: string, text: string, after: string): { value: string; caret: number } {
  const lead = before === "" || before.endsWith("\n\n") ? "" : before.endsWith("\n") ? "\n" : "\n\n";
  const trail = after === "" ? "\n" : after.startsWith("\n\n") ? "" : after.startsWith("\n") ? "\n" : "\n\n";
  const block = lead + text.trim() + trail;
  return { value: before + block + after, caret: before.length + block.length };
}

export const MarkdownSourceEditor = forwardRef<MarkdownSourceEditorHandle, MarkdownSourceEditorProps>(function MarkdownSourceEditor(
  { content, onChange },
  ref,
) {
  const textareaRef = useRef<HTMLTextAreaElement>(null);
  const [val, setVal] = useState(content);
  const valRef = useRef(val);
  valRef.current = val;

  useImperativeHandle(
    ref,
    () => ({
      insertMarkdown: (markdown) => {
        const ta = textareaRef.current;
        if (!ta) return false;
        const cur = valRef.current;
        const start = ta.selectionStart ?? cur.length;
        const end = ta.selectionEnd ?? start;
        const { value, caret } = insertBlock(cur.slice(0, start), markdown, cur.slice(end));
        setVal(value);
        onChange(value);
        requestAnimationFrame(() => {
          ta.focus();
          ta.selectionStart = ta.selectionEnd = caret;
        });
        return true;
      },
    }),
    [onChange],
  );

  useEffect(() => {
    setVal(content);
  }, [content]);

  const handleChange = (e: React.ChangeEvent<HTMLTextAreaElement>) => {
    const next = e.target.value;
    setVal(next);
    onChange(next);
  };

  const handleKeyDown = (e: React.KeyboardEvent<HTMLTextAreaElement>) => {
    // Enable Tab indentation inside textarea
    if (e.key === "Tab") {
      e.preventDefault();
      const textarea = textareaRef.current;
      if (!textarea) return;

      const start = textarea.selectionStart;
      const end = textarea.selectionEnd;
      const next = val.substring(0, start) + "  " + val.substring(end);
      setVal(next);
      onChange(next);

      requestAnimationFrame(() => {
        textarea.selectionStart = textarea.selectionEnd = start + 2;
      });
    }
  };

  const lines = val.split("\n");

  return (
    <div className="flex h-full w-full overflow-hidden bg-base font-mono text-sm">
      {/* Line Numbers */}
      <div className="select-none py-4 pl-3 pr-2 text-right text-muted bg-surface/50 border-r border-border-color min-w-[3.5rem]">
        {lines.map((_, i) => (
          <div key={i} className="leading-6 text-xs text-muted/60 font-mono">
            {i + 1}
          </div>
        ))}
      </div>

      {/* Raw Editor Textarea */}
      <div className="flex-1 h-full overflow-hidden relative">
        <textarea
          ref={textareaRef}
          value={val}
          onChange={handleChange}
          onKeyDown={handleKeyDown}
          spellCheck={false}
          className="w-full h-full resize-none p-4 bg-transparent text-primary outline-none leading-6 font-mono text-sm selection:bg-accent/30 overflow-y-auto"
          placeholder="Type raw markdown..."
        />
      </div>
    </div>
  );
});
