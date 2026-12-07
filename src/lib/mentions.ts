import { rankFiles, type RankedFile } from "./fuzzy";
import type { ContextRef } from "./llm";
import type { FileIndexEntry } from "../store/fileIndexStore";

/**
 * `@`-mention attach in the assistant composer (roadmap L9). Candidates come
 * from the M2 workspace index, which Rust already filters (deny-list,
 * dot-folders, symlinks); Rust checks each attached path again on every send.
 */

export interface ActiveMention {
  /** Index of the `@` in the text. */
  start: number;
  /** Text typed after the `@`, up to the caret. */
  query: string;
}

const MAX_QUERY = 120;

/**
 * The mention being typed at `caret`: an `@` at the start of the text or
 * after whitespace, followed by non-space characters up to the caret.
 */
export function activeMention(text: string, caret: number): ActiveMention | null {
  const before = text.slice(0, caret);
  const m = /(?:^|\s)@([^\s@]*)$/.exec(before);
  if (!m || m[1].length > MAX_QUERY) return null;
  return { start: caret - m[1].length - 1, query: m[1] };
}

const MEDIA_EXT = new Set(["mp4", "mp3", "wav", "m4a", "flac", "ogg"]);
/** Files that are not text and have no transcript: never useful as context. */
const BINARY_EXT = new Set([
  "pdf", "png", "jpg", "jpeg", "gif", "webp", "heic", "bmp", "ico", "tiff",
  "zip", "gz", "tar", "7z", "rar", "dmg", "exe", "dll", "so", "dylib", "bin",
  "doc", "docx", "xls", "xlsx", "ppt", "pptx", "key", "pages", "numbers",
  "mov", "mkv", "avi", "webm", "aac", "wma", "ttf", "otf", "woff", "woff2", "sqlite", "db",
]);

function ext(name: string): string {
  const i = name.lastIndexOf(".");
  return i > 0 ? name.slice(i + 1).toLowerCase() : "";
}

export const isMediaName = (name: string) => MEDIA_EXT.has(ext(name));

/** Files a mention can attach: text files as notes, media as their transcript. */
export function isMentionable(e: FileIndexEntry): boolean {
  return e.kind === "file" && !BINARY_EXT.has(ext(e.name));
}

export function rankMentions(query: string, entries: readonly FileIndexEntry[], limit = 8): RankedFile<FileIndexEntry>[] {
  return rankFiles(query, entries.filter(isMentionable), limit);
}

/** Absolute path of an index entry (`root` as Rust reported it). */
export function joinRoot(root: string, rel: string): string {
  const sep = root.includes("\\") && !root.includes("/") ? "\\" : "/";
  return root.replace(/[\\/]+$/, "") + sep + (sep === "/" ? rel : rel.replace(/\//g, "\\"));
}

export function mentionRef(root: string, e: FileIndexEntry): ContextRef {
  const path = joinRoot(root, e.rel_path);
  return isMediaName(e.name) ? { kind: "transcript", mediaPath: path } : { kind: "file", path };
}

/**
 * Replace the mention with `@name ` (kept so the message still says what it
 * refers to). Returns the new text and caret.
 */
export function completeMention(text: string, m: ActiveMention, name: string): { text: string; caret: number } {
  const end = m.start + 1 + m.query.length;
  const insert = `@${name} `;
  const rest = text.slice(end).replace(/^ /, "");
  return { text: text.slice(0, m.start) + insert + rest, caret: m.start + insert.length };
}
