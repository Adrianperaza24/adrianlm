import { useState, useRef, useCallback } from "react";

interface UseResizableOptions {
  initial: number;
  min: number;
  max: number;
  axis: "x" | "y";
  /** Flip direction: dragging toward 0 increases the size.
   *  Use for right-anchored panels (drag left = grow) and
   *  bottom-anchored sections (drag up = grow). */
  invert?: boolean;
  onResizeEnd?: (size: number) => void;
}

export function useResizable({
  initial,
  min,
  max,
  axis,
  invert = false,
  onResizeEnd,
}: UseResizableOptions) {
  const [size, setSize] = useState(initial);
  const sizeRef = useRef(size);
  sizeRef.current = size;

  const clamp = (n: number) => Math.max(min, Math.min(max, n));

  const handleMouseDown = useCallback(
    (e: React.MouseEvent) => {
      e.preventDefault();
      const startCoord = axis === "x" ? e.clientX : e.clientY;
      const startSize = sizeRef.current;

      document.body.style.userSelect = "none";
      document.body.style.cursor = axis === "x" ? "ew-resize" : "ns-resize";

      const onMouseMove = (ev: MouseEvent) => {
        const coord = axis === "x" ? ev.clientX : ev.clientY;
        const delta = invert ? startCoord - coord : coord - startCoord;
        setSize(clamp(startSize + delta));
      };

      const onMouseUp = (ev: MouseEvent) => {
        document.body.style.userSelect = "";
        document.body.style.cursor = "";
        document.removeEventListener("mousemove", onMouseMove);
        document.removeEventListener("mouseup", onMouseUp);
        const coord = axis === "x" ? ev.clientX : ev.clientY;
        const delta = invert ? startCoord - coord : coord - startCoord;
        onResizeEnd?.(clamp(startSize + delta));
      };

      document.addEventListener("mousemove", onMouseMove);
      document.addEventListener("mouseup", onMouseUp);
    },
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [axis, invert, min, max, onResizeEnd],
  );

  return { size, setSize, handleMouseDown };
}
