import { Actions, DockLocation, type TabNode } from "flexlayout-react";
import { useLayoutStore } from "../store/layoutStore";
import { useLlmProviderStore } from "../store/llmProviderStore";
import { useFileSystemStore } from "../store/fileSystemStore";
import { useFloatingPanelStore } from "../store/floatingPanelStore";
import { noteTarget } from "../store/noteEditorStore";
import { newConversationId, useAssistantStore } from "../store/assistantStore";
import { openFileTabs } from "./openTabs";
import { resolveCourse } from "./course";
import type { ChatScope } from "./chats";

/** Open a new assistant tab in the active tabset; returns its conversation id. */
export function openAssistantTab(): string | null {
  const { model, persistLayout } = useLayoutStore.getState();
  if (!model) return null;
  const tabset = model.getActiveTabset() ?? model.getFirstTabSet();
  if (!tabset) return null;
  const conversationId = newConversationId();
  model.doAction(
    Actions.addNode(
      { type: "tab", name: "Assistant", component: "assistant", config: { conversationId } },
      tabset.getId(),
      DockLocation.CENTER,
      -1,
    ),
  );
  persistLayout();
  return conversationId;
}

/** Merge `patch` into a tab's config (and set its name) and persist it, docked or popped out. */
export function patchTabConfig(node: Pick<TabNode, "getId" | "getConfig">, patch: Record<string, unknown>, name?: string): void {
  const config = { ...((node.getConfig() as Record<string, unknown> | undefined) ?? {}), ...patch };
  const { model, persistLayout } = useLayoutStore.getState();
  if (model?.getNodeById(node.getId())) {
    model.doAction(Actions.updateNodeAttributes(node.getId(), name ? { config, name } : { config }));
    persistLayout();
    return;
  }
  const floating = useFloatingPanelStore.getState();
  if (floating.floatingPanels.some((p) => p.id === node.getId()))
    floating.updatePanel(node.getId(), name ? { config, title: name } : { config });
}

/** Tab name for a chat title. */
export function chatTabName(title: string | null): string {
  if (!title) return "Assistant";
  return title.length > 28 ? `${title.slice(0, 27)}…` : title;
}

/** The file the user is working in: the active tab's file, the last focused note, or any visible file. */
function activeFilePath(): string | null {
  const model = useLayoutStore.getState().model;
  const selected = model?.getActiveTabset()?.getSelectedNode() as TabNode | undefined;
  const fp = (selected?.getConfig?.() as { filePath?: unknown } | undefined)?.filePath;
  if (typeof fp === "string" && fp) return fp;
  const note = noteTarget();
  if (note) return note.path;
  return openFileTabs(model ?? null).find((t) => t.visible)?.filePath ?? null;
}

/** Where a new chat is saved: the course of `hintPath` or of the active file, else global (no workspace). */
export async function defaultChatScope(hintPath?: string | null): Promise<ChatScope> {
  const root = useFileSystemStore.getState().rootPath;
  if (!root) return { kind: "global" };
  for (const p of [hintPath, activeFilePath(), root]) {
    if (!p) continue;
    try {
      return { kind: "course", path: await resolveCourse(p) };
    } catch {
      // outside the workspace or gone: try the next candidate
    }
  }
  return { kind: "global" };
}

/** Summarize a transcript in a new assistant tab (L5), saved with the media file's course. */
export async function summarizeInNewChat(mediaPath: string): Promise<void> {
  const providers = useLlmProviderStore.getState();
  if (!providers.loaded) await providers.load().catch(() => {});
  const scope = await defaultChatScope(mediaPath);
  const key = openAssistantTab();
  if (!key) return;
  const s = useAssistantStore.getState();
  s.ensure(key);
  s.setScope(key, scope);
  s.summarize(key, mediaPath);
}
