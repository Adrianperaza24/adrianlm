declare module "plyr" {
  interface PlyrOptions {
    speed?: { selected: number; options: readonly number[] };
    keyboard?: { focused: boolean; global: boolean };
    seekTime?: number;
    controls?: readonly string[];
    settings?: readonly string[];
    resetOnEnd?: boolean;
    invertTime?: boolean;
    toggleInvert?: boolean;
    i18n?: Record<string, string>;
  }

  type PlyrEventName =
    | "ready"
    | "play"
    | "playing"
    | "pause"
    | "ended"
    | "timeupdate"
    | "canplay"
    | "seeking"
    | "seeked"
    | "volumechange"
    | "error"
    | string;

  class Plyr {
    constructor(
      target: HTMLElement | string,
      options?: PlyrOptions,
    );
    currentTime: number;
    volume: number;
    muted: boolean;
    speed: number;
    readonly playing: boolean;
    readonly paused: boolean;
    readonly ended: boolean;
    readonly duration: number;
    readonly buffered: number;
    readonly media: HTMLVideoElement;
    on(event: PlyrEventName, callback: (event: CustomEvent) => void): void;
    off(event: PlyrEventName, callback: (event: CustomEvent) => void): void;
    play(): Promise<void>;
    pause(): void;
    stop(): void;
    destroy(): void;
  }

  export default Plyr;
}

declare module "plyr/dist/plyr.css" {}
