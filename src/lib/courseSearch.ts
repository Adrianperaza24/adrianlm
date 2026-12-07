import { encodeRefPath, linkTimestamps, parseRef, REF_PREFIX, type ParsedRef } from "./references";
import { relativeTime, type StoredRetrieval } from "./chats";
import type { IndexProgress, IndexStatus } from "./courseIndex";
import { pendingFiles, type CourseIndexState } from "../store/courseIndexStore";

/**
 * Text and actions for "Search course" in the assistant (R5): the course
 * index bar and the "Retrieved" row. Kept apart from the components so they
 * can be tested.
 */

/** The reference link a retrieved passage opens (L8). */
export function passageRef(p: { path: string; anchor?: string | null }): ParsedRef {
  const href = `${REF_PREFIX}path=${encodeRefPath(p.path)}${p.anchor ? `#${p.anchor}` : ""}`;
  return parseRef(href) ?? { path: p.path, anchor: null };
}

const plural = (n: number, one: string, many = `${one}s`) => `${n} ${n === 1 ? one : many}`;

/** Seconds of slack around a passage when matching a bare timestamp to it. */
const TIME_SLACK = 5;

/**
 * Bare `[mm:ss]` timestamps in a "Search course" reply become links to the
 * lecture whose retrieved passage contains that time — only when exactly
 * one lecture does (small models often copy the transcript's `[mm:ss]`
 * instead of writing a link).
 */
export function linkPassageTimes(markdown: string, r: StoredRetrieval): string {
  const spans = r.passages.filter((p) => p.kind === "transcript" && p.start != null && p.end != null);
  if (spans.length === 0) return markdown;
  return linkTimestamps(markdown, (t) => {
    const media = new Set(spans.filter((p) => t >= p.start! - TIME_SLACK && t <= p.end! + TIME_SLACK).map((p) => p.path));
    return media.size === 1 ? [...media][0] : null;
  });
}

/** "Retrieved: 8 passages · keyword search". */
export function retrievedSummary(r: StoredRetrieval): string {
  if (r.mode === "none") return "Course not searched";
  const parts = [`Retrieved: ${plural(r.passages.length, "passage")}`];
  if (r.mode === "keyword") parts.push("keyword search");
  return parts.join(" · ");
}

export type IndexAction = "index" | "update" | "rebuild" | "cancel";

export interface IndexView {
  text: string;
  /** Shown in a warning colour. */
  problem: boolean;
  /** 0..1 while a job runs with a known total. */
  progress: number | null;
  /** The main button first. */
  actions: IndexAction[];
  /** "Search course" can be switched on. */
  searchable: boolean;
}

function progressText(p: IndexProgress | null): string {
  if (!p) return "Indexing…";
  if (p.paused) return "Waiting for the transcription to finish…";
  switch (p.stage) {
    case "scan":
      return "Looking for changes…";
    case "write":
      return "Saving the index…";
    case "embed": {
      const done = p.chunksEmbedded + p.chunksReused;
      return `Indexing ${p.filesDone}/${p.filesTotal} files · ${plural(done, "passage")}`;
    }
  }
}

/** What the course bar shows for an index state. */
export function indexView(st: CourseIndexState, now = Date.now()): IndexView {
  const s: IndexStatus | null = st.status;
  if (st.running || s?.running) {
    const p = st.progress;
    const progress = p && p.stage === "embed" && p.filesTotal > 0 ? p.filesDone / p.filesTotal : null;
    return { text: progressText(p), problem: false, progress, actions: ["cancel"], searchable: !!s?.exists };
  }
  if (!s) return { text: "Checking the course index…", problem: false, progress: null, actions: [], searchable: false };
  if (s.settingsProblem && !s.exists) {
    return { text: `Indexing unavailable: ${s.settingsProblem}`, problem: true, progress: null, actions: [], searchable: false };
  }
  if (!s.exists) {
    return { text: "This course is not indexed yet", problem: false, progress: null, actions: ["index"], searchable: false };
  }
  if (s.stale) {
    // Searching still works (keywords at least); a rebuild re-embeds everything.
    return { text: `Index out of date: ${s.stale}`, problem: true, progress: null, actions: ["rebuild"], searchable: true };
  }
  const parts = [plural(s.chunks, "passage")];
  const n = pendingFiles(s);
  if (!s.complete) parts.push("incomplete");
  else if (n > 0) parts.push(`${plural(n, "file")} changed`);
  else if (s.updatedAtMs) parts.push(`updated ${relativeTime(s.updatedAtMs, now)}`);
  const actions: IndexAction[] = !s.complete || n > 0 ? ["update", "rebuild"] : ["rebuild"];
  return { text: parts.join(" · "), problem: !s.complete, progress: null, actions, searchable: true };
}

/** Result line after a job this window started. */
export function outcomeText(st: CourseIndexState): string | null {
  if (st.error && st.error.code !== "cloud_consent") return st.error.message;
  const o = st.outcome;
  if (!o) return null;
  if (o.cancelled) return `Stopped: ${plural(o.chunksEmbedded, "passage")} indexed so far; Update continues`;
  const parts = [`Indexed ${plural(o.filesIndexed, "file")}`];
  if (o.skipped.length) parts.push(`${plural(o.skipped.length, "file")} skipped`);
  if (o.truncated) parts.push("file limit reached");
  return parts.join(" · ");
}
