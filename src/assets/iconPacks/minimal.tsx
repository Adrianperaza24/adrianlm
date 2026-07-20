import type { IconPack, IconProps } from "./index";

// All icons use currentColor — inherits theme text color

const Folder = ({ size = 14 }: IconProps) => (
  <svg width={size} height={size} viewBox="0 0 14 14" fill="none" stroke="currentColor" strokeWidth="1.2">
    <path d="M1.5 5.5h11v5a.5.5 0 0 1-.5.5h-10a.5.5 0 0 1-.5-.5v-5z" />
    <path d="M1.5 5.5V4.5a.5.5 0 0 1 .5-.5h3l1.5 1.5H1.5z" />
  </svg>
);

const FolderOpen = ({ size = 14 }: IconProps) => (
  <svg width={size} height={size} viewBox="0 0 14 14" fill="none" stroke="currentColor" strokeWidth="1.2">
    <path d="M1.5 5.5h11l-1.5 6h-9l-0.5-6z" />
    <path d="M1.5 5.5V4.5a.5.5 0 0 1 .5-.5h3l1.5 1.5H1.5z" />
  </svg>
);

const Md = ({ size = 14 }: IconProps) => (
  <svg width={size} height={size} viewBox="0 0 14 14" fill="none" stroke="currentColor" strokeWidth="1.1">
    <rect x="2" y="1.5" width="10" height="11" rx=".5" />
    <line x1="4" y1="5" x2="10" y2="5" strokeLinecap="round" />
    <line x1="4" y1="7" x2="10" y2="7" strokeLinecap="round" />
    <line x1="4" y1="9" x2="8" y2="9" strokeLinecap="round" />
  </svg>
);

const Excalidraw = ({ size = 14 }: IconProps) => (
  <svg width={size} height={size} viewBox="0 0 14 14" fill="none" stroke="currentColor" strokeWidth="1.2">
    <rect x="1.5" y="1.5" width="11" height="11" rx="1" />
    <polyline points="3,11 7,4 11,9" strokeLinecap="round" strokeLinejoin="round" />
  </svg>
);

const Mp4 = ({ size = 14 }: IconProps) => (
  <svg width={size} height={size} viewBox="0 0 14 14" fill="none" stroke="currentColor" strokeWidth="1.2">
    <rect x="1.5" y="2.5" width="11" height="9" rx=".75" />
    <path d="M5.5 4.5l4 2.5-4 2.5V4.5z" strokeLinejoin="round" />
  </svg>
);

const Mp3 = ({ size = 14 }: IconProps) => (
  <svg width={size} height={size} viewBox="0 0 14 14" fill="none" stroke="currentColor" strokeWidth="1.2">
    <circle cx="4.5" cy="10" r="2" />
    <line x1="6.5" y1="10" x2="6.5" y2="4" strokeLinecap="round" />
    <line x1="6.5" y1="4" x2="11" y2="5" strokeLinecap="round" />
    <line x1="11" y1="5" x2="11" y2="7.5" strokeLinecap="round" />
  </svg>
);

const Wav = ({ size = 14 }: IconProps) => (
  <svg width={size} height={size} viewBox="0 0 14 14" fill="none" stroke="currentColor" strokeWidth="1.2">
    <line x1="2" y1="7" x2="2" y2="7" strokeLinecap="round" />
    <line x1="4" y1="5" x2="4" y2="9" strokeLinecap="round" />
    <line x1="6" y1="3" x2="6" y2="11" strokeLinecap="round" />
    <line x1="8" y1="5" x2="8" y2="9" strokeLinecap="round" />
    <line x1="10" y1="3" x2="10" y2="11" strokeLinecap="round" />
    <line x1="12" y1="5" x2="12" y2="9" strokeLinecap="round" />
  </svg>
);

const Pdf = ({ size = 14 }: IconProps) => (
  <svg width={size} height={size} viewBox="0 0 14 14" fill="none" stroke="currentColor" strokeWidth="1.1">
    <path d="M2 1.5h7l3 3v8a.5.5 0 0 1-.5.5H2a.5.5 0 0 1-.5-.5v-11A.5.5 0 0 1 2 1.5z" />
    <path d="M9 1.5V4.5h3" strokeLinecap="round" strokeLinejoin="round" />
  </svg>
);

const Default = ({ size = 14 }: IconProps) => (
  <svg width={size} height={size} viewBox="0 0 14 14" fill="none" stroke="currentColor" strokeWidth="1.1">
    <path d="M2 1.5h7l3 3v8a.5.5 0 0 1-.5.5H2a.5.5 0 0 1-.5-.5v-11A.5.5 0 0 1 2 1.5z" />
    <path d="M9 1.5V4.5h3" strokeLinecap="round" strokeLinejoin="round" />
  </svg>
);

export const minimalPack: IconPack = {
  id: "minimal",
  name: "Minimal",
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
