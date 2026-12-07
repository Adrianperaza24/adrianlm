import { create } from "zustand";
import {
  cancelIndex,
  indexStatus,
  IndexError,
  updateIndex,
  type IndexOutcome,
  type IndexProgress,
  type IndexStatus,
} from "../lib/courseIndex";

/**
 * Course index state for the assistant (R5): status, the running job's
 * progress and its last result, per course folder. Shared by every assistant
 * tab of a course. Rust owns the index; this only mirrors it.
 */

export interface CourseIndexState {
  status: IndexStatus | null;
  /** Progress of a job this window started; null when none runs. */
  progress: IndexProgress | null;
  /** A job started here is running. */
  running: boolean;
  /** Result of the last job started here. */
  outcome: IndexOutcome | null;
  error: { code: string; message: string } | null;
  /** The job needs the user's OK to send the course to a cloud embedder. */
  needsConsent: boolean;
}

export interface StartOptions {
  rebuild?: boolean;
  allowCloud?: boolean;
}

const empty: CourseIndexState = { status: null, progress: null, running: false, outcome: null, error: null, needsConsent: false };

/** Files that change between questions; more than this waits for "Update". */
export const AUTO_UPDATE_MAX_FILES = 20;

export function pendingFiles(s: IndexStatus | null): number {
  return s ? s.pending.new + s.pending.changed + s.pending.removed : 0;
}

/**
 * Whether a question may first bring the index up to date (scope R-D3):
 * an index exists, is not stale, nothing runs, few files changed, and the
 * embedder may be used without asking.
 */
export function canAutoUpdate(s: IndexStatus | null): boolean {
  if (!s?.exists || s.stale || s.running || s.settingsProblem) return false;
  const n = pendingFiles(s);
  return n > 0 && n <= AUTO_UPDATE_MAX_FILES && (s.local || s.cloudOptIn);
}

interface Store {
  courses: Record<string, CourseIndexState>;
  get: (course: string) => CourseIndexState;
  /** Re-read the status from Rust. */
  refresh: (course: string) => Promise<IndexStatus>;
  /**
   * Start (or resume) indexing. Resolves with the outcome (also when
   * cancelled), rejects with an {@link IndexError}; state is kept either way.
   */
  start: (course: string, opts?: StartOptions) => Promise<IndexOutcome>;
  cancel: (course: string) => Promise<void>;
  /** Forget the consent prompt (the user said no). */
  dismissConsent: (course: string) => void;
}

const jobs = new Map<string, Promise<IndexOutcome>>();

export const useCourseIndexStore = create<Store>((set, get) => {
  const patch = (course: string, p: Partial<CourseIndexState>) =>
    set((s) => ({ courses: { ...s.courses, [course]: { ...(s.courses[course] ?? empty), ...p } } }));

  return {
    courses: {},

    get: (course) => get().courses[course] ?? empty,

    refresh: async (course) => {
      const status = await indexStatus(course);
      patch(course, { status });
      return status;
    },

    start: (course, opts = {}) => {
      const running = jobs.get(course);
      if (running) return running;
      patch(course, { running: true, progress: null, error: null, needsConsent: false, outcome: null });
      const h = updateIndex({
        path: course,
        rebuild: opts.rebuild ?? false,
        allowCloud: opts.allowCloud ?? false,
        onProgress: (progress) => patch(course, { progress }),
      });
      const done = h.done
        .then((outcome) => {
          patch(course, { outcome });
          return outcome;
        })
        .catch((e: unknown) => {
          const err = e instanceof IndexError ? e : new IndexError("failed", e instanceof Error ? e.message : String(e));
          patch(course, { error: { code: err.code, message: err.message }, needsConsent: err.code === "cloud_consent" });
          throw err;
        })
        .finally(() => {
          jobs.delete(course);
          patch(course, { running: false, progress: null });
          void get().refresh(course).catch(() => {});
        });
      jobs.set(course, done);
      return done;
    },

    cancel: async (course) => {
      await cancelIndex(course);
    },

    dismissConsent: (course) => patch(course, { needsConsent: false, error: null }),
  };
});
