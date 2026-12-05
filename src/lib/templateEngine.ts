import { invoke } from "@tauri-apps/api/core";
import { join } from "@tauri-apps/api/path";
import { handleFileRenamed, handleFileDeleted } from "./tabRouter";

export interface TemplateEntry {
  name: string;
  path: string;
  isDir: boolean;
}

/**
 * Lists all templates available in the `.templates` directory of the open workspace.
 * The workspace root is owned by Rust; no root is passed from the frontend.
 */
export async function getTemplates(): Promise<TemplateEntry[]> {
  try {
    const entries = await invoke<TemplateEntry[]>("get_templates");
    return entries;
  } catch (err) {
    console.error("[TemplateEngine] Failed to get templates:", err);
    return [];
  }
}

/**
 * Seeds starter templates into the workspace's `.templates` directory if not present.
 */
export async function seedDefaultTemplates(): Promise<string[]> {
  try {
    const created = await invoke<string[]>("seed_default_templates");
    return created;
  } catch (err) {
    console.error("[TemplateEngine] Failed to seed default templates:", err);
    return [];
  }
}

/**
 * Formats current date as YYYY-MM-DD.
 */
function getLocalDateString(): string {
  const now = new Date();
  const year = now.getFullYear();
  const month = String(now.getMonth() + 1).padStart(2, "0");
  const day = String(now.getDate()).padStart(2, "0");
  return `${year}-${month}-${day}`;
}

/**
 * Creates a new file or directory from a template at targetDir.
 */
export async function createFromTemplate(
  templatePath: string,
  targetDir: string,
  providedName: string,
  isDir: boolean,
): Promise<string> {
  const dateStr = getLocalDateString();
  const createdPath = await invoke<string>("apply_template", {
    templatePath,
    targetDir,
    providedName: providedName.trim(),
    dateStr,
    isDir,
  });
  return createdPath;
}

/**
 * Helper to create an empty folder.
 */
export async function createEmptyFolder(targetDir: string, name: string): Promise<string> {
  const trimmed = name.trim();
  const folderPath = await join(targetDir, trimmed);
  await invoke("create_folder", { path: folderPath });
  return folderPath;
}

/**
 * Helper to create an empty file.
 * If no extension is specified, `.md` is automatically appended to protect against filtering.
 */
export async function createEmptyFile(targetDir: string, name: string): Promise<string> {
  let fileName = name.trim();
  if (!fileName.includes(".")) {
    fileName = `${fileName}.md`;
  }
  const filePath = await join(targetDir, fileName);
  await invoke("create_file", { path: filePath, content: "" });
  return filePath;
}

/**
 * Renames a file or folder and synchronizes open tabs.
 */
export async function renamePath(oldPath: string, newPath: string): Promise<void> {
  await invoke("rename_path", { oldPath, newPath });
  handleFileRenamed(oldPath, newPath);
}

/**
 * Deletes a file or directory and closes any associated open tabs.
 */
export async function deletePath(path: string): Promise<void> {
  await invoke("delete_file_or_folder", { path });
  handleFileDeleted(path);
}

/**
 * Duplicates a file or directory on disk.
 */
export async function duplicatePath(srcPath: string): Promise<string> {
  const newPath = await invoke<string>("duplicate_path", { srcPath });
  return newPath;
}

/**
 * Reveals the target file or directory in native OS file explorer.
 */
export async function revealInFinder(path: string): Promise<void> {
  await invoke("reveal_in_finder", { path });
}
