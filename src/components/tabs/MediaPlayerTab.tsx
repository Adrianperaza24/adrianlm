import { useEffect, useRef, useState } from "react";
import { TabNode } from "flexlayout-react";
import Plyr from "plyr";
import { invoke } from "@tauri-apps/api/core";
import "plyr/dist/plyr.css";
import { useResizable } from "../../hooks/useResizable";
import { TranscriptPanel } from "./TranscriptPanel";
import { useTranscriptionStore, TranscriptionData } from "../../store/transcriptionStore";

export type MediaKind = "video" | "audio";

interface MediaServerInfo {
  port: number;
  /** Per-launch access token; the server answers 403 without it. */
  token: string;
}

// Resolved once per session — all player tabs share the same port and token.
let mediaInfoPromise: Promise<MediaServerInfo> | null = null;
function getMediaInfo(): Promise<MediaServerInfo> {
  if (!mediaInfoPromise) {
    mediaInfoPromise = invoke<MediaServerInfo>("get_media_server_info");
  }
  return mediaInfoPromise;
}

/** Build the streaming URL for a media file via the local HTTP media server. */
async function mediaUrl(filePath: string): Promise<string> {
  const { port, token } = await getMediaInfo();
  return (
    `http://localhost:${port}/media` +
    `?token=${encodeURIComponent(token)}&path=${encodeURIComponent(filePath)}`
  );
}

/** Minimum gap between position reports while playing (P1). */
const REPORT_INTERVAL_MS = 5000;

/**
 * Sends the current position to Rust (`appDataDir/playback.json`). Rust drops
 * the entry when the position is within 5 s of the end.
 */
function reportPosition(filePath: string, media: HTMLMediaElement): void {
  const seconds = media.currentTime;
  if (!Number.isFinite(seconds)) return;
  const duration = Number.isFinite(media.duration) ? media.duration : null;
  invoke("save_playback_position", { filePath, seconds, duration }).catch((e) =>
    console.warn("[MediaPlayer] could not save position:", e),
  );
}

const CONTROLS: Record<MediaKind, string[]> = {
  video: [
    "play-large",
    "play",
    "rewind",
    "fast-forward",
    "progress",
    "current-time",
    "duration",
    "mute",
    "volume",
    "settings",
    "fullscreen",
  ],
  audio: [
    "play",
    "rewind",
    "fast-forward",
    "progress",
    "current-time",
    "duration",
    "mute",
    "volume",
    "settings",
  ],
};

type PlyrOptions = NonNullable<ConstructorParameters<typeof Plyr>[1]>;

function plyrOptions(kind: MediaKind): PlyrOptions {
  return {
    speed: { selected: 1, options: [0.5, 0.75, 1, 1.25, 1.5, 2] },
    keyboard: { focused: true, global: false },
    seekTime: 10,
    controls: CONTROLS[kind],
    settings: ["speed"],
    resetOnEnd: false,
    invertTime: false,
    toggleInvert: false,
    i18n: { speed: "Speed", normal: "1×" },
  };
}

interface Props {
  node: TabNode;
  kind: MediaKind;
}

/**
 * Shared player for video and audio tabs: Plyr, media-server URL, persistent
 * resume (P1), transcript sync and seek requests from `TranscriptPanel`.
 * Video: the picture fills the tab, the transcript is a resizable strip.
 * Audio: a control bar on top, the transcript takes the remaining height.
 */
