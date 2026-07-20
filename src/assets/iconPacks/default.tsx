import type { IconPack, IconProps } from "./index";

// Folder (closed) — blue-tinted folder tab shape
const Folder = ({ size = 14 }: IconProps) => (
  <svg width={size} height={size} viewBox="0 0 14 14" fill="none">
    <path d="M1 5.5h12v5a.5.5 0 0 1-.5.5h-11A.5.5 0 0 1 1 10.5V5.5z" fill="#7ac4f7" />
    <path d="M1 5.5V4.5A.5.5 0 0 1 1.5 4H5l1.5 1.5H1z" fill="#5aaee0" />
  </svg>
);

// Folder (open) — lighter fill with open-top cue
const FolderOpen = ({ size = 14 }: IconProps) => (
  <svg width={size} height={size} viewBox="0 0 14 14" fill="none">
    <path d="M1 5.5h12v5a.5.5 0 0 1-.5.5h-11A.5.5 0 0 1 1 10.5V5.5z" fill="#a8d8f8" />
    <path d="M1 5.5V4.5A.5.5 0 0 1 1.5 4H5l1.5 1.5H1z" fill="#7ac4f7" />
  </svg>
);

// Markdown — document with text lines
const Md = ({ size = 14 }: IconProps) => (
  <svg width={size} height={size} viewBox="0 0 14 14" fill="none">
    <rect x="2" y="1.5" width="10" height="11" rx=".5" fill="#519aba" opacity="0.25" />
    <rect x="2" y="1.5" width="10" height="11" rx=".5" stroke="#519aba" strokeWidth="1" />
    <line x1="4" y1="5" x2="10" y2="5" stroke="#519aba" strokeWidth="1" strokeLinecap="round" />
    <line x1="4" y1="7" x2="10" y2="7" stroke="#519aba" strokeWidth="1" strokeLinecap="round" />
    <line x1="4" y1="9" x2="8" y2="9" stroke="#519aba" strokeWidth="1" strokeLinecap="round" />
  </svg>
);

// Excalidraw — pencil/canvas icon
const Excalidraw = ({ size = 14 }: IconProps) => (
  <svg width={size} height={size} viewBox="0 0 14 14" fill="none">
    <rect x="1.5" y="1.5" width="11" height="11" rx="1" stroke="#c678dd" strokeWidth="1" fill="#c678dd" fillOpacity="0.15" />
    <line x1="3" y1="11" x2="7" y2="4" stroke="#c678dd" strokeWidth="1.2" strokeLinecap="round" />
    <line x1="7" y1="4" x2="11" y2="9" stroke="#c678dd" strokeWidth="1.2" strokeLinecap="round" />
    <line x1="3" y1="11" x2="11" y2="9" stroke="#c678dd" strokeWidth="1.2" strokeLinecap="round" />
  </svg>
);

// MP4 — video frame with play triangle
const Mp4 = ({ size = 14 }: IconProps) => (
  <svg width={size} height={size} viewBox="0 0 14 14" fill="none">
    <rect x="1.5" y="2.5" width="11" height="9" rx=".75" fill="#e5c07b" fillOpacity="0.2" stroke="#e5c07b" strokeWidth="1" />
    <path d="M5.5 4.5l4.5 2.5-4.5 2.5V4.5z" fill="#e5c07b" />
  </svg>
);

// MP3 — music note
const Mp3 = ({ size = 14 }: IconProps) => (
  <svg width={size} height={size} viewBox="0 0 14 14" fill="none">
    <circle cx="4.5" cy="10" r="2" fill="#e5c07b" fillOpacity="0.3" stroke="#e5c07b" strokeWidth="1" />
    <line x1="6.5" y1="10" x2="6.5" y2="4" stroke="#e5c07b" strokeWidth="1" strokeLinecap="round" />
    <line x1="6.5" y1="4" x2="11" y2="5" stroke="#e5c07b" strokeWidth="1" strokeLinecap="round" />
    <line x1="11" y1="5" x2="11" y2="7.5" stroke="#e5c07b" strokeWidth="1" strokeLinecap="round" />
  </svg>
);

// WAV — audio waveform
const Wav = ({ size = 14 }: IconProps) => (
  <svg width={size} height={size} viewBox="0 0 14 14" fill="none">
    <line x1="1.5" y1="7" x2="1.5" y2="7" stroke="#e5c07b" strokeWidth="1.2" strokeLinecap="round" />
    <line x1="3.5" y1="5" x2="3.5" y2="9" stroke="#e5c07b" strokeWidth="1.2" strokeLinecap="round" />
    <line x1="5.5" y1="3" x2="5.5" y2="11" stroke="#e5c07b" strokeWidth="1.2" strokeLinecap="round" />
    <line x1="7.5" y1="5" x2="7.5" y2="9" stroke="#e5c07b" strokeWidth="1.2" strokeLinecap="round" />
    <line x1="9.5" y1="3" x2="9.5" y2="11" stroke="#e5c07b" strokeWidth="1.2" strokeLinecap="round" />
    <line x1="11.5" y1="5" x2="11.5" y2="9" stroke="#e5c07b" strokeWidth="1.2" strokeLinecap="round" />
    <line x1="13" y1="7" x2="13" y2="7" stroke="#e5c07b" strokeWidth="1.2" strokeLinecap="round" />
  </svg>
);

// PDF — document with red folded corner
const Pdf = ({ size = 14 }: IconProps) => (
  <svg width={size} height={size} viewBox="0 0 14 14" fill="none">
    <path d="M2 1.5h7l3 3v8a.5.5 0 0 1-.5.5H2a.5.5 0 0 1-.5-.5v-11A.5.5 0 0 1 2 1.5z" fill="#e06c75" fillOpacity="0.2" stroke="#e06c75" strokeWidth="1" />
    <path d="M9 1.5V4.5h3" stroke="#e06c75" strokeWidth="1" strokeLinecap="round" strokeLinejoin="round" />
    <line x1="4" y1="7" x2="10" y2="7" stroke="#e06c75" strokeWidth="1" strokeLinecap="round" />
    <line x1="4" y1="9" x2="10" y2="9" stroke="#e06c75" strokeWidth="1" strokeLinecap="round" />
  </svg>
);

// Default — plain document
const Default = ({ size = 14 }: IconProps) => (
  <svg width={size} height={size} viewBox="0 0 14 14" fill="none">
    <path d="M2 1.5h7l3 3v8a.5.5 0 0 1-.5.5H2a.5.5 0 0 1-.5-.5v-11A.5.5 0 0 1 2 1.5z" stroke="currentColor" strokeWidth="1" opacity="0.5" />
    <path d="M9 1.5V4.5h3" stroke="currentColor" strokeWidth="1" strokeLinecap="round" strokeLinejoin="round" opacity="0.5" />
  </svg>
);

export const defaultPack: IconPack = {
  id: "default",
  name: "Default",
  icons: {
    folder: Folder,
    folderOpen: FolderOpen,
    md: Md,
    excalidraw: Excalidraw,
    mp4: Mp4,
    mp3: Mp3,
    wav: Wav,
    pdf: Pdf,
    default: Default,
  },
};
