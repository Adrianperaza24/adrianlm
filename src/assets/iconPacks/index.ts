import type { FC } from "react";

export interface IconProps {
  size?: number;
  className?: string;
}

export type IconComponent = FC<IconProps>;

export interface IconPack {
  id: string;
  name: string;
  icons: {
    folder: IconComponent;
    folderOpen: IconComponent;
    md: IconComponent;
    excalidraw: IconComponent;
    mp4: IconComponent;
    mp3: IconComponent;
    wav: IconComponent;
    pdf: IconComponent;
    default: IconComponent;
  };
}

// Extension → icon key mapping (shared across packs)
export const EXT_ICON_MAP: Record<string, keyof IconPack["icons"]> = {
  md: "md",
  excalidraw: "excalidraw",
  mp4: "mp4",
  mp3: "mp3",
  wav: "wav",
  // No dedicated icons: use the music-note audio icon.
  m4a: "mp3",
  flac: "mp3",
  ogg: "mp3",
  pdf: "pdf",
};

import { defaultPack } from "./default";
import { minimalPack } from "./minimal";

export const ICON_PACKS: IconPack[] = [defaultPack, minimalPack];

export const ICON_PACK_MAP: Record<string, IconPack> = Object.fromEntries(
  ICON_PACKS.map((p) => [p.id, p]),
);
