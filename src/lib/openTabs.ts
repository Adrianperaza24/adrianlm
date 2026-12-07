import type { Model, TabNode } from "flexlayout-react";

/** A tab showing a workspace file. */
export interface OpenFileTab {
  component: string;
  filePath: string;
  name: string;
  /** Selected in its tabset (on screen). */
  visible: boolean;
}

const NOTE_COMPONENTS = new Set(["notebook"]);
const MEDIA_COMPONENTS = new Set(["videoplayer", "audioplayer"]);

/** Selected in its tabset or border (FlexLayout's isVisible() needs a render). */
function isSelected(tab: TabNode): boolean {
  const parent = tab.getParent() as { getSelectedNode?: () => unknown } | undefined;
  return parent?.getSelectedNode?.() === tab;
}

/** File tabs in the layout, visible ones first, one entry per file. */
export function openFileTabs(model: Model | null): OpenFileTab[] {
  if (!model) return [];
  const seen = new Map<string, OpenFileTab>();
  model.visitNodes((node) => {
    if (node.getType() !== "tab") return;
    const tab = node as TabNode;
    const filePath = (tab.getConfig() as { filePath?: unknown } | undefined)?.filePath;
    if (typeof filePath !== "string" || !filePath) return;
    const entry: OpenFileTab = {
      component: tab.getComponent() ?? "",
      filePath,
      name: filePath.split("/").pop() ?? filePath,
      visible: isSelected(tab),
    };
    const prev = seen.get(filePath);
    if (!prev || (!prev.visible && entry.visible)) seen.set(filePath, entry);
  });
  return [...seen.values()].sort((a, b) => Number(b.visible) - Number(a.visible));
}

export const isNoteTab = (t: OpenFileTab) => NOTE_COMPONENTS.has(t.component);
export const isMediaTab = (t: OpenFileTab) => MEDIA_COMPONENTS.has(t.component);
