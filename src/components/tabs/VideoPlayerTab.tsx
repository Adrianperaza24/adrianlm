import { useEffect, useRef, useState } from "react";
import { TabNode } from "flexlayout-react";
import Plyr from "plyr";
import { invoke } from "@tauri-apps/api/core";
import "plyr/dist/plyr.css";
import { useResizable } from "../../hooks/useResizable";
import { TranscriptPanel } from "./TranscriptPanel";
import {
  useTranscriptionStore,
  TranscriptionData,
} from "../../store/transcriptionStore";

interface MediaServerInfo {
  port: number;
  /** Per-launch access token; the server answers 403 without it. */
  token: string;
}

// Resolved once per session — all VideoPlayerTab instances share the same
// port and token.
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

interface Props {
  node: TabNode;
}

// Session-level position memory — keyed by absolute file path
const savedPositions = new Map<string, number>();

const PLYR_OPTIONS = {
  speed: { selected: 1, options: [0.5, 0.75, 1, 1.25, 1.5, 2] },
  keyboard: { focused: true, global: false },
  seekTime: 10,
  controls: [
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
  settings: ["speed"],
  resetOnEnd: false,
  invertTime: false,
  toggleInvert: false,
  i18n: { speed: "Speed", normal: "1×" },
} as const;

export function VideoPlayerTab({ node }: Props) {
  const filePath: string = node.getConfig()?.filePath ?? "";
  // Container ref only — the <video> element is created imperatively to keep it
  // outside React's reconciler and prevent attribute resets on re-render.
  const containerRef = useRef<HTMLDivElement>(null);
  const playerRef = useRef<Plyr | null>(null);
  const [loadError, setLoadError] = useState<string | null>(null);

  // Resizable transcript panel — drag handle between video and panel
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

    // Create the <video> element outside React's control.
    // src is set asynchronously after the media server port is resolved.
    const video = document.createElement("video");
    video.setAttribute("playsinline", "");
    container.appendChild(video);

    const player = new Plyr(video, PLYR_OPTIONS);
    playerRef.current = player;

    // Resolve media server URL and assign — happens within the same microtask
    // tick on warm calls (port and token are cached after first resolution).
    mediaUrl(filePath).then((src) => { video.src = src; });

    let hasRestored = false;

    const onCanPlay = () => {
      if (hasRestored) return;
      const saved = savedPositions.get(filePath);
      if (saved && saved > 1) player.currentTime = saved;
      hasRestored = true;
    };

    const onPause = () => {
      if (player.currentTime > 0) savedPositions.set(filePath, player.currentTime);
    };

    const onEnded = () => savedPositions.delete(filePath);

    const onError = () => {
      const err = (video as HTMLVideoElement).error;
      setLoadError(
        err
          ? `Media error ${err.code}: ${err.message || "could not load file"}`
          : "Unknown media error",
      );
    };

    player.on("canplay", onCanPlay);
    player.on("pause", onPause);
    player.on("ended", onEnded);
    player.on("error", onError);

    const rafIdRef = { current: 0 };
    const activeIdxRef = { current: -1 };

    const syncLoop = () => {
      const segs = useTranscriptionStore.getState().data[filePath]?.segments;
      if (segs?.length && player.media) {
        const t = player.media.currentTime;
        let lo = 0, hi = segs.length - 1, found = -1;
        while (lo <= hi) {
          const mid = (lo + hi) >> 1;
          if (segs[mid].end <= t) lo = mid + 1;
          else if (segs[mid].start > t) hi = mid - 1;
          else { found = mid; break; }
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
      cancelAnimationFrame(rafIdRef.current);
      if (player.currentTime > 0) savedPositions.set(filePath, player.currentTime);
      player.destroy();
      playerRef.current = null;
      video.remove();
    };
  }, [filePath]);

  useEffect(() => {
    return useTranscriptionStore.subscribe((state) => {
      const req = state.seekRequest;
      if (req?.filePath === filePath && playerRef.current) {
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
        <span className="text-sm text-red-400">Failed to load video</span>
        <span className="text-xs text-muted max-w-xs text-center">{loadError}</span>
        <span className="text-xs text-muted mt-1 max-w-xs text-center break-all">{filePath}</span>
      </div>
    );
  }

  return (
    <div className="flex flex-col h-full w-full bg-black overflow-hidden">
      {/* Video area — fills remaining height */}
      <div
        ref={containerRef}
        style={{ "--plyr-color-main": "var(--accent)" } as React.CSSProperties}
        className="video-player-tab flex-1 min-h-0 overflow-hidden"
      />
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
