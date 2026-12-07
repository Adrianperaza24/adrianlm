import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";

/**
 * Course index (Phase 4b, R3). Rust owns scanning, embedding and storage
 * (`src-tauri/src/retrieval/`, `<course>/.adrianlm/index/`); this module wraps
 * the commands and events, and search (R4). The UI arrives with R5.
 */

export interface EmbeddingId {
  providerId: string;
  model: string;
  dimensions: number;
}

export interface Pending {
  new: number;
  changed: number;
  removed: number;
}

export interface IndexStatus {
  /** Absolute course folder; the key of the index events. */
  course: string;
  name: string;
  exists: boolean;
  /** False after a cancelled or failed job; an update finishes it. */
  complete: boolean;
  files: number;
  chunks: number;
  updatedAtMs: number | null;
  embedding: EmbeddingId | null;
  cloudOptIn: boolean;
  /** Why a rebuild is needed (model, size, chunker changed, or damaged), else null. */
  stale: string | null;
  running: boolean;
  pending: Pending;
  truncated: boolean;
  settingsProblem: string | null;
  /** The embedding provider runs on this computer. */
  local: boolean;
}

export type IndexStage = "scan" | "embed" | "write";

export interface IndexProgress {
  stage: IndexStage;
  filesDone: number;
  filesTotal: number;
  chunksEmbedded: number;
  chunksReused: number;
  current: string | null;
  /** Waiting for a transcription to finish. */
  paused: boolean;
}

export interface IndexOutcome {
  files: number;
  chunks: number;
  filesIndexed: number;
  filesUnchanged: number;
  filesRemoved: number;
  chunksEmbedded: number;
  chunksReused: number;
  skipped: { path: string; reason: string }[];
  truncated: boolean;
  cancelled: boolean;
  complete: boolean;
}

/**
 * `stale`: rebuild needed; `cloud_consent`: ask before sending the course to a
 * cloud embedder; `no_index`: search before the first indexing.
 */
export type IndexErrorCode = "stale" | "cloud_consent" | "running" | "no_index" | "failed";

export class IndexError extends Error {
  constructor(public code: IndexErrorCode, message: string) {
    super(message);
    this.name = "IndexError";
  }
}

function toIndexError(err: unknown): IndexError {
  if (err && typeof err === "object" && "code" in err && "message" in err) {
    const e = err as { code: IndexErrorCode; message: string };
    return new IndexError(e.code, e.message);
  }
  return new IndexError("failed", err instanceof Error ? err.message : String(err));
}

export function indexStatus(path: string): Promise<IndexStatus> {
  return invoke<IndexStatus>("index_status", { path });
}

export function cancelIndex(path: string): Promise<boolean> {
  return invoke<boolean>("index_cancel", { path });
}

export interface UpdateIndexOptions {
  /** Any file or folder in the course. */
  path: string;
  /** Start from empty (needed when `stale`). */
  rebuild?: boolean;
  /** The user agreed to send this course to a cloud embedder. */
  allowCloud?: boolean;
  onProgress?: (p: IndexProgress) => void;
}

interface Keyed { course: string }

/**
 * Start (or resume) indexing. `started` resolves once Rust accepted the job;
 * `done` resolves with the outcome (also when cancelled) and rejects with an
 * {@link IndexError}.
 */
export function updateIndex(opts: UpdateIndexOptions): {
  started: Promise<{ course: string; warning: string | null }>;
  done: Promise<IndexOutcome>;
} {
  let resolveDone!: (o: IndexOutcome) => void;
  let rejectDone!: (e: IndexError) => void;
  const done = new Promise<IndexOutcome>((res, rej) => {
    resolveDone = res;
    rejectDone = rej;
  });
  const unlisteners: UnlistenFn[] = [];
  const cleanup = () => unlisteners.splice(0).forEach((u) => u());
  // Events are keyed by the course folder, known once the command returns;
  // events that arrive before that are held and replayed.
  let course: string | null = null;
  const early: { name: string; payload: Keyed }[] = [];

  const handle = (name: string, payload: Keyed) => {
    if (course === null) {
      early.push({ name, payload });
      return;
    }
    if (payload.course !== course) return;
    if (name === "index:progress") {
      const { course: _c, ...p } = payload as Keyed & IndexProgress;
      opts.onProgress?.(p);
    } else if (name === "index:done") {
      cleanup();
      const { course: _c, ...o } = payload as Keyed & IndexOutcome;
      resolveDone(o);
    } else if (name === "index:error") {
      cleanup();
      const e = payload as Keyed & { code: IndexErrorCode; message: string };
      rejectDone(new IndexError(e.code, e.message));
    }
  };

  const started = (async () => {
    for (const name of ["index:progress", "index:done", "index:error"]) {
      unlisteners.push(await listen<Keyed>(name, (e) => handle(name, e.payload)));
    }
    try {
      const s = await invoke<{ course: string; warning: string | null }>("index_update", {
        path: opts.path,
        rebuild: opts.rebuild ?? false,
        allowCloud: opts.allowCloud ?? false,
      });
      course = s.course;
      early.splice(0).forEach((ev) => handle(ev.name, ev.payload));
      return s;
    } catch (err) {
      cleanup();
      const e = toIndexError(err);
      rejectDone(e);
      throw e;
    }
  })();
  started.catch(() => {});
  return { started, done };
}

export interface SearchHit {
  /** Workspace-relative, as cited in links (the media file for transcripts). */
  path: string;
  kind: "note" | "transcript" | "pdf";
  /** Link fragment: heading slug, `t=<seconds>` or `page=<n>`. */
  anchor: string | null;
  headingPath: string[];
  start: number | null;
  end: number | null;
  speakers: string[];
  /** PDFs: first and last page. */
  pages: [number, number] | null;
  text: string;
  tokens: number;
  score: number;
  similarity: number | null;
  vectorRank: number | null;
  keywordRank: number | null;
}

export interface SearchResponse {
  course: string;
  hits: SearchHit[];
  /** `keyword` when the question could not be embedded (see `warning`). */
  mode: "hybrid" | "keyword";
  warning: string | null;
  /** Tokens of all passages. */
  tokens: number;
  /** False: the index misses files (a job was cancelled or failed). */
  complete: boolean;
  /** Why the index no longer matches the embedding settings, else null. */
  stale: string | null;
  chunksSearched: number;
}

export interface SearchOptions {
  /** Any file or folder in the course. */
  path: string;
  query: string;
  /** Passages to return (default 8, at most 32). */
  k?: number;
  /** Token budget for all passages (default 3500). */
  budget?: number;
}

/** Hybrid search of a course index; rejects with an {@link IndexError}. */
export async function searchCourse(opts: SearchOptions): Promise<SearchResponse> {
  try {
    return await invoke<SearchResponse>("index_search", {
      path: opts.path,
      query: opts.query,
      k: opts.k ?? null,
      budget: opts.budget ?? null,
    });
  } catch (err) {
    throw toIndexError(err);
  }
}
