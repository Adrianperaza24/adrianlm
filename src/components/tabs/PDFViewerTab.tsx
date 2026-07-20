import { TabNode } from "flexlayout-react";

interface Props {
  node: TabNode;
}

export function PDFViewerTab({ node }: Props) {
  const filePath: string = node.getConfig()?.filePath ?? "";
  const fileName = filePath.split("/").pop() ?? filePath;

  return (
    <div className="flex h-full w-full flex-col items-center justify-center gap-2 select-none">
      <svg width="40" height="40" viewBox="0 0 40 40" fill="none" stroke="currentColor" strokeWidth="1.5" className="text-muted">
        <path d="M10 4h14l8 8v24H10z" />
        <path d="M24 4v8h8" />
        <path d="M15 22h10M15 27h8" />
      </svg>
      <span className="text-sm text-secondary">{fileName}</span>
      <span className="text-xs text-muted">PDF Viewer — Post-MVP</span>
    </div>
  );
}
