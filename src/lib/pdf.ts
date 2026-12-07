import { invoke } from "@tauri-apps/api/core";
import { create } from "zustand";
import type { PDFDocumentProxy } from "pdfjs-dist/legacy/build/pdf.mjs";

/**
 * PDF reader (N1). Rust checks the path and hands over the bytes
 * (`pdf_read`); pdf.js (legacy build, loaded on first use) renders in a
 * worker. CMaps, standard fonts, ICC profiles and wasm decoders are served
 * under `/pdfjs/` (see `vite.config.ts`).
 */

export type { PDFDocumentProxy };

let pdfjs: Promise<typeof import("pdfjs-dist/legacy/build/pdf.mjs")> | null = null;

function loadPdfjs() {
  pdfjs ??= (async () => {
    const [lib, worker] = await Promise.all([
      import("pdfjs-dist/legacy/build/pdf.mjs"),
      import("pdfjs-dist/legacy/build/pdf.worker.min.mjs?url"),
    ]);
    lib.GlobalWorkerOptions.workerSrc = worker.default;
    return lib;
  })();
  return pdfjs;
}

/** The pdf.js module (for TextLayer and friends). */
export function pdfjsLib() {
  return loadPdfjs();
}

/** Open a workspace PDF. The caller destroys it when done (`doc.loadingTask.destroy()`). */
export async function openPdf(path: string): Promise<PDFDocumentProxy> {
  const [lib, bytes] = await Promise.all([loadPdfjs(), invoke<ArrayBuffer>("pdf_read", { path })]);
  return lib.getDocument({
    data: new Uint8Array(bytes),
    cMapUrl: "/pdfjs/cmaps/",
    cMapPacked: true,
    standardFontDataUrl: "/pdfjs/standard_fonts/",
    wasmUrl: "/pdfjs/wasm/",
    iccUrl: "/pdfjs/iccs/",
    enableXfa: false,
  }).promise;
}

// --- Layout helpers (pure) ---------------------------------------------------

export const MIN_SCALE = 0.25;
export const MAX_SCALE = 5;
/** Zoom steps for +/−. */
export const ZOOM_STEPS = [0.25, 0.33, 0.5, 0.67, 0.75, 0.8, 0.9, 1, 1.1, 1.25, 1.5, 1.75, 2, 2.5, 3, 4, 5];
/** Space between pages and around them, in CSS pixels. */
export const PAGE_GAP = 12;

export function clampScale(s: number): number {
  return Math.min(MAX_SCALE, Math.max(MIN_SCALE, s));
}

/** Next zoom step above (dir 1) or below (dir -1) `scale`. */
export function zoomStep(scale: number, dir: 1 | -1): number {
  if (dir > 0) return ZOOM_STEPS.find((z) => z > scale + 1e-6) ?? MAX_SCALE;
  return [...ZOOM_STEPS].reverse().find((z) => z < scale - 1e-6) ?? MIN_SCALE;
}

/** Scale at which the widest page fills `containerWidth`. */
export function fitWidthScale(widestPage: number, containerWidth: number): number {
  if (widestPage <= 0 || containerWidth <= 0) return 1;
  return clampScale((containerWidth - 2 * PAGE_GAP) / widestPage);
}

export function clampPage(page: number, count: number): number {
  if (!Number.isFinite(page) || count <= 0) return 1;
  return Math.min(count, Math.max(1, Math.round(page)));
}

/** Top offset of each page (unscaled heights × scale, with gaps). */
export function pageTops(heights: number[], scale: number): number[] {
  const tops: number[] = [];
  let y = PAGE_GAP;
  for (const h of heights) {
    tops.push(y);
    y += Math.floor(h * scale) + PAGE_GAP;
  }
  return tops;
}

/**
 * The page shown at `scrollTop` (1-based): the last page whose top is
 * above a point a third of the way down the view.
 */
export function pageAt(tops: number[], scrollTop: number, viewHeight: number): number {
  const y = scrollTop + viewHeight / 3;
  let lo = 0;
  let hi = tops.length - 1;
  while (lo < hi) {
    const mid = (lo + hi + 1) >> 1;
    if (tops[mid] <= y) lo = mid;
    else hi = mid - 1;
  }
  return tops.length ? lo + 1 : 1;
}

// --- Open at a page (links, R7) ----------------------------------------------

interface PdfNavStore {
  /** A request to show `page` of the PDF at `path` (absolute). */
  pageRequest: { path: string; page: number } | null;
  requestPage: (path: string, page: number) => void;
  clearPageRequest: () => void;
}

export const usePdfNavStore = create<PdfNavStore>((set) => ({
  pageRequest: null,
  requestPage: (path, page) => set({ pageRequest: { path, page } }),
  clearPageRequest: () => set({ pageRequest: null }),
}));