export function MediaPlayerTab({ node, kind }: Props) {
  const filePath: string = node.getConfig()?.filePath ?? "";
  const fileName = filePath.split("/").pop() ?? filePath;
  // Container ref only — the media element is created imperatively to keep it
  // outside React's reconciler and prevent attribute resets on re-render.
  const containerRef = useRef<HTMLDivElement>(null);
  const playerRef = useRef<Plyr | null>(null);
  const [loadError, setLoadError] = useState<string | null>(null);

  // Resizable transcript panel (video only) — drag handle between video and panel
  const { size: transcriptHeight, handleMouseDown } = useResizable({
    initial: 220,
    min: 80,
    max: 500,
    axis: "y",
    invert: true,
  });

  useEffect(() => {
    const container = containerRef.current;
    if (!container || !filePath) return;

    setLoadError(null);

    // src is set asynchronously after the media server info is resolved.
    const media = document.createElement(kind);
    media.setAttribute("playsinline", "");
    container.appendChild(media);

    const player = new Plyr(media, plyrOptions(kind));
    playerRef.current = player;

    mediaUrl(filePath).then((src) => {
      media.src = src;
    });

    // Fetched now, applied on the first canplay. Positions are reported only
    // after the restore step, so closing a tab before it loads never
    // overwrites a saved position with 0.
    const savedPosition = invoke<number | null>("get_playback_position", { filePath }).catch(
      () => null,
    );
    let disposed = false;
    let restoreStarted = false;
    let restored = false;
    let lastReport = 0;

    const report = () => {
      if (!restored) return;
      lastReport = Date.now();
      reportPosition(filePath, media);
    };

    const onCanPlay = () => {
      if (restoreStarted) return;
      restoreStarted = true;
      savedPosition.then((saved) => {
        if (disposed) return;
        // A reference opened this tab at a time (L8): that wins over the
        // saved position. Requests made before the player could take them
        // are still in the store.
        const req = useTranscriptionStore.getState().seekRequest;
        if (req?.filePath === filePath) {
          player.currentTime = req.time;
          useTranscriptionStore.getState().clearSeekRequest();
        } else if (saved && saved > 1) {
          player.currentTime = saved;
        }
        restored = true;
      });
    };

    const onTimeUpdate = () => {
      if (!media.paused && Date.now() - lastReport >= REPORT_INTERVAL_MS) report();
    };

    const onError = () => {
      const err = media.error;
      setLoadError(
        err ? `Media error ${err.code}: ${err.message || "could not load file"}` : "Unknown media error",
      );
    };

    player.on("canplay", onCanPlay);
    player.on("timeupdate", onTimeUpdate);
    player.on("pause", report);
    player.on("ended", report);
    player.on("error", onError);

    const rafIdRef = { current: 0 };
    const activeIdxRef = { current: -1 };

    const syncLoop = () => {
      const segs = useTranscriptionStore.getState().data[filePath]?.segments;
      if (segs?.length && player.media) {
        const t = player.media.currentTime;
        let lo = 0,
          hi = segs.length - 1,
          found = -1;
        while (lo <= hi) {
          const mid = (lo + hi) >> 1;
          if (segs[mid].end <= t) lo = mid + 1;
          else if (segs[mid].start > t) hi = mid - 1;
          else {
            found = mid;
            break;
          }
        }
        if (found !== activeIdxRef.current) {
          activeIdxRef.current = found;
          useTranscriptionStore.getState().setActiveSegment(filePath, found);
        }
      }
      rafIdRef.current = requestAnimationFrame(syncLoop);
    };
    rafIdRef.current = requestAnimationFrame(syncLoop);

    invoke<TranscriptionData>("read_transcript", { filePath })
      .then((d) => useTranscriptionStore.getState().loadTranscription(filePath, d))
      .catch(() => {}); // no companion file — panel shows empty state

    return () => {
      // Save before destroy: tab close, tab move (remount) and app reload.
      report();
      disposed = true;
      cancelAnimationFrame(rafIdRef.current);
      player.destroy();
      playerRef.current = null;
      media.remove();
    };
  }, [filePath, kind]);

  useEffect(() => {
    return useTranscriptionStore.subscribe((state) => {
      const req = state.seekRequest;
      // Before the first canplay the restore step applies it (see onCanPlay).
      if (req?.filePath === filePath && playerRef.current && playerRef.current.duration > 0) {
        playerRef.current.currentTime = req.time;
        useTranscriptionStore.getState().clearSeekRequest();
      }
    });
  }, [filePath]);

  if (loadError) {
    return (
      <div className="flex h-full w-full flex-col items-center justify-center gap-2 bg-black select-none">
        <svg width="32" height="32" viewBox="0 0 32 32" fill="none" stroke="currentColor" strokeWidth="1.5" className="text-red-500">
          <circle cx="16" cy="16" r="13" />
          <path d="M16 10v7M16 21v1" />
        </svg>
        <span className="text-sm text-red-400">Failed to load {kind}</span>
        <span className="text-xs text-muted max-w-xs text-center">{loadError}</span>
        <span className="text-xs text-muted mt-1 max-w-xs text-center break-all">{filePath}</span>
      </div>
    );
  }

  const playerStyle = { "--plyr-color-main": "var(--accent)" } as React.CSSProperties;

  if (kind === "audio") {
    return (
      <div className="flex flex-col h-full w-full bg-surface overflow-hidden">
        <div className="shrink-0 px-3 pt-2 text-xs text-secondary truncate select-none" title={filePath}>
          {fileName}
        </div>
        <div ref={containerRef} style={playerStyle} className="audio-player-tab shrink-0" />
        <TranscriptPanel filePath={filePath} style={{ flex: "1 1 0%", minHeight: 0 }} />
      </div>
    );
  }

  return (
    <div className="flex flex-col h-full w-full bg-black overflow-hidden">
      {/* Video area — fills remaining height */}
      <div ref={containerRef} style={playerStyle} className="video-player-tab flex-1 min-h-0 overflow-hidden" />
      {/* Drag handle */}
      <div
        onMouseDown={handleMouseDown}
        className="h-1 shrink-0 cursor-ns-resize bg-border-color hover:bg-accent transition-colors"
      />
      {/* Transcript panel */}
      <TranscriptPanel filePath={filePath} style={{ height: transcriptHeight }} />
    </div>
  );
}
