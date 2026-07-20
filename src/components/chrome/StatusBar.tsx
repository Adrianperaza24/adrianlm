import { useState, useRef, useEffect, useCallback } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { useTranscriptionStore } from "../../store/transcriptionStore";
import { useSettingsStore } from "../../store/settingsStore";

interface PythonProbe {
  pythonPath: string;
  pythonVersion: string;
  hasFasterWhisper: boolean;
  hasMlxWhisper: boolean;
}

const WHISPER_MODELS = [
  "tiny",
  "base",
  "small",
  "medium",
  "large-v3",
  "large-v3-turbo",
] as const;


/**
 * Compute ETA in seconds.
 * transcribeStart is anchored at the first "transcribing" event, so model-load
 * time is excluded. progress is the real 0-100 completion %.
 */
function computeEtaSecs(
  progress: number,
  transcribeStart: number | undefined,
): number | null {
  if (!transcribeStart || progress < 2) return null;
  const elapsed = (Date.now() - transcribeStart) / 1000;
  return (elapsed / progress) * (100 - progress);
}

function formatEta(secs: number): string {
  if (secs < 10) return "< 10s";
  if (secs < 60) return `~${Math.round(secs)}s`;
  const m = Math.floor(secs / 60);
  const s = Math.round(secs % 60);
  return s > 0 ? `~${m}m ${s}s` : `~${m}m`;
}

function basename(p: string): string {
  return p.split("/").pop()?.replace(/\.[^/.]+$/, "") ?? p;
}


