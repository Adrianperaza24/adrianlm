import { invoke } from "@tauri-apps/api/core";

/**
 * Creates a new blank .excalidraw diagram asset co-located with the markdown file.
 * Returns the relative path from the markdown directory, e.g.:
 *   "./assets/<md-stem>/diagram-1725950000.excalidraw"
 */
export async function createExcalidrawDiagram(
  mdFilePath: string,
  diagramName?: string
): Promise<string> {
  const name = diagramName?.trim() || `diagram-${Date.now()}`;
  const relPath = await invoke<string>("create_excalidraw_asset", {
    mdPath: mdFilePath,
    name,
  });
  return relPath;
}
