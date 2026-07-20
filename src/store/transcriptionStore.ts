import { create } from "zustand";
import { invoke } from "@tauri-apps/api/core";

export interface TranscriptionSegment {
  id: number;
  start: number;
  end: number;
  text: string;
  speaker: string | null;
}

export interface TranscriptionData {
  version: string;
  file_path: string;
  language: string;
  duration: number;
  model: string;
  has_speakers: boolean;
  segments: TranscriptionSegment[];
}

export type JobStatus = "idle" | "running" | "done" | "error";

interface TranscriptionStore {
  data: Record<string, TranscriptionData>;
  activeSegmentIndex: Record<string, number>;
  jobStatus: Record<string, JobStatus>;
  jobProgress: Record<string, number>;
  /** Current stage emitted by the sidecar: "loading_model" | "transcribing" | "diarizing" */
  jobStage: Record<string, string>;
  /** Unix ms when this job first emitted stage="transcribing" — used for ETA. */
  jobTranscribeStart: Record<string, number>;
  seekRequest: { filePath: string; time: number } | null;

  loadTranscription: (filePath: string, data: TranscriptionData) => void;
  setActiveSegment: (filePath: string, index: number) => void;
  setJobStatus: (filePath: string, status: JobStatus) => void;
  /** stage is the sidecar stage string — used to anchor the ETA clock. */
  setJobProgress: (filePath: string, progress: number, stage: string) => void;
  requestSeek: (filePath: string, time: number) => void;
  clearSeekRequest: () => void;
  editSegmentText: (filePath: string, segmentId: number, text: string) => void;
  saveTranscription: (filePath: string) => Promise<void>;
  cancelJob: (filePath: string) => Promise<void>;
}

const saveTimers = new Map<string, ReturnType<typeof setTimeout>>();

export const useTranscriptionStore = create<TranscriptionStore>((set, get) => ({
  data: {},
  activeSegmentIndex: {},
  jobStatus: {},
  jobProgress: {},
  jobStage: {},
  jobTranscribeStart: {},
  seekRequest: null,

  loadTranscription: (filePath, data) =>
    set((s) => ({
      data: { ...s.data, [filePath]: data },
      activeSegmentIndex: { ...s.activeSegmentIndex, [filePath]: -1 },
    })),

  setActiveSegment: (filePath, index) =>
    set((s) => ({ activeSegmentIndex: { ...s.activeSegmentIndex, [filePath]: index } })),

  setJobStatus: (filePath, status) =>
    set((s) => ({
      jobStatus: { ...s.jobStatus, [filePath]: status },
    })),

  setJobProgress: (filePath, progress, stage) =>
    set((s) => {
      // Anchor the ETA clock the first time we enter the "transcribing" stage.
      // This excludes model-load time from the slope, giving accurate ETAs.
      const alreadyAnchored = filePath in s.jobTranscribeStart;
      const shouldAnchor = !alreadyAnchored && stage === "transcribing" && progress > 0;
      return {
        jobProgress: { ...s.jobProgress, [filePath]: progress },
        jobStage: { ...s.jobStage, [filePath]: stage },
        jobTranscribeStart: shouldAnchor
          ? { ...s.jobTranscribeStart, [filePath]: Date.now() }
          : s.jobTranscribeStart,
      };
    }),

  requestSeek: (filePath, time) => set({ seekRequest: { filePath, time } }),

  clearSeekRequest: () => set({ seekRequest: null }),

  editSegmentText: (filePath, segmentId, text) => {
    const current = get().data[filePath];
    if (!current) return;
    const segments = current.segments.map((seg) =>
      seg.id === segmentId ? { ...seg, text } : seg,
    );
    set((s) => ({ data: { ...s.data, [filePath]: { ...current, segments } } }));
    const existing = saveTimers.get(filePath);
    if (existing) clearTimeout(existing);
    saveTimers.set(
      filePath,
      setTimeout(() => {
        get().saveTranscription(filePath).catch(console.error);
        saveTimers.delete(filePath);
      }, 500),
    );
  },

  saveTranscription: async (filePath) => {
    const data = get().data[filePath];
    if (!data) return;
    await invoke("save_transcript", { filePath, data });
  },

  cancelJob: async (filePath) => {
    set((s) => ({
      jobStatus: { ...s.jobStatus, [filePath]: "idle" },
      jobProgress: { ...s.jobProgress, [filePath]: 0 },
      jobStage: (() => { const n = { ...s.jobStage }; delete n[filePath]; return n; })(),
      jobTranscribeStart: (() => {
        const n = { ...s.jobTranscribeStart };
        delete n[filePath];
        return n;
      })(),
    }));
    try {
      await invoke("stop_transcription", { filePath });
    } catch (e) {
      console.error("[TranscriptionStore] stop_transcription failed:", e);
    }
  },
}));
