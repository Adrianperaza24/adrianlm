import { TabNode } from "flexlayout-react";

interface Props {
  node: TabNode;
}

export function AudioPlayerTab({ node }: Props) {
  const filePath: string = node.getConfig()?.filePath ?? "";
  const fileName = filePath.split("/").pop() ?? filePath;

  return (
    <div className="flex h-full w-full flex-col items-center justify-center gap-2 select-none">
      <svg width="40" height="40" viewBox="0 0 40 40" fill="none" stroke="currentColor" strokeWidth="1.5" className="text-muted">
        <path d="M8 27V13l20-4v14" />
        <circle cx="12" cy="27" r="4" />
        <circle cx="32" cy="23" r="4" />
      </svg>
      <span className="text-sm text-secondary">{fileName}</span>
      <span className="text-xs text-muted">Audio Player — Phase 3.2</span>
    </div>
  );
}
