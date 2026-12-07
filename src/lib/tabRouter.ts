import {
  Actions,
  DockLocation,
  Model,
  Node,
  TabNode,
  TabSetNode,
} from "flexlayout-react";
import { useLayoutStore } from "../store/layoutStore";

export type PanelType = "media" | "notebook" | "any";

interface TabRoute {
  component: string;
  panelType: PanelType;
}

const EXTENSION_ROUTES: Record<string, TabRoute> = {
  ".mp4":        { component: "videoplayer", panelType: "media" },
  ".mp3":        { component: "audioplayer", panelType: "media" },
  ".wav":        { component: "audioplayer", panelType: "media" },
  ".m4a":        { component: "audioplayer", panelType: "media" },
  ".flac":       { component: "audioplayer", panelType: "media" },
  ".ogg":        { component: "audioplayer", panelType: "media" },
  ".pdf":        { component: "pdfviewer",   panelType: "media" },
  ".md":         { component: "notebook",    panelType: "notebook" },
  ".excalidraw": { component: "excalidraw",  panelType: "notebook" },
};

export const COMPONENT_PANEL_AFFINITY: Record<string, PanelType> = {
  videoplayer: "media",
  audioplayer: "media",
  pdfviewer:   "media",
  notebook:    "notebook",
  excalidraw:  "notebook",
  blank:       "any",
  sidebar:     "any",
  assistant:   "any",
  activity:    "any",
};

function getExtension(filePath: string): string {
  const dot = filePath.lastIndexOf(".");
  if (dot < 0) return "";
  return filePath.slice(dot).toLowerCase();
}

function getFileName(filePath: string): string {
  return filePath.split("/").pop() ?? filePath;
}

function findTabByFilePath(model: Model, filePath: string): TabNode | null {
  let found: TabNode | null = null;
  model.visitNodes((node) => {
    if (found) return;
    if (node.getType() === "tab") {
      const tab = node as TabNode;
      if (tab.getConfig()?.filePath === filePath) {
        found = tab;
      }
    }
  });
  return found;
}

function findTabsetByPanelType(model: Model, panelType: PanelType): TabSetNode | null {
  let found: TabSetNode | null = null;
  model.visitNodes((node) => {
    if (found) return;
    if (node.getType() === "tabset") {
      const ts = node as TabSetNode;
      if (ts.getConfig()?.panelType === panelType) {
        found = ts;
      }
    }
  });
  return found;
}

/** True when `routeFile` can open this path (known extension). */
export function canRoute(filePath: string): boolean {
  return getExtension(filePath) in EXTENSION_ROUTES;
}

// Entry point: routes a file path to the correct tab in the correct panel.
export function routeFile(filePath: string): void {
  const model = useLayoutStore.getState().model;
  if (!model) return;

  const ext = getExtension(filePath);
  const route = EXTENSION_ROUTES[ext];
  if (!route) return;

  // Deduplication — activate existing tab if already open
  const existing = findTabByFilePath(model, filePath);
  if (existing) {
    model.doAction(Actions.selectTab(existing.getId()));
    return;
  }

  // Find target tabset by panelType; fall back to active tabset
  const targetTabset =
    findTabsetByPanelType(model, route.panelType) ??
    (model.getActiveTabset() as TabSetNode | null);
  if (!targetTabset) return;

  model.doAction(
    Actions.addNode(
      {
        type: "tab",
        name: getFileName(filePath),
        component: route.component,
        config: { filePath },
      },
      targetTabset.getId(),
      DockLocation.CENTER,
      -1,
    ),
  );
}

