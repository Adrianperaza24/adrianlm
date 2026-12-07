import { useRef } from "react";
import { Actions, DockLocation, TabNode } from "flexlayout-react";
import { useFloatingPanelStore, FloatingPanelState } from "../../store/floatingPanelStore";
import { useLayoutStore } from "../../store/layoutStore";
import { tabFactory } from "./TabFactory";

interface Props extends FloatingPanelState {}

export function FloatingPanel({ id, title, component, config, x, y, width, height }: Props) {
  const updatePanel = useFloatingPanelStore((s) => s.updatePanel);
  const removeFloatingPanel = useFloatingPanelStore((s) => s.removeFloatingPanel);
  const { model, persistLayout } = useLayoutStore();

  const dragOffset = useRef<{ dx: number; dy: number } | null>(null);

  const onHeaderPointerDown = (e: React.PointerEvent<HTMLDivElement>) => {
    e.currentTarget.setPointerCapture(e.pointerId);
    dragOffset.current = { dx: e.clientX - x, dy: e.clientY - y };
  };
  const onHeaderPointerMove = (e: React.PointerEvent<HTMLDivElement>) => {
    if (!dragOffset.current) return;
    updatePanel(id, {
      x: e.clientX - dragOffset.current.dx,
      y: e.clientY - dragOffset.current.dy,
    });
  };
  const onHeaderPointerUp = (e: React.PointerEvent<HTMLDivElement>) => {
    e.currentTarget.releasePointerCapture(e.pointerId);
    dragOffset.current = null;
  };

  const resizeStart = useRef<{ mouseX: number; mouseY: number; w: number; h: number } | null>(null);

  const onResizePointerDown = (e: React.PointerEvent<HTMLDivElement>) => {
    e.preventDefault();
    e.stopPropagation();
    e.currentTarget.setPointerCapture(e.pointerId);
    resizeStart.current = { mouseX: e.clientX, mouseY: e.clientY, w: width, h: height };
  };
  const onResizePointerMove = (e: React.PointerEvent<HTMLDivElement>) => {
    if (!resizeStart.current) return;
    const newW = Math.max(200, resizeStart.current.w + (e.clientX - resizeStart.current.mouseX));
    const newH = Math.max(120, resizeStart.current.h + (e.clientY - resizeStart.current.mouseY));
    updatePanel(id, { width: newW, height: newH });
  };
  const onResizePointerUp = (e: React.PointerEvent<HTMLDivElement>) => {
    e.currentTarget.releasePointerCapture(e.pointerId);
    resizeStart.current = null;
  };

  const dockBack = () => {
    if (!model) return;
    const activeTabset = model.getActiveTabset() ?? (model.getRoot().getChildren()[0] as any);
    if (!activeTabset) return;
    model.doAction(
      Actions.addNode(
        { type: "tab", name: title, component, ...(config ? { config } : {}) },
        activeTabset.getId(),
        DockLocation.CENTER,
        -1
      )
    );
    persistLayout();
    removeFloatingPanel(id);
  };

  const fakeNode = {
    getId: () => id,
    getName: () => title,
    getComponent: () => component,
    getConfig: () => config ?? {},
  } as unknown as TabNode;

  return (
    <div
      className="absolute z-40 flex flex-col rounded border border-color bg-surface shadow-2xl"
      style={{ left: x, top: y, width, height }}
    >
      {/* Header / drag handle */}
      <div
        className="flex h-8 shrink-0 cursor-grab items-center justify-between border-b border-color bg-surface px-2 active:cursor-grabbing touch-none select-none"
        onPointerDown={onHeaderPointerDown}
        onPointerMove={onHeaderPointerMove}
        onPointerUp={onHeaderPointerUp}
      >
        <span className="text-xs text-primary">{title}</span>
        <div className="flex items-center gap-1">
          <button
            onClick={dockBack}
            title="Dock back"
            className="flex h-5 w-5 items-center justify-center rounded text-secondary hover:bg-hover hover:text-primary"
          >
            <svg width="10" height="10" viewBox="0 0 10 10" fill="none" stroke="currentColor" strokeWidth="1.2">
              <polyline points="3,2 1,5 3,8" />
              <path d="M1 5h6a2 2 0 0 0 2-2V1" />
            </svg>
          </button>
          <button
            onClick={() => removeFloatingPanel(id)}
            title="Close"
            className="flex h-5 w-5 items-center justify-center rounded text-secondary hover:bg-hover hover:text-red-400"
          >
            <svg width="8" height="8" viewBox="0 0 8 8" fill="none" stroke="currentColor" strokeWidth="1.2">
              <line x1="0" y1="0" x2="8" y2="8" />
              <line x1="8" y1="0" x2="0" y2="8" />
            </svg>
          </button>
        </div>
      </div>

      {/* Content */}
      <div className="flex-1 overflow-hidden">
        {tabFactory(fakeNode)}
      </div>

      {/* Resize handle — bottom-right corner */}
      <div
        className="absolute bottom-0 right-0 w-4 h-4 cursor-se-resize touch-none"
        onPointerDown={onResizePointerDown}
        onPointerMove={onResizePointerMove}
        onPointerUp={onResizePointerUp}
        title="Resize"
      >
        {/* Subtle resize grip dots */}
        <svg width="10" height="10" viewBox="0 0 10 10" className="absolute bottom-1 right-1 text-muted">
          <circle cx="8" cy="8" r="1" fill="currentColor" />
          <circle cx="5" cy="8" r="1" fill="currentColor" />
          <circle cx="8" cy="5" r="1" fill="currentColor" />
        </svg>
      </div>
    </div>
  );
}