export function StatusBar() {
  const {
    jobStatus,
    jobProgress,
    jobStage,
    jobTranscribeStart,
    cancelJob,
  } = useTranscriptionStore();
  const { settings, updateSettings } = useSettingsStore();

  const [queueOpen, setQueueOpen] = useState(false);
  const [settingsOpen, setSettingsOpen] = useState(false);
  const [probe, setProbe] = useState<PythonProbe | null>(null);
  const [probing, setProbing] = useState(false);
  const queueRef = useRef<HTMLDivElement>(null);
  const settingsRef = useRef<HTMLDivElement>(null);

  const [managedPythonPath, setManagedPythonPath] = useState<string | null>(null);
  const [envChecked, setEnvChecked] = useState(false);
  const [envSetupStatus, setEnvSetupStatus] = useState<"idle" | "running" | "error">("idle");
  const [envSetupProgress, setEnvSetupProgress] = useState(0);
  const [envSetupMessage, setEnvSetupMessage] = useState("");
  const [envSetupError, setEnvSetupError] = useState<string | null>(null);

  // Check for managed env on mount
  useEffect(() => {
    invoke<string | null>("get_managed_python_path")
      .then((path) => { setManagedPythonPath(path); setEnvChecked(true); })
      .catch(() => setEnvChecked(true));
  }, []);

  // Listen for env setup progress events
  useEffect(() => {
    type ProgressPayload = { stage: string; percent: number };
    type DonePayload = { pythonPath: string };
    type ErrorPayload = { message: string };

    let cancelled = false;
    const unlisteners: (() => void)[] = [];

    (async () => {
      const unProgress = await listen<ProgressPayload>("env:setup_progress", ({ payload }) => {
        setEnvSetupProgress(payload.percent);
        setEnvSetupMessage(payload.stage);
      });
      if (cancelled) { unProgress(); return; }
      unlisteners.push(unProgress);

      const unDone = await listen<DonePayload>("env:setup_done", ({ payload }) => {
        setManagedPythonPath(payload.pythonPath);
        setEnvSetupStatus("idle");
        setEnvSetupProgress(100);
        // Auto-probe once the env is ready
        runProbe();
      });
      if (cancelled) { unDone(); return; }
      unlisteners.push(unDone);

      const unError = await listen<ErrorPayload>("env:setup_error", ({ payload }) => {
        setEnvSetupStatus("error");
        setEnvSetupError(payload.message);
      });
      if (cancelled) { unError(); return; }
      unlisteners.push(unError);
    })();

    return () => {
      cancelled = true;
      unlisteners.forEach((u) => u());
    };
  // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  const runProbe = useCallback(async () => {
    setProbing(true);
    try {
      const result = await invoke<PythonProbe>("probe_python", {
        pythonPath: settings.pythonPath || null,
      });
      setProbe(result);
    } catch (e) {
      console.error("[StatusBar] probe_python failed:", e);
    } finally {
      setProbing(false);
    }
  }, [settings.pythonPath]);

  // Probe once on app mount — result is ready before the user opens settings.
  // "Re-check" button can trigger runProbe() again explicitly.
  useEffect(() => {
    runProbe();
  // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  // Non-async so state updates flush synchronously before the IPC call —
  // avoids a frame of visual lag on button click.
  const handleSetupEnv = useCallback(() => {
    setEnvSetupStatus("running");
    setEnvSetupProgress(0);
    setEnvSetupMessage("Starting…");
    setEnvSetupError(null);
    invoke("setup_python_env").catch((e: unknown) => {
      setEnvSetupStatus("error");
      setEnvSetupError(e instanceof Error ? e.message : String(e));
    });
  }, []);

  // Tick every second so ETA labels re-compute while jobs run
  const [, setTick] = useState(0);

  const runningJobs = Object.entries(jobStatus)
    .filter(([, s]) => s === "running")
    .map(([fp]) => fp);

  useEffect(() => {
    if (runningJobs.length === 0) return;
    const id = setInterval(() => setTick((t) => t + 1), 1000);
    return () => clearInterval(id);
  }, [runningJobs.length]);

  // Close popovers on outside click
  useEffect(() => {
    if (!queueOpen && !settingsOpen) return;
    const handler = (e: MouseEvent) => {
      if (queueRef.current && !queueRef.current.contains(e.target as Node))
        setQueueOpen(false);
      if (settingsRef.current && !settingsRef.current.contains(e.target as Node))
        setSettingsOpen(false);
    };
    document.addEventListener("mousedown", handler);
    return () => document.removeEventListener("mousedown", handler);
  }, [queueOpen, settingsOpen]);

  useEffect(() => {
    if (runningJobs.length === 0) setQueueOpen(false);
  }, [runningJobs.length]);

  const hasToken = settings.hfToken.length > 0;

  const singleJob = runningJobs.length === 1 ? runningJobs[0] : null;
  const singleProgress = singleJob ? (jobProgress[singleJob] ?? 0) : 0;
  const singleStage = singleJob ? (jobStage[singleJob] ?? "loading_model") : "";
  const singleEta = singleJob
    ? computeEtaSecs(singleProgress, jobTranscribeStart[singleJob])
    : null;

  const avgProgress =
    runningJobs.length > 1
      ? Math.round(
          runningJobs.reduce((sum, fp) => sum + (jobProgress[fp] ?? 0), 0) /
            runningJobs.length,
        )
      : 0;

  // Whether the env is missing and we haven't hidden the warning yet
  const showEnvWarning = envChecked && !managedPythonPath && envSetupStatus === "idle";

  return (
    <div className="relative flex h-6 shrink-0 items-center border-t border-subtle bg-surface px-2 select-none text-xs">

      {/* ── Left: job indicator / env setup progress ────────────────────────── */}
      {envSetupStatus === "running" ? (
        /* Env setup in progress — takes over the left side */
        <div className="flex items-center gap-2 text-accent">
          <PulseDot />
          <span className="text-accent/90">{envSetupMessage}</span>
          <MiniBar progress={envSetupProgress} />
          <span className="text-accent/70 tabular-nums">{envSetupProgress}%</span>
        </div>

      ) : runningJobs.length === 0 ? (
        <span className="text-secondary/40">Ready</span>

      ) : runningJobs.length === 1 && singleJob ? (
        <div
          className="flex items-center gap-2 text-accent cursor-pointer"
          onClick={() => setQueueOpen((v) => !v)}
          ref={queueRef}
        >
          <PulseDot />
          <span className="text-accent/90 max-w-32 truncate">{basename(singleJob)}</span>
          {singleStage === "loading_model" ? (
            <span className="text-accent/60 text-xs">Loading model…</span>
          ) : (
            <>
              <MiniBar progress={singleProgress} />
              <span className="text-accent/70 tabular-nums">{singleProgress}%</span>
              {singleEta && <span className="text-muted/70">{formatEta(singleEta)}</span>}
            </>
          )}

          {queueOpen && (
            <QueuePopover
              jobs={runningJobs}
              jobProgress={jobProgress}
              jobStage={jobStage}
              jobTranscribeStart={jobTranscribeStart}
              onCancel={cancelJob}
            />
          )}
        </div>

      ) : (
        <div className="relative" ref={queueRef}>
          <button
            onClick={() => setQueueOpen((v) => !v)}
            className={`flex items-center gap-2 transition-colors ${
              queueOpen ? "text-primary" : "text-accent hover:text-primary"
            }`}
          >
            <PulseDot />
            <span>{runningJobs.length} jobs</span>
            <MiniBar progress={avgProgress} />
            <span className="tabular-nums">{avgProgress}%</span>
            <svg width="8" height="8" viewBox="0 0 8 8" fill="currentColor" className="opacity-60">
              <path d="M4 6L1 2h6z" />
            </svg>
          </button>

          {queueOpen && (
            <QueuePopover
              jobs={runningJobs}
              jobProgress={jobProgress}
              jobStage={jobStage}
              jobTranscribeStart={jobTranscribeStart}
              onCancel={cancelJob}
            />
          )}
        </div>
      )}

      {/* ── Right: model + token config ─────────────────────────────────────── */}
      <div className="ml-auto flex items-center" ref={settingsRef}>
        <button
          onClick={() => setSettingsOpen((v) => !v)}
          className={`flex items-center gap-1.5 px-2 h-6 rounded transition-colors ${
            settingsOpen
              ? "bg-hover text-primary"
              : "text-secondary hover:text-primary hover:bg-hover/50"
          }`}
          title="Transcription settings"
        >
          {/* Env warning dot when no managed environment */}
          {showEnvWarning && (
            <span className="h-1.5 w-1.5 rounded-full bg-amber-400 shrink-0" title="Python environment not set up" />
          )}
          <span>{settings.whisperModel}</span>
          <span className="text-muted/40">·</span>
          {hasToken ? (
            <span className="text-green-500/80 flex items-center gap-0.5">
              <KeyIcon /> HF
            </span>
          ) : (
            <span className="text-amber-400/80 flex items-center gap-0.5">
              <WarnIcon /> No HF token
            </span>
          )}
        </button>

        {settingsOpen && (
          <div className="absolute bottom-7 right-0 z-50 w-80 rounded border border-border-color bg-overlay shadow-xl p-3 flex flex-col gap-3">
            <span className="text-xs text-muted font-medium uppercase tracking-wide">
              Transcription
            </span>

            {/* ── Python environment ────────────────────────────────────────── */}
            <div className="flex flex-col gap-1.5">
              <div className="flex items-center justify-between">
                <span className="text-xs text-secondary">Python environment</span>
                {managedPythonPath && (
                  <button
                    onClick={runProbe}
                    disabled={probing}
                    className="text-xs text-muted/60 hover:text-accent transition-colors"
                  >
                    {probing ? "Checking…" : "Re-check"}
                  </button>
                )}
              </div>

              {/* No env yet — show setup button */}
              {!managedPythonPath && envChecked && envSetupStatus === "idle" && (
                <div className="rounded border border-border-color bg-surface px-2.5 py-2 flex flex-col gap-2">
                  <span className="text-xs text-muted/80 leading-relaxed">
                    No managed environment found. AdrianLM will create an isolated
                    Python environment with all required packages.
                  </span>
                  <button
                    onClick={handleSetupEnv}
                    className="self-start px-3 py-1 rounded bg-accent/20 hover:bg-accent/30 border border-accent/30 text-xs text-primary transition-colors"
                  >
                    Set Up Environment
                  </button>
                  <span className="text-xs text-muted/40 leading-relaxed">
                    Requires uv. Install with:{" "}
                    <code className="font-mono text-muted/60">
                      curl -LsSf https://astral.sh/uv/install.sh | sh
                    </code>
                  </span>
                </div>
              )}

              {/* Setup in progress */}
              {envSetupStatus === "running" && (
                <div className="rounded border border-border-color bg-surface px-2.5 py-2 flex flex-col gap-1.5">
                  <span className="text-xs text-secondary">{envSetupMessage}</span>
                  <div className="h-1 bg-overlay rounded-full overflow-hidden">
                    <div
                      className="h-full bg-accent rounded-full transition-all duration-300"
                      style={{ width: `${envSetupProgress}%` }}
                    />
                  </div>
                  <span className="text-xs text-muted/60 tabular-nums">{envSetupProgress}%</span>
                </div>
              )}

              {/* Setup error */}
              {envSetupStatus === "error" && (
                <div className="rounded border border-red-500/20 bg-red-950/20 px-2.5 py-2 flex flex-col gap-2">
                  <span className="text-xs text-red-400 whitespace-pre-wrap leading-relaxed">
                    {envSetupError}
                  </span>
                  <button
                    onClick={handleSetupEnv}
                    className="self-start text-xs text-muted/60 hover:text-accent underline transition-colors"
                  >
                    Retry
                  </button>
                </div>
              )}

              {/* Env exists — show probe results */}
              {managedPythonPath && (
                <>
                  {probe ? (
                    <div className="rounded border border-border-color bg-surface px-2 py-1.5 flex flex-col gap-0.5">
                      <div className="flex items-center gap-1.5">
                        <span className="text-xs text-primary truncate flex-1" title={probe.pythonPath}>
                          {probe.pythonPath}
                        </span>
                        <span className="text-xs px-1 py-0.5 rounded bg-accent/10 text-accent/80 shrink-0">
                          managed
                        </span>
                      </div>
                      <span className="text-xs text-muted/60">{probe.pythonVersion}</span>
                      <div className="flex gap-3 mt-0.5">
                        <span className={`text-xs ${probe.hasFasterWhisper ? "text-green-500/80" : "text-red-400/80"}`}>
                          {probe.hasFasterWhisper ? "✓" : "✗"} faster-whisper
                        </span>
                        <span className={`text-xs ${probe.hasMlxWhisper ? "text-green-500/80" : "text-amber-400/80"}`}>
                          {probe.hasMlxWhisper ? "✓" : "○"} mlx-whisper
                          {!probe.hasMlxWhisper && <span className="text-muted/40"> (faster)</span>}
                        </span>
                      </div>
                      {!probe.hasFasterWhisper && !probe.hasMlxWhisper && (
                        <span className="text-xs text-red-400 mt-0.5">
                          No backends found — try re-running setup.
                        </span>
                      )}
                    </div>
                  ) : (
                    <div className="rounded border border-border-color bg-surface px-2 py-1.5">
                      <span className="text-xs text-muted/60">Checking…</span>
                    </div>
                  )}
                </>
              )}

              {/* Optional path override (for developers / advanced users) */}
              <label className="flex flex-col gap-0.5">
                <span className="text-xs text-muted/50">Override Python path (leave blank for auto)</span>
                <input
                  type="text"
                  value={settings.pythonPath}
                  onChange={(e) => updateSettings({ pythonPath: e.target.value })}
                  placeholder="/path/to/python3"
                  className="text-xs bg-surface border border-border-color rounded px-2 py-1 text-primary outline-none focus:border-accent placeholder:text-muted/30 font-mono"
                />
              </label>
            </div>

            <div className="border-t border-border-color" />

            <label className="flex flex-col gap-1">
              <span className="text-xs text-secondary">Whisper model</span>
              <select
                value={settings.whisperModel}
                onChange={(e) => updateSettings({ whisperModel: e.target.value })}
                className="text-xs bg-surface border border-border-color rounded px-2 py-1.5 text-primary outline-none focus:border-accent"
              >
                {WHISPER_MODELS.map((m) => (
                  <option key={m} value={m}>{m}</option>
                ))}
              </select>
              <span className="text-xs text-muted/60">
                large-v3-turbo — best accuracy on Apple Silicon
              </span>
            </label>

            <label className="flex flex-col gap-1">
              <span className="text-xs text-secondary">HuggingFace token</span>
              <input
                type="password"
                value={settings.hfToken}
                onChange={(e) => updateSettings({ hfToken: e.target.value })}
                placeholder="hf_…"
                className="text-xs bg-surface border border-border-color rounded px-2 py-1.5 text-primary outline-none focus:border-accent placeholder:text-muted/40"
              />
              <span className="text-xs text-muted/60">
                Required only for speaker diarization.
              </span>
            </label>

            <label className="flex items-center justify-between gap-2">
              <div className="flex flex-col gap-0.5">
                <span className="text-xs text-secondary">Speaker diarization</span>
                {!hasToken && (
                  <span className="text-xs text-amber-400/80">Requires HF token</span>
                )}
              </div>
              <button
                onClick={() => updateSettings({ diarizeEnabled: !settings.diarizeEnabled })}
                disabled={!hasToken}
                className={`relative w-8 h-4 rounded-full transition-colors shrink-0 ${
                  settings.diarizeEnabled && hasToken
                    ? "bg-accent"
                    : "bg-overlay border border-border-color"
                } ${!hasToken ? "opacity-40 cursor-not-allowed" : "cursor-pointer"}`}
              >
                <span
                  className={`absolute top-0.5 h-3 w-3 rounded-full bg-white transition-transform ${
                    settings.diarizeEnabled && hasToken ? "translate-x-4" : "translate-x-0.5"
                  }`}
                />
              </button>
            </label>
          </div>
        )}
      </div>
    </div>
  );
}


function PulseDot() {
  return (
    <span className="relative flex h-1.5 w-1.5 shrink-0">
      <span className="animate-ping absolute inline-flex h-full w-full rounded-full bg-accent opacity-75" />
      <span className="relative inline-flex rounded-full h-1.5 w-1.5 bg-accent" />
    </span>
  );
}

function MiniBar({ progress }: { progress: number }) {
  return (
    <div className="w-14 h-1 rounded-full bg-overlay overflow-hidden shrink-0">
      <div
        className="h-full bg-accent rounded-full transition-all duration-500"
        style={{ width: `${progress}%` }}
      />
    </div>
  );
}

interface QueuePopoverProps {
  jobs: string[];
  jobProgress: Record<string, number>;
  jobStage: Record<string, string>;
  jobTranscribeStart: Record<string, number>;
  onCancel: (filePath: string) => Promise<void>;
}

function QueuePopover({ jobs, jobProgress, jobStage, jobTranscribeStart, onCancel }: QueuePopoverProps) {
  return (
    <div className="absolute bottom-7 left-0 z-50 min-w-64 max-w-xs rounded border border-border-color bg-overlay shadow-xl overflow-hidden">
      <div className="px-3 py-2 border-b border-border-color">
        <span className="text-xs text-muted font-medium uppercase tracking-wide">
          Transcription Jobs
        </span>
      </div>
      <div className="flex flex-col">
        {jobs.map((fp) => {
          const pct = jobProgress[fp] ?? 0;
          const stage = jobStage[fp] ?? "loading_model";
          const etaSecs = computeEtaSecs(pct, jobTranscribeStart[fp]);
          const name = basename(fp);
          const isLoading = stage === "loading_model";
          return (
            <div key={fp} className="flex items-center gap-2 px-3 py-2 hover:bg-hover/30">
              <span className="text-xs text-secondary truncate flex-1 min-w-0" title={fp}>
                {name}
              </span>
              {isLoading ? (
                <span className="text-xs text-muted/60 ml-auto">Loading model…</span>
              ) : (
                <>
                  <MiniBar progress={pct} />
                  <span className="text-xs text-accent tabular-nums w-7 text-right shrink-0">
                    {pct}%
                  </span>
                  <span className="text-xs text-muted/60 tabular-nums w-14 text-right shrink-0">
                    {etaSecs != null ? formatEta(etaSecs) : "—"}
                  </span>
                </>
              )}
              <button
                onClick={(e) => { e.stopPropagation(); onCancel(fp); }}
                title="Cancel"
                className="shrink-0 text-muted/40 hover:text-red-400 transition-colors"
              >
                <svg width="10" height="10" viewBox="0 0 10 10" fill="none" stroke="currentColor" strokeWidth="1.5">
                  <path d="M2 2l6 6M8 2L2 8" />
                </svg>
              </button>
            </div>
          );
        })}
      </div>
    </div>
  );
}

function KeyIcon() {
  return (
    <svg width="10" height="10" viewBox="0 0 10 10" fill="none" stroke="currentColor" strokeWidth="1.5">
      <circle cx="3.5" cy="5" r="2" />
      <path d="M5.5 5h3M7.5 5v1.5" />
    </svg>
  );
}

function WarnIcon() {
  return (
    <svg width="10" height="10" viewBox="0 0 10 10" fill="none" stroke="currentColor" strokeWidth="1.5">
      <path d="M5 1.5L9 8.5H1L5 1.5z" />
      <path d="M5 4.5v2M5 7.5v.5" />
    </svg>
  );
}
