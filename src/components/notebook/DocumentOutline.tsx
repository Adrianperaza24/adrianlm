import { useMemo } from "react";

interface OutlineItem {
  id: string;
  text: string;
  level: number;
  line: number;
}

interface DocumentOutlineProps {
  content: string;
  onSelectHeading?: (text: string) => void;
  onClose: () => void;
}

export function DocumentOutline({ content, onSelectHeading, onClose }: DocumentOutlineProps) {
  const headings = useMemo<OutlineItem[]>(() => {
    const lines = content.split("\n");
    const items: OutlineItem[] = [];

    lines.forEach((line, index) => {
      const match = line.match(/^(#{1,4})\s+(.+)$/);
      if (match) {
        items.push({
          id: `heading-${index}`,
          level: match[1].length,
          text: match[2].trim(),
          line: index,
        });
      }
    });

    return items;
  }, [content]);

  return (
    <div className="absolute top-12 right-6 z-40 w-64 max-h-[70vh] flex flex-col rounded-lg border border-border-color bg-surface shadow-2xl overflow-hidden animate-in fade-in zoom-in-95 duration-100">
      <div className="flex items-center justify-between border-b border-border-color px-3 py-2 bg-overlay/50">
        <span className="text-xs font-semibold uppercase tracking-wider text-secondary">
          Table of Contents
        </span>
        <button
          onClick={onClose}
          className="text-xs text-muted hover:text-primary rounded px-1.5 py-0.5 hover:bg-hover"
        >
          ✕
        </button>
      </div>

      <div className="flex-1 overflow-y-auto p-2 space-y-0.5">
        {headings.length === 0 ? (
          <div className="p-3 text-xs text-muted text-center">No headings found</div>
        ) : (
          headings.map((item) => (
            <button
              key={item.id}
              onClick={() => onSelectHeading?.(item.text)}
              className="w-full text-left py-1.5 px-2 rounded text-xs text-secondary hover:text-primary hover:bg-hover truncate transition-colors flex items-center gap-1.5"
              style={{ paddingLeft: `${(item.level - 1) * 12 + 8}px` }}
              title={item.text}
            >
              <span className="text-[10px] text-muted font-mono shrink-0">H{item.level}</span>
              <span className="truncate">{item.text}</span>
            </button>
          ))
        )}
      </div>
    </div>
  );
}
