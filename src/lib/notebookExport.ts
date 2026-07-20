import { invoke } from "@tauri-apps/api/core";
import { exportToSvg, Excalidraw } from "@excalidraw/excalidraw";
import type { ComponentProps } from "react";

type OnChangeFn = NonNullable<ComponentProps<typeof Excalidraw>["onChange"]>;
type ExcalidrawElements = Parameters<OnChangeFn>[0];
type AppState = Parameters<OnChangeFn>[1];
type BinaryFiles = Parameters<OnChangeFn>[2];

/**
 * Regex that matches a fenced excalidraw block across multiple lines:
 *
 *   ```excalidraw ./path/to/file.excalidraw
 *   ```
 *
 * Capture groups:
 *   1 — the relative file path (the info string on the opening fence)
 */
const EXCALIDRAW_FENCE_RE =
  /^```excalidraw ([^\n]+)\n```$/gm;

function resolveRelativePath(mdFilePath: string, relPath: string): string {
  if (relPath.startsWith("/")) return relPath;
  const mdDir = mdFilePath.substring(0, mdFilePath.lastIndexOf("/"));
  const cleaned = relPath.replace(/^\.\//, "");
  return `${mdDir}/${cleaned}`;
}

function svgElementToString(svg: SVGSVGElement): string {
  return new XMLSerializer().serializeToString(svg);
}

/**
 * Export a notebook to a portable Markdown file.
 *
 * For each embedded ```excalidraw``` block:
 *   1. Load the sidecar .excalidraw JSON
 *   2. Export as SVG via Excalidraw's exportToSvg API
 *   3. Save the SVG as a sibling file (<original-stem>.svg)
 *   4. Replace the fence block with a standard Markdown image reference
 *
 * Finally opens a native save dialog and writes the resulting Markdown.
 */
export async function exportNotebook(
  mdFilePath: string,
  mdContent: string,
): Promise<void> {
  const matches: Array<{ full: string; relPath: string }> = [];
  let match: RegExpExecArray | null;
  EXCALIDRAW_FENCE_RE.lastIndex = 0;
  while ((match = EXCALIDRAW_FENCE_RE.exec(mdContent)) !== null) {
    matches.push({ full: match[0], relPath: match[1].trim() });
  }

  let exportedContent = mdContent;

  for (const { full, relPath } of matches) {
    const absPath = resolveRelativePath(mdFilePath, relPath);

    try {
      // Load excalidraw data
      const raw = await invoke<string>("read_file_text", { path: absPath });
      const data = JSON.parse(raw) as {
        elements: ExcalidrawElements;
        appState?: Partial<AppState>;
        files?: BinaryFiles;
      };

      // Export to SVG
      const svgEl = await exportToSvg({
        elements: data.elements,
        appState: {
          ...data.appState,
          exportWithDarkMode: false, // Export as light for document readability
        },
        files: data.files ?? null,
      });

      // Derive SVG output path (same location, .svg extension)
      const svgAbsPath = absPath.replace(/\.excalidraw$/, ".svg");
      const svgContent = svgElementToString(svgEl);
      await invoke("write_file_text", { path: svgAbsPath, content: svgContent });

      // Replace fence with Markdown image using the same relative base path
      const svgRelPath = relPath.replace(/\.excalidraw$/, ".svg");
      const replacement = `![Diagram](${svgRelPath})`;
      exportedContent = exportedContent.replace(full, replacement);
    } catch (e) {
      console.error(`[notebookExport] failed to export "${relPath}":`, e);
      // Leave the fence block as-is if export fails
    }
  }

  const mdFileName = mdFilePath.split("/").pop() ?? "export.md";
  const exportName = mdFileName.replace(/\.md$/, "-export.md");

  const savePath = await invoke<string | null>("pick_save_path", {
    title: "Export Notebook",
    defaultName: exportName,
  });

  if (!savePath) return; // User cancelled

  await invoke("write_file_text", { path: savePath, content: exportedContent });
}
