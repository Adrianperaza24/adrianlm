import { invoke } from "@tauri-apps/api/core";
import { create } from "zustand";
import { canRoute, routeFile } from "./tabRouter";
import { useTranscriptionStore } from "../store/transcriptionStore";
import { useFileSystemStore } from "../store/fileSystemStore";
import { usePdfNavStore } from "./pdf";

/**
 * Clickable references in assistant replies (roadmap L8):
 * `adrianlm://open?path=<workspace-relative path>#<anchor>`, anchor = a
 * heading slug for notes, `t=<seconds>` for media or `page=<n>` for PDFs (R7). Rust checks every cited
 * path (`llm_check_refs`: inside the workspace, not on the deny-list, an
 * existing file) before the link becomes clickable; others render as text.
 */

export const REF_PREFIX = "adrianlm://open?";

export type RefAnchor =
  | { kind: "heading"; slug: string }
  | { kind: "time"; seconds: number }
  | { kind: "page"; page: number }
  | null;

export interface ParsedRef {
  path: string;
  anchor: RefAnchor;
}

/** Heading text → anchor slug: lowercase, punctuation removed, spaces → hyphens. */
export function slugify(text: string): string {
  return text
    .trim()
    .toLowerCase()
    .replace(/[^\p{L}\p{N}\s-]/gu, "")
    .replace(/\s+/g, "-")
    .replace(/-+/g, "-")
    .replace(/^-|-$/g, "");
}

/** "750", "12:30" or "1:02:03" → seconds; null if not a time. */
export function parseTime(t: string): number | null {
  if (/^\d+(\.\d+)?$/.test(t)) return Number(t);
  const m = /^(?:(\d+):)?(\d{1,2}):(\d{2})$/.exec(t);
  if (!m) return null;
  return Number(m[1] ?? 0) * 3600 + Number(m[2]) * 60 + Number(m[3]);
}

function safeDecode(s: string): string {
  try {
    return decodeURIComponent(s);
  } catch {
    return s;
  }
}

export function parseRef(href: string | undefined | null): ParsedRef | null {
  if (!href || !href.startsWith(REF_PREFIX)) return null;
  const rest = href.slice(REF_PREFIX.length);
  const hash = rest.indexOf("#");
  const query = hash < 0 ? rest : rest.slice(0, hash);
  const frag = hash < 0 ? "" : safeDecode(rest.slice(hash + 1));
  let path: string | null = null;
  for (const pair of query.split("&")) {
    const eq = pair.indexOf("=");
    if (eq > 0 && pair.slice(0, eq) === "path") path = safeDecode(pair.slice(eq + 1).replace(/\+/g, " "));
  }
  if (!path) return null;
  let anchor: RefAnchor = null;
  if (frag.startsWith("t=")) {
    const seconds = parseTime(frag.slice(2));
    if (seconds !== null) anchor = { kind: "time", seconds };
  } else if (/^page=\d{1,6}$/.test(frag)) {
    const page = Number(frag.slice(5));
    if (page >= 1) anchor = { kind: "page", page };
  } else if (frag) {
    const slug = slugify(frag);
    if (slug) anchor = { kind: "heading", slug };
  }
  return { path, anchor };
}

/** Encode a path for a reference link (each segment, `/` kept). */
export function encodeRefPath(path: string): string {
  return path.split("/").map(encodeURIComponent).join("/");
}

export function refHref(path: string, anchor: RefAnchor): string {
  const frag = !anchor
    ? ""
    : anchor.kind === "time"
      ? `#t=${Math.floor(anchor.seconds)}`
      : anchor.kind === "page"
        ? `#page=${anchor.page}`
        : `#${anchor.slug}`;
  return `${REF_PREFIX}path=${encodeRefPath(path)}${frag}`;
}

/**
 * Turn `[12:30]` / `[1:02:03]` timestamps (not already links, not in code)
 * into references to `mediaPath`. Used for transcript summaries.
 */
