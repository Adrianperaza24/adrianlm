import { useEffect, useRef, useState } from "react";

interface MarkdownSourceEditorProps {
  content: string;
  onChange: (value: string) => void;
}

export function MarkdownSourceEditor({ content, onChange }: MarkdownSourceEditorProps) {
  const textareaRef = useRef<HTMLTextAreaElement>(null);
  const [val, setVal] = useState(content);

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
}