// Returns true when a CENTER drop would place a tab into a conflicting panel.
// Non-CENTER drops (splits) are always allowed.
export function isAffinityViolation(
  tab: TabNode,
  dropTarget: Node,
  location: DockLocation,
  _model: Model,
): boolean {
  if (location !== DockLocation.CENTER) return false;

  const component = tab.getComponent() ?? "blank";
  const tabAffinity = COMPONENT_PANEL_AFFINITY[component] ?? "any";
  if (tabAffinity === "any") return false;

  // Resolve the destination tabset: dropTarget may be a tabset or a tab inside one
  let destTabset: TabSetNode | null = null;
  if (dropTarget.getType() === "tabset") {
    destTabset = dropTarget as TabSetNode;
  } else if (dropTarget.getType() === "tab") {
    const parent = (dropTarget as TabNode).getParent();
    if (parent && parent.getType() === "tabset") {
      destTabset = parent as TabSetNode;
    }
  }

  if (!destTabset) return false;

  const destPanelType: PanelType | undefined = destTabset.getConfig()?.panelType;
  if (!destPanelType || destPanelType === "any") return false;

  return tabAffinity !== destPanelType;
}

// After a split drop, newly created tabsets have no panelType.
// Infer it from their first non-blank child and apply via updateNodeAttributes.
export function healTabsetPanelTypes(model: Model): void {
  const toHeal: Array<{ id: string; panelType: PanelType }> = [];

  model.visitNodes((node) => {
    if (node.getType() !== "tabset") return;
    const ts = node as TabSetNode;
    if (ts.getConfig()?.panelType) return;

    for (const child of ts.getChildren()) {
      if (child.getType() === "tab") {
        const component = (child as TabNode).getComponent() ?? "blank";
        const affinity = COMPONENT_PANEL_AFFINITY[component];
        if (affinity && affinity !== "any") {
          toHeal.push({ id: ts.getId(), panelType: affinity });
          break;
        }
      }
    }
  });

  for (const { id, panelType } of toHeal) {
    model.doAction(
      Actions.updateNodeAttributes(id, { config: { panelType } }),
    );
  }
}

/**
 * Synchronizes tabs when a file or directory is renamed.
 * If a directory was renamed, all descendant file tabs are updated.
 */
export function handleFileRenamed(oldPath: string, newPath: string): void {
  const layoutStore = useLayoutStore.getState();
  const model = layoutStore.model;
  if (!model) return;

  let changed = false;
  model.visitNodes((node) => {
    if (node.getType() === "tab") {
      const tab = node as TabNode;
      const currentFilePath: string | undefined = tab.getConfig()?.filePath;
      if (!currentFilePath) return;

      if (currentFilePath === oldPath) {
        const newName = getFileName(newPath);
        model.doAction(
          Actions.updateNodeAttributes(tab.getId(), {
            name: newName,
            config: { ...tab.getConfig(), filePath: newPath },
          }),
        );
        changed = true;
      } else if (currentFilePath.startsWith(oldPath + "/")) {
        const updatedPath = newPath + currentFilePath.slice(oldPath.length);
        const newName = getFileName(updatedPath);
        model.doAction(
          Actions.updateNodeAttributes(tab.getId(), {
            name: newName,
            config: { ...tab.getConfig(), filePath: updatedPath },
          }),
        );
        changed = true;
      }
    }
  });

  if (changed) {
    layoutStore.persistLayout();
  }
}

/**
 * Synchronizes tabs when a file or directory is deleted.
 * Closes any tab associated with the path or its descendants.
 */
export function handleFileDeleted(deletedPath: string): void {
  const layoutStore = useLayoutStore.getState();
  const model = layoutStore.model;
  if (!model) return;

  const tabsToDelete: string[] = [];
  model.visitNodes((node) => {
    if (node.getType() === "tab") {
      const tab = node as TabNode;
      const currentFilePath: string | undefined = tab.getConfig()?.filePath;
      if (!currentFilePath) return;

      if (
        currentFilePath === deletedPath ||
        currentFilePath.startsWith(deletedPath + "/")
      ) {
        tabsToDelete.push(tab.getId());
      }
    }
  });

  if (tabsToDelete.length > 0) {
    for (const tabId of tabsToDelete) {
      model.doAction(Actions.deleteTab(tabId));
    }
    layoutStore.persistLayout();
  }
}

