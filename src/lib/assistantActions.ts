import { Actions, DockLocation } from "flexlayout-react";
import { useLayoutStore } from "../store/layoutStore";
import { useLlmProviderStore } from "../store/llmProviderStore";
import { newConversationId, useAssistantStore } from "../store/assistantStore";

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

/** Summarize a transcript in a new assistant tab (L5). */
export async function summarizeInNewChat(mediaPath: string): Promise<void> {
  const providers = useLlmProviderStore.getState();
  if (!providers.loaded) await providers.load().catch(() => {});
  const key = openAssistantTab();
  if (!key) return;
  const s = useAssistantStore.getState();
  s.ensure(key);
  s.summarize(key, mediaPath);
}
