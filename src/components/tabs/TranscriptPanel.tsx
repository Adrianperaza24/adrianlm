import { useEffect, useRef } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import {
  useTranscriptionStore,
  TranscriptionData,
} from "../../store/transcriptionStore";
import { useSettingsStore } from "../../store/settingsStore";
import { useHfTokenStore } from "../../store/hfTokenStore";
import { summarizeInNewChat } from "../../lib/assistantActions";

interface Props {
  filePath: string;
  style?: React.CSSProperties;
}

function formatTime(seconds: number): string {
  const m = Math.floor(seconds / 60);
  const s = Math.floor(seconds % 60);
  return `${m}:${s.toString().padStart(2, "0")}`;
}

/** Derive the companion .transcription.json path from the video path. */
function transcriptFilePath(videoPath: string): string {
  return videoPath.replace(/\.[^/.]+$/, "") + ".transcription.json";
}

/** Short display name for a file path — last component only. */
function basename(p: string): string {
  return p.split("/").pop() ?? p;
}

export function TranscriptPanel({ filePath, style }: Props) {
  const {
    data,
    activeSegmentIndex,
    jobStatus,
    jobProgress,
    jobStage,
    loadTranscription,
    setJobStatus,
    setJobProgress,
    requestSeek,
    editSegmentText,
  } = useTranscriptionStore();

  const { settings, updateSettings } = useSettingsStore();
  const hfTokenStored = useHfTokenStore((s) => s.hasToken);
  const loadHfToken = useHfTokenStore((s) => s.load);
  useEffect(() => {
    if (hfTokenStored === null) loadHfToken().catch((e) => console.error("[TranscriptPanel] hf_token_status failed:", e));
  }, [hfTokenStored, loadHfToken]);

  const transcription = data[filePath];
  const activeIdx = activeSegmentIndex[filePath] ?? -1;
  const status = jobStatus[filePath] ?? "idle";
  const progress = jobProgress[filePath] ?? 0;
  const stage = jobStage[filePath] ?? "loading_model";

  const segmentRefs = useRef<(HTMLDivElement | null)[]>([]);

  // Auto-scroll active segment into view
  useEffect(() => {
    if (activeIdx >= 0) {
      segmentRefs.current[activeIdx]?.scrollIntoView({
        block: "nearest",
        behavior: "smooth",
      });
    }
  }, [activeIdx]);

  // Tauri event listeners for transcription progress / done / error
  useEffect(() => {
    if (!filePath) return;

    type ProgressPayload = { filePath: string; stage: string; percent: number };
    // stage: "loading_model" | "transcribing" | "diarizing"
    type DonePayload = { filePath: string; outputPath: string };
    type ErrorPayload = { filePath: string; message: string };

    let cancelled = false;
    const unlisteners: (() => void)[] = [];

    (async () => {
      const unProgress = await listen<ProgressPayload>(
        "transcription:progress",
        ({ payload }) => {
          if (payload.filePath !== filePath) return;
          setJobProgress(filePath, payload.percent, payload.stage);
          setJobStatus(filePath, "running");
        },
      );
      if (cancelled) { unProgress(); return; }
      unlisteners.push(unProgress);

      const unDone = await listen<DonePayload>(
        "transcription:done",
        async ({ payload }) => {
          if (payload.filePath !== filePath) return;
          try {
            const d = await invoke<TranscriptionData>("read_transcript", { filePath });
            loadTranscription(filePath, d);
            setJobStatus(filePath, "done");
            setJobProgress(filePath, 100, "transcribing");
          } catch (e) {
            console.error("[TranscriptPanel] Failed to load transcript after done:", e);
            setJobStatus(filePath, "error");
          }
        },
      );
      if (cancelled) { unDone(); return; }
      unlisteners.push(unDone);

      const unError = await listen<ErrorPayload>(
        "transcription:error",
        ({ payload }) => {
          if (payload.filePath !== filePath) return;
          setJobStatus(filePath, "error");
          console.error("[TranscriptPanel] Transcription error:", payload.message);
        },
      );
      if (cancelled) { unError(); return; }
      unlisteners.push(unError);
    })();

    return () => {
      cancelled = true;
      unlisteners.forEach((u) => u());
    };
  }, [filePath, loadTranscription, setJobProgress, setJobStatus]);

  const handleTranscribe = () => {
    setJobStatus(filePath, "running");
    setJobProgress(filePath, 0, "loading_model");
    invoke("transcribe_file", {
      filePath,
      model: settings.whisperModel,
      language: null,
      diarize: settings.diarizeEnabled,
      pythonPath: settings.pythonPath || null,
    }).catch((e) => {
      console.error("[TranscriptPanel] transcribe_file invoke failed:", e);
      setJobStatus(filePath, "error");
    });
  };

  const needsHfToken = settings.diarizeEnabled && hfTokenStored === false;
  const savePath = transcriptFilePath(filePath);

  return (
    <div
      className="flex flex-col bg-surface border-t border-border-color overflow-hidden"
      style={style}
      data-context-source={filePath}
    >
      {/* Header */}
      <div className="flex items-center gap-2 px-3 h-7 shrink-0 border-b border-border-color">
        <span className="text-xs text-muted font-medium uppercase tracking-wide select-none">
          Transcript
        </span>
        {transcription ? (
          <>
            <span className="text-xs text-muted select-none">
              {transcription.language.toUpperCase()}
              {transcription.has_speakers && " · Speaker labels"}
            </span>
            <button
              type="button"
              title="Summarize this transcript with the AI assistant"
              onClick={() => void summarizeInNewChat(filePath)}
              className="ml-auto shrink-0 rounded px-1.5 text-xs text-secondary hover:bg-hover hover:text-primary select-none"
            >
              Summarize
            </button>
            {/* Save path — shown after transcription so user knows where the file lives */}
            <span
              className="text-xs text-muted/50 select-all truncate max-w-xs"
              title={savePath}
            >
              {savePath}
            </span>
          </>
        ) : null}
      </div>

      {/* Body */}
      <div className="flex-1 overflow-y-auto min-h-0">

        {/* Running state */}
        {status === "running" && (
          <div className="flex flex-col gap-3 p-4">
            {stage === "loading_model" ? (
              /* Indeterminate — model is loading, no meaningful percentage yet */
              <div className="flex flex-col gap-2 items-center">
                <div className="h-1 w-full bg-overlay rounded-full overflow-hidden">
                  <div className="h-full w-1/3 bg-accent/60 rounded-full animate-pulse" />
                </div>
                <span className="text-xs text-muted">Loading model…</span>
              </div>
            ) : (
              /* Determinate — real 0-99% based on actual frames processed */
              <>
                <div className="h-1 bg-overlay rounded-full overflow-hidden">
                  <div
                    className="h-full bg-accent rounded-full transition-all duration-300"
                    style={{ width: `${progress}%` }}
                  />
                </div>
                <span className="text-xs text-muted text-center">
                  {stage === "diarizing" ? "Diarizing…" : "Transcribing…"} {progress}%
                </span>
              </>
            )}
          </div>
        )}

        {/* Error state */}
        {status === "error" && !transcription && (
          <div className="flex flex-col items-center justify-center h-full gap-2 p-4">
            <span className="text-sm text-red-400">Transcription failed</span>
            <button
              onClick={handleTranscribe}
              className="text-xs text-muted hover:text-primary underline"
            >
              Try again
            </button>
          </div>
        )}

        {/* Empty state */}
        {!transcription && status !== "running" && status !== "error" && (
          <div className="flex flex-col items-center justify-center h-full gap-4 p-6">
            <button
              onClick={handleTranscribe}
              className="px-4 py-2 rounded bg-accent/20 hover:bg-accent/30 text-sm text-primary border border-accent/30 transition-colors select-none"
            >
              Transcribe
            </button>

            {/* Model info */}
            <div className="flex flex-col items-center gap-1 text-center">
              <span className="text-xs text-muted">
                Model: <span className="text-secondary">{settings.whisperModel}</span>
              </span>
              <span className="text-xs text-muted/60 max-w-xs">
                First run downloads ~1.5 GB and may take a few minutes.
                Subsequent runs load instantly from cache.
              </span>
            </div>

            {/* HF token warning — only shown when diarization is on but token is missing */}
            {needsHfToken && (
              <div className="flex flex-col items-center gap-2 rounded border border-amber-500/30 bg-amber-500/10 px-4 py-3 max-w-xs text-center">
                <span className="text-xs text-amber-400 font-medium">
                  HuggingFace token required
                </span>
                <span className="text-xs text-muted/80">
                  Speaker diarization is enabled but no token is set.
                  Add your token in the status bar at the bottom of the window.
                </span>
                <button
                  onClick={() => updateSettings({ diarizeEnabled: false })}
                  className="text-xs text-muted hover:text-primary underline mt-1"
                >
                  Disable diarization and transcribe anyway
                </button>
              </div>
            )}

            {/* Output path preview */}
            <span className="text-xs text-muted/40 text-center break-all max-w-xs" title={savePath}>
              Will save to: {basename(savePath)}
            </span>
          </div>
        )}

        {/* Loaded state — segment list */}
        {transcription && status !== "running" && (
          <div className="py-1">
            {transcription.segments.map((seg, i) => (
              <div
                key={seg.id}
                ref={(el) => { segmentRefs.current[i] = el; }}
                onClick={() => requestSeek(filePath, seg.start)}
                className={`flex gap-2 px-3 py-1.5 cursor-pointer rounded mx-1 transition-colors group ${
                  i === activeIdx ? "bg-accent/15" : "hover:bg-hover/30"
                }`}
              >
                {/* Timestamp */}
                <span className={`text-xs shrink-0 mt-0.5 w-10 tabular-nums select-none transition-colors ${
                  i === activeIdx ? "text-accent" : "text-muted/30 group-hover:text-muted/60"
                }`}>
                  {formatTime(seg.start)}
                </span>

                {/* Speaker chip */}
                {transcription.has_speakers && seg.speaker && (
                  <span className={`text-xs px-1.5 py-0.5 rounded shrink-0 self-start select-none transition-colors ${
                    i === activeIdx ? "bg-accent/20 text-accent/80" : "bg-overlay/50 text-muted/40"
                  }`}>
                    {seg.speaker.replace("SPEAKER_", "S")}
                  </span>
                )}

                {/* Text — dim when inactive, full brightness when active */}
                <span
                  contentEditable
                  suppressContentEditableWarning
                  className={`text-sm leading-relaxed flex-1 outline-none focus:bg-overlay/60 rounded px-0.5 transition-colors ${
                    i === activeIdx
                      ? "text-primary font-medium"
                      : "text-muted group-hover:text-secondary"
                  }`}
                  onBlur={(e) =>
                    editSegmentText(filePath, seg.id, e.currentTarget.textContent ?? "")
                  }
                  onClick={(e) => e.stopPropagation()}
                >
                  {seg.text}
                </span>
              </div>
            ))}
          </div>
        )}
      </div>
    </div>
  );
}
