import { readDir, readTextFile, writeTextFile, mkdir, exists, readFile, writeFile } from "@tauri-apps/plugin-fs";
import { join, extname } from "@tauri-apps/api/path";

export interface TemplateEntry {
  name: string;
  path: string;
  isDir: boolean;
}

/**
 * Lists all templates available in the `.templates` directory at the root workspace.
 */
export async function getTemplates(rootPath: string): Promise<TemplateEntry[]> {
  const templatesDir = await join(rootPath, ".templates");
  const dirExists = await exists(templatesDir);
  if (!dirExists) {
    return [];
  }
  
  const entries = await readDir(templatesDir);
  const result: TemplateEntry[] = [];
  for (const e of entries) {
    // skip hidden files (like .DS_Store)
    if (e.name.startsWith(".")) continue;
    result.push({
      name: e.name,
      path: await join(templatesDir, e.name),
      isDir: e.isDirectory,
    });
  }
  return result;
}

/**
 * Creates a new file or directory template at targetDir.
 */
export async function createFromTemplate(
  templatePath: string,
  targetDir: string,
  providedName: string,
  isDir: boolean
): Promise<void> {
  if (isDir) {
    const newDirPath = await join(targetDir, providedName);
    await copyTemplateRecursive(templatePath, newDirPath, providedName);
  } else {
    let finalName = providedName;
    try {
      const baseExt = await extname(templatePath);
      if (baseExt && !finalName.endsWith(`.${baseExt}`)) {
        finalName = `${finalName}.${baseExt}`;
      }
    } catch {
      // extname throws if no extension
    }
    const newFilePath = await join(targetDir, finalName);
    await copyAndProcessFile(templatePath, newFilePath, providedName);
  }
}

/**
 * Recursively copies a directory, processing text files to replace {{TITLE}}
 */
async function copyTemplateRecursive(srcDir: string, destDir: string, providedName: string) {
  const destExists = await exists(destDir);
  if (!destExists) {
    await mkdir(destDir, { recursive: true });
  }

  const entries = await readDir(srcDir);
  for (const entry of entries) {
    // Skip hidden files like .DS_Store
    if (entry.name.startsWith(".")) continue;

    const srcPath = await join(srcDir, entry.name);
    // Replace {{TITLE}} in filename if present
    const newName = entry.name.replace(/\{\{TITLE\}\}/g, providedName);
    const destPath = await join(destDir, newName);

    if (entry.isDirectory) {
      await copyTemplateRecursive(srcPath, destPath, providedName);
    } else {
      await copyAndProcessFile(srcPath, destPath, providedName);
    }
  }
}

const TEXT_EXTENSIONS = [
  'md', 'txt', 'json', 'ts', 'tsx', 'js', 'jsx', 'csv', 'html', 'css', 'excalidraw'
];

/**
 * Copies a file. If it's a known text format, it performs string replacement.
 */
async function copyAndProcessFile(srcPath: string, destPath: string, providedName: string) {
  let ext = "";
  try {
    ext = await extname(srcPath);
  } catch {}
  
  if (ext && TEXT_EXTENSIONS.includes(ext.toLowerCase())) {
    try {
      const content = await readTextFile(srcPath);
      const newContent = content.replace(/\{\{TITLE\}\}/g, providedName);
      await writeTextFile(destPath, newContent);
      return;
    } catch (e) {
      console.warn(`[TemplateEngine] Failed to process as text file: ${srcPath}. Falling back to binary copy.`, e);
    }
  }

  // Binary copy fallback
  const binaryData = await readFile(srcPath);
  await writeFile(destPath, binaryData);
}

/**
 * Helper to create an empty folder
 */
export async function createEmptyFolder(targetDir: string, name: string): Promise<void> {
  const path = await join(targetDir, name);
  await mkdir(path, { recursive: true });
}

/**
 * Helper to create an empty file
 */
export async function createEmptyFile(targetDir: string, name: string): Promise<void> {
  const path = await join(targetDir, name);
  await writeTextFile(path, "");
}