export function linkTimestamps(markdown: string, mediaPath: string | ((seconds: number) => string | null)): string {
  const mediaFor = typeof mediaPath === "string" ? () => mediaPath : mediaPath;
  const parts = markdown.split(/(```[\s\S]*?```|`[^`\n]*`)/g);
  return parts
    .map((part, i) =>
      i % 2 === 1
        ? part
        : part.replace(/(?<!\\)\[((?:\d+:)?\d{1,2}:\d{2})\](?!\()/g, (whole, ts: string) => {
            const seconds = parseTime(ts);
            const media = seconds === null ? null : mediaFor(seconds);
            return seconds === null || !media ? whole : `[${ts}](${refHref(media, { kind: "time", seconds })})`;
          }),
    )
    .join("");
}

/** Link text for a reference URL: the time, the heading slug, the page or the file name. */
function refLabel(url: string): string {
  const r = parseRef(url);
  if (!r) return url;
  if (r.anchor?.kind === "time") {
    const s = Math.floor(r.anchor.seconds);
    const h = Math.floor(s / 3600);
    const mm = String(Math.floor((s % 3600) / 60)).padStart(2, "0");
    return `${h ? `${h}:` : ""}${mm}:${String(s % 60).padStart(2, "0")}`;
  }
  if (r.anchor?.kind === "heading") return r.anchor.slug;
  if (r.anchor?.kind === "page") return `p. ${r.anchor.page}`;
  return r.path.split("/").pop() ?? r.path;
}

const REF_URL = String.raw`adrianlm://open\?[^\s<>()\[\]]+`;

/**
 * Reference URLs a model wrote without Markdown link syntax — `[adrianlm://…]`,
 * `[label (adrianlm://…)]` or a bare `adrianlm://…` — become links (not in
 * code; real links and `<…>` autolinks are left alone). Small models often
 * do this.
 */
export function linkBareRefs(markdown: string): string {
  const parts = markdown.split(/(```[\s\S]*?```|`[^`\n]*`)/g);
  return parts
    .map((part, i) =>
      i % 2 === 1
        ? part
        : part
            .replace(
              new RegExp(String.raw`(?<!\])\[([^\[\]\n]{1,300}?)\s*\((${REF_URL})\)\](?!\()`, "g"),
              (_w, label: string, url: string) => `[${label.trim()}](${url})`,
            )
            .replace(new RegExp(String.raw`(?<!\]\()\[(${REF_URL})\](?!\()`, "g"), (_w, url: string) => `[${refLabel(url)}](${url})`)
            .replace(new RegExp(String.raw`(?<![(<\[\w])(${REF_URL})`, "g"), (_whole: string, url: string) => {
              const m = /[.,;:!?]+$/.exec(url);
              const clean = m ? url.slice(0, m.index) : url;
              return `[${refLabel(clean)}](${clean})${m ? m[0] : ""}`;
            }),
    )
    .join("");
}

// ---------------------------------------------------------------------------
// Path checks (batched, cached until the workspace changes)
// ---------------------------------------------------------------------------

interface RefCheck {
  path: string;
  abs: string | null;
}

const cache = new Map<string, Promise<string | null>>();
let queue: { path: string; resolve: (abs: string | null) => void }[] = [];
let scheduled = false;
const BATCH = 64;

function flush() {
  scheduled = false;
  const batch = queue;
  queue = [];
  for (let i = 0; i < batch.length; i += BATCH) {
    const chunk = batch.slice(i, i + BATCH);
    invoke<RefCheck[]>("llm_check_refs", { paths: chunk.map((q) => q.path) })
      .then((res) => chunk.forEach((q, j) => q.resolve(res[j]?.abs ?? null)))
      .catch(() => {
        chunk.forEach((q) => {
          cache.delete(q.path); // try again next time
          q.resolve(null);
        });
      });
  }
}

/** The file a cited path opens, or null when it is not allowed or missing. */
export function checkRef(path: string): Promise<string | null> {
  const hit = cache.get(path);
  if (hit) return hit;
  const p = new Promise<string | null>((resolve) => queue.push({ path, resolve }));
  cache.set(path, p);
  if (!scheduled) {
    scheduled = true;
    setTimeout(flush, 0);
  }
  return p;
}

export function clearRefCache(): void {
  cache.clear();
}

// A different workspace: earlier answers no longer resolve the same way.
useFileSystemStore.subscribe((s, prev) => {
  if (s.rootPath !== prev.rootPath) clearRefCache();
});

// ---------------------------------------------------------------------------
// Opening
// ---------------------------------------------------------------------------

/** A heading to scroll to once the note is shown (consumed by NotebookTab). */
export const useReferenceStore = create<{ pending: { path: string; slug: string } | null }>(() => ({ pending: null }));

/** Open a checked reference: the file's tab, then the heading, the time or the page. */
export function openReference(abs: string, anchor: RefAnchor): boolean {
  if (!canRoute(abs)) return false;
  if (anchor?.kind === "heading") useReferenceStore.setState({ pending: { path: abs, slug: anchor.slug } });
  routeFile(abs);
  if (anchor?.kind === "time") useTranscriptionStore.getState().requestSeek(abs, anchor.seconds);
  if (anchor?.kind === "page") usePdfNavStore.getState().requestPage(abs, anchor.page);
  return true;
}

/** Find the heading for `slug` under `root` (exact slug, else prefix). */
export function findHeading(root: ParentNode, slug: string): HTMLElement | null {
  const hs = [...root.querySelectorAll<HTMLElement>("h1, h2, h3, h4, h5, h6")];
  return (
    hs.find((h) => slugify(h.textContent ?? "") === slug) ??
    hs.find((h) => slugify(h.textContent ?? "").startsWith(slug)) ??
    null
  );
}
