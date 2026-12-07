import { describe, expect, it } from "vitest";
import {
  clampPage,
  clampScale,
  fitWidthScale,
  MAX_SCALE,
  MIN_SCALE,
  PAGE_GAP,
  pageAt,
  pageTops,
  usePdfNavStore,
  zoomStep,
} from "./pdf";

describe("pdf layout helpers", () => {
  it("clamps the scale", () => {
    expect(clampScale(0.01)).toBe(MIN_SCALE);
    expect(clampScale(99)).toBe(MAX_SCALE);
    expect(clampScale(1.3)).toBe(1.3);
  });

  it("steps the zoom between fixed values", () => {
    expect(zoomStep(1, 1)).toBe(1.1);
    expect(zoomStep(1, -1)).toBe(0.9);
    expect(zoomStep(1.17, 1)).toBe(1.25);
    expect(zoomStep(1.17, -1)).toBe(1.1);
    expect(zoomStep(MAX_SCALE, 1)).toBe(MAX_SCALE);
    expect(zoomStep(MIN_SCALE, -1)).toBe(MIN_SCALE);
  });

  it("fits the widest page to the view", () => {
    expect(fitWidthScale(600, 600 + 2 * PAGE_GAP)).toBe(1);
    expect(fitWidthScale(600, 1200 + 2 * PAGE_GAP)).toBe(2);
    expect(fitWidthScale(0, 800)).toBe(1);
    expect(fitWidthScale(600, 0)).toBe(1);
    expect(fitWidthScale(600, 10)).toBe(MIN_SCALE);
  });

  it("clamps page numbers", () => {
    expect(clampPage(0, 10)).toBe(1);
    expect(clampPage(11, 10)).toBe(10);
    expect(clampPage(3.6, 10)).toBe(4);
    expect(clampPage(NaN, 10)).toBe(1);
    expect(clampPage(3, 0)).toBe(1);
  });

  it("lays out pages and finds the page in view", () => {
    const tops = pageTops([100, 200, 100], 2);
    expect(tops).toEqual([PAGE_GAP, PAGE_GAP + 200 + PAGE_GAP, PAGE_GAP + 200 + PAGE_GAP + 400 + PAGE_GAP]);
    // The page is the one a third of the way down the view.
    expect(pageAt(tops, 0, 300)).toBe(1);
    expect(pageAt(tops, 150, 300)).toBe(2);
    expect(pageAt(tops, 600, 300)).toBe(3);
    expect(pageAt(tops, 10_000, 300)).toBe(3);
    expect(pageAt([], 0, 300)).toBe(1);
  });
});

describe("usePdfNavStore", () => {
  it("holds one page request until cleared", () => {
    usePdfNavStore.getState().requestPage("/ws/a.pdf", 7);
    expect(usePdfNavStore.getState().pageRequest).toEqual({ path: "/ws/a.pdf", page: 7 });
    usePdfNavStore.getState().clearPageRequest();
    expect(usePdfNavStore.getState().pageRequest).toBeNull();
  });
});
