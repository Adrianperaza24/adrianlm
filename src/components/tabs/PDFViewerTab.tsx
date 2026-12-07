import { memo, useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import type { TabNode } from "flexlayout-react";
import {
  clampPage,
  fitWidthScale,
  openPdf,
  PAGE_GAP,
  pageAt,
  pageTops,
  pdfjsLib,
  usePdfNavStore,
  zoomStep,
  type PDFDocumentProxy,
} from "../../lib/pdf";
import { patchTabConfig } from "../../lib/assistantActions";
import "./pdfTextLayer.css";

/**
 * PDF reader (N1): continuous scroll, pages rendered only near the view
 * (canvas + selectable text layer), zoom and fit-to-width, page number and
 * go-to-page. The page is kept in the tab config; links can open a page
 * (`usePdfNavStore`). The root is a context source, so selected text can be
 * attached in the assistant (L4).
 */

interface Size {
  w: number;
  h: number;
}

const btn =
  "rounded px-1.5 py-0.5 text-xs text-secondary hover:bg-hover hover:text-primary disabled:opacity-40 disabled:hover:bg-transparent";

/** One page: a sized placeholder that renders while near the view. */
const PdfPage = memo(function PdfPage({
  doc,
  n,
  size,
  scale,
  visible,
}: {
  doc: PDFDocumentProxy;
  n: number;
  size: Size;
  scale: number;
  visible: boolean;
}) {
  const canvasRef = useRef<HTMLCanvasElement>(null);
  const textRef = useRef<HTMLDivElement>(null);
  const width = Math.floor(size.w * scale);
  const height = Math.floor(size.h * scale);

  useEffect(() => {
    if (!visible) return;
    let cancelled = false;
    let task: { cancel: () => void; promise: Promise<unknown> } | null = null;
    let textLayer: { cancel: () => void } | null = null;
    (async () => {
      const page = await doc.getPage(n);
      if (cancelled) return;
      const viewport = page.getViewport({ scale });
      const canvas = canvasRef.current;
      if (!canvas) return;
      const dpr = window.devicePixelRatio || 1;
      canvas.width = Math.floor(viewport.width * dpr);
      canvas.height = Math.floor(viewport.height * dpr);
      task = page.render({ canvas, viewport, transform: dpr !== 1 ? [dpr, 0, 0, dpr, 0, 0] : undefined });
      const text = textRef.current;
      if (text) {
        text.replaceChildren();
        const lib = await pdfjsLib();
        if (cancelled) return;
        const tl = new lib.TextLayer({ textContentSource: page.streamTextContent(), container: text, viewport });
        textLayer = tl;
        tl.render().catch(() => {});
      }
      await task.promise.catch(() => {});
    })().catch(() => {});
    return () => {
      cancelled = true;
      task?.cancel();
      textLayer?.cancel();
    };
  }, [doc, n, scale, visible]);

  return (
    <div
      data-page={n}
      className="pdf-page relative mx-auto bg-white shadow-md"
      style={{ width, height, marginBottom: PAGE_GAP, ["--scale-factor" as string]: scale }}
    >
      {visible && (
        <>
          <canvas ref={canvasRef} className="absolute inset-0" style={{ width, height }} />
          <div ref={textRef} className="textLayer" />
        </>
      )}
    </div>
  );
});

export function PDFViewerTab({ node }: { node: TabNode }) {
  const cfg = (node.getConfig() ?? {}) as { filePath?: string; page?: number; zoom?: number | "width" };
  const filePath = cfg.filePath ?? "";
  const fileName = filePath.split("/").pop() ?? filePath;

  const [doc, setDoc] = useState<PDFDocumentProxy | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [sizes, setSizes] = useState<Size[]>([]);
  const [zoom, setZoom] = useState<number | "width">(cfg.zoom ?? "width");
  const [viewWidth, setViewWidth] = useState(0);
  const [page, setPage] = useState(1);
  const [pageInput, setPageInput] = useState("1");
  const [visible, setVisible] = useState<Set<number>>(new Set());
  const scrollRef = useRef<HTMLDivElement>(null);
  const pendingPage = useRef<number | null>(cfg.page ?? null);

  // Load the document and the page sizes (first page's size until known).
  useEffect(() => {
    if (!filePath) return;
    let live = true;
    let opened: PDFDocumentProxy | null = null;
    setDoc(null);
    setError(null);
    openPdf(filePath)
      .then(async (d) => {
        opened = d;
        if (!live) return void d.loadingTask.destroy();
        const first = (await d.getPage(1)).getViewport({ scale: 1 });
        if (!live) return;
        const all: Size[] = Array.from({ length: d.numPages }, () => ({ w: first.width, h: first.height }));
        setSizes(all);
        setDoc(d);
        for (let i = 2; i <= d.numPages && live; i += 32) {
          const batch = await Promise.all(
            Array.from({ length: Math.min(32, d.numPages - i + 1) }, (_, j) => d.getPage(i + j).then((p) => p.getViewport({ scale: 1 }))),
          );
          if (!live) return;
          if (batch.some((v, j) => v.width !== all[i + j - 1].w || v.height !== all[i + j - 1].h)) {
            batch.forEach((v, j) => (all[i + j - 1] = { w: v.width, h: v.height }));
            setSizes([...all]);
          }
        }
      })
      .catch((e: unknown) => live && setError(e instanceof Error ? e.message : String(e)));
    return () => {
      live = false;
      void opened?.loadingTask.destroy();
    };
  }, [filePath]);

  // Width of the view, for fit-to-width.
  useLayoutEffect(() => {
    const el = scrollRef.current;
    if (!el) return;
    const ro = new ResizeObserver(() => setViewWidth(el.clientWidth));
    ro.observe(el);
    setViewWidth(el.clientWidth);
    return () => ro.disconnect();
  }, [doc]);

  const widest = useMemo(() => sizes.reduce((m, s) => Math.max(m, s.w), 0), [sizes]);
  const scale = zoom === "width" ? fitWidthScale(widest, viewWidth) : zoom;
  const heights = useMemo(() => sizes.map((s) => s.h), [sizes]);
  const tops = useMemo(() => pageTops(heights, scale), [heights, scale]);
  const count = sizes.length;

  const scrollToPage = useCallback(
    (p: number, offset = 0) => {
      const el = scrollRef.current;
      if (!el || !tops.length) return;
      const n = clampPage(p, tops.length);
      el.scrollTop = tops[n - 1] - PAGE_GAP + offset;
      setPage(n);
      setPageInput(String(n));
    },
    [tops],
  );

  // Keep the page in view across zoom changes; apply a pending page once laid out.
  const anchor = useRef<{ page: number; frac: number } | null>(null);
  useLayoutEffect(() => {
    if (!doc || !tops.length) return;
    if (pendingPage.current !== null) {
      scrollToPage(pendingPage.current);
      pendingPage.current = null;
    } else if (anchor.current) {
      const { page: p, frac } = anchor.current;
      scrollToPage(p, frac * Math.floor(heights[p - 1] * scale));
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [doc, scale]);

  const onScroll = () => {
    const el = scrollRef.current;
    if (!el || !tops.length) return;
    const p = pageAt(tops, el.scrollTop, el.clientHeight);
    const ph = Math.max(1, Math.floor(heights[p - 1] * scale));
    anchor.current = { page: p, frac: Math.max(0, (el.scrollTop - tops[p - 1] + PAGE_GAP) / ph) };
    if (p !== page) {
      setPage(p);
      setPageInput(String(p));
    }
  };

  // Pages near the view are rendered.
  useEffect(() => {
    const root = scrollRef.current;
    if (!root || !doc) return;
    const io = new IntersectionObserver(
      (entries) =>
        setVisible((prev) => {
          const next = new Set(prev);
          for (const e of entries) {
            const n = Number((e.target as HTMLElement).dataset.page);
            if (e.isIntersecting) next.add(n);
            else next.delete(n);
          }
          return next;
        }),
      { root, rootMargin: "100% 0px" },
    );
    root.querySelectorAll(".pdf-page").forEach((el) => io.observe(el));
    return () => io.disconnect();
  }, [doc, count]);

  // Remember page and zoom in the tab (restored on restart).
  useEffect(() => {
    if (!doc) return;
    const t = setTimeout(() => {
      const c = (node.getConfig() ?? {}) as { page?: number; zoom?: unknown };
      if (c.page !== page || c.zoom !== zoom) patchTabConfig(node, { page, zoom });
    }, 800);
    return () => clearTimeout(t);
  }, [doc, page, zoom, node]);

  // Links (R7): open at a page.
  useEffect(() => {
    const take = (req: { path: string; page: number } | null) => {
      if (!req || req.path !== filePath) return;
      usePdfNavStore.getState().clearPageRequest();
      if (doc && tops.length) scrollToPage(req.page);
      else pendingPage.current = req.page;
    };
    take(usePdfNavStore.getState().pageRequest);
    return usePdfNavStore.subscribe((s) => take(s.pageRequest));
  }, [filePath, doc, tops, scrollToPage]);

  const setScale = (z: number | "width") => {
    setZoom(z);
  };

  if (error) {
    return (
      <div className="flex h-full flex-col items-center justify-center gap-1 p-4 text-center">
        <span className="text-sm text-secondary">{fileName}</span>
        <span role="alert" className="text-xs text-red-400">Could not open the PDF: {error}</span>
      </div>
    );
  }

  return (
    <div className="flex h-full flex-col bg-surface text-primary">
      <div className="flex items-center gap-1 border-b border-subtle px-2 py-1 text-xs">
        <button type="button" className={btn} disabled={!doc || page <= 1} onClick={() => scrollToPage(page - 1)} title="Previous page">
          ‹
        </button>
        <form
          onSubmit={(e) => {
            e.preventDefault();
            scrollToPage(Number(pageInput));
          }}
        >
          <input
            aria-label="Page"
            className="w-10 rounded border border-subtle bg-hover px-1 py-0.5 text-center text-xs focus:border-accent focus:outline-none"
            value={pageInput}
            disabled={!doc}
            onChange={(e) => setPageInput(e.target.value.replace(/[^\d]/g, ""))}
            onBlur={() => setPageInput(String(page))}
          />
        </form>
        <span className="text-muted">/ {count || "…"}</span>
        <button type="button" className={btn} disabled={!doc || page >= count} onClick={() => scrollToPage(page + 1)} title="Next page">
          ›
        </button>
        <span className="mx-1 h-4 w-px bg-subtle" />
        <button type="button" className={btn} disabled={!doc} onClick={() => setScale(zoomStep(scale, -1))} title="Zoom out">
          −
        </button>
        <span className="w-10 text-center text-muted">{Math.round(scale * 100)}%</span>
        <button type="button" className={btn} disabled={!doc} onClick={() => setScale(zoomStep(scale, 1))} title="Zoom in">
          +
        </button>
        <button type="button" className={`${btn} ${zoom === "width" ? "text-accent" : ""}`} disabled={!doc} onClick={() => setScale("width")}>
          Fit width
        </button>
        <span className="ml-auto truncate text-muted" title={filePath}>
          {fileName}
        </span>
      </div>
      <div
        ref={scrollRef}
        data-context-source={filePath}
        className="relative flex-1 overflow-auto bg-overlay"
        style={{ paddingTop: PAGE_GAP }}
        onScroll={onScroll}
      >
        {!doc ? (
          <div className="flex h-full items-center justify-center text-xs text-muted">Opening {fileName}…</div>
        ) : (
          sizes.map((s, i) => <PdfPage key={i + 1} doc={doc} n={i + 1} size={s} scale={scale} visible={visible.has(i + 1)} />)
        )}
      </div>
    </div>
  );
}
