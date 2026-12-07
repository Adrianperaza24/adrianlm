import { useEffect, useRef } from "react";
import { Layout, Actions, DockLocation, TabSetNode, BorderNode, TabNode, Action } from "flexlayout-react";
import { useLayoutStore } from "../../store/layoutStore";
import { useFloatingPanelStore } from "../../store/floatingPanelStore";
import { tabFactory } from "./TabFactory";
import { isAffinityViolation, healTabsetPanelTypes } from "../../lib/tabRouter";
import { conversationKey, useAssistantStore } from "../../store/assistantStore";
import "flexlayout-react/style/dark.css";

// FlexLayout's main window ID — from Model.MAIN_WINDOW_ID
const MAIN_WINDOW = "__main_window_id__";

export function LayoutEngine() {
  const { model, persistLayout } = useLayoutStore();
  const addFloatingPanel = useFloatingPanelStore((s) => s.addFloatingPanel);
  const layoutDivRef = useRef<HTMLDivElement>(null);

  useEffect(() => {
    if (!model) return;

    let dragNode: TabNode | null = null;
    let isDragging = false;
    let startX = 0;
    let startY = 0;

    const onPointerDown = (e: PointerEvent) => {
      if (e.button !== 0) return;
      
      // Ignore click if it's on a trailing element like the close button
      if ((e.target as Element).closest(".flexlayout__tab_button_trailing")) {
        return;
      }
      
      // Walk up DOM looking for [data-node-id] or a tab button, stopping at layout boundary
      let el: Element | null = e.target as Element;
      let tabButtonEl: Element | null = null;
      while (el) {
        if (el.hasAttribute("data-node-id")) break;
        if (el.classList.contains("flexlayout__tab_button")) { tabButtonEl = el; break; }
        if (el.classList.contains("flexlayout__layout")) { el = null; break; }
        el = el.parentElement;
      }
      // If we hit the tab button container but no data-node-id, search inside for it
      if (!el && tabButtonEl) {
        el = tabButtonEl.querySelector("[data-node-id]");
      }
      if (!el) return;
      const nodeId = el.getAttribute("data-node-id")!;
      const node = model.getNodeById(nodeId);
      if (!node || node.getType() !== "tab") return;
      dragNode = node as TabNode;
      startX = e.clientX;
      startY = e.clientY;
      isDragging = false;
    };

    const onPointerMove = (e: PointerEvent) => {
      if (!dragNode) return;
      if (!isDragging && Math.hypot(e.clientX - startX, e.clientY - startY) > 6) {
        isDragging = true;
        window.getSelection()?.removeAllRanges();
        
        let styleEl = document.getElementById("drag-cursor-style");
        if (!styleEl) {
          styleEl = document.createElement("style");
          styleEl.id = "drag-cursor-style";
          document.head.appendChild(styleEl);
        }
        styleEl.innerHTML = "* { cursor: copy !important; user-select: none !important; -webkit-user-select: none !important; }";
      }
      
      if (isDragging && layoutDivRef.current) {
        const layoutRect = layoutDivRef.current.getBoundingClientRect();
        const x = e.clientX - layoutRect.left;
        const y = e.clientY - layoutRect.top;
        
        const dropInfo = (model as any).findDropTargetNode(MAIN_WINDOW, dragNode, x, y);
        const overlay = document.getElementById("custom-drag-overlay");
        const tabOverlay = document.getElementById("custom-tab-drag-overlay");
        
        let handledAsTab = false;
        
        // Tab-level insertion lines
        const targetEl = e.target as Element;
        const tabButton = targetEl.closest(".flexlayout__tab_button");
        const tabHeader = targetEl.closest(".flexlayout__tabset_header");

        if (tabButton && tabOverlay) {
          const btnRect = tabButton.getBoundingClientRect();
          const isLeft = e.clientX < btnRect.left + btnRect.width / 2;
          
          tabOverlay.style.display = "block";
          tabOverlay.style.top = `${btnRect.top - layoutRect.top}px`;
          tabOverlay.style.left = `${(isLeft ? btnRect.left : btnRect.right) - layoutRect.left}px`;
          tabOverlay.style.height = `${btnRect.height}px`;
          
          if (overlay) overlay.style.display = "none";
          handledAsTab = true;
        } else if (tabHeader && tabOverlay) {
          const buttons = tabHeader.querySelectorAll(".flexlayout__tab_button");
          if (buttons.length > 0) {
            const lastBtn = buttons[buttons.length - 1];
            const btnRect = lastBtn.getBoundingClientRect();
            tabOverlay.style.display = "block";
            tabOverlay.style.top = `${btnRect.top - layoutRect.top}px`;
            tabOverlay.style.left = `${btnRect.right - layoutRect.left}px`;
            tabOverlay.style.height = `${btnRect.height}px`;
          } else {
            const headerRect = tabHeader.getBoundingClientRect();
            tabOverlay.style.display = "block";
            tabOverlay.style.top = `${headerRect.top - layoutRect.top + 4}px`;
            tabOverlay.style.left = `${headerRect.left - layoutRect.left + 4}px`;
            tabOverlay.style.height = `20px`;
          }
          if (overlay) overlay.style.display = "none";
          handledAsTab = true;
        }
        
        if (!handledAsTab && dropInfo && overlay && dropInfo.node) {
          if (tabOverlay) tabOverlay.style.display = "none";
          const targetRect = dropInfo.node.getRect();
          let top = targetRect.y;
          let left = targetRect.x;
          let width = targetRect.width;
          let height = targetRect.height;
          
          if (dropInfo.location === DockLocation.TOP) { height = height / 2; }
          else if (dropInfo.location === DockLocation.BOTTOM) { top += height / 2; height = height / 2; }
          else if (dropInfo.location === DockLocation.LEFT) { width = width / 2; }
          else if (dropInfo.location === DockLocation.RIGHT) { left += width / 2; width = width / 2; }
          
          overlay.style.display = "block";
          overlay.style.top = `${top}px`;
          overlay.style.left = `${left}px`;
          overlay.style.width = `${width}px`;
          overlay.style.height = `${height}px`;
        } else if (!handledAsTab) {
          if (overlay) overlay.style.display = "none";
          if (tabOverlay) tabOverlay.style.display = "none";
        }
      }
    };

    const onPointerUp = (e: PointerEvent) => {
      const overlay = document.getElementById("custom-drag-overlay");
      if (overlay) overlay.style.display = "none";
      const tabOverlay = document.getElementById("custom-tab-drag-overlay");
      if (tabOverlay) tabOverlay.style.display = "none";

      const styleEl = document.getElementById("drag-cursor-style");
      if (styleEl) styleEl.remove();

      if (dragNode && isDragging && layoutDivRef.current) {
        const rect = layoutDivRef.current.getBoundingClientRect();
        const x = e.clientX - rect.left;
        const y = e.clientY - rect.top;
        const dropInfo = (model as any).findDropTargetNode(MAIN_WINDOW, dragNode, x, y);
        if (dropInfo) {
          if (!isAffinityViolation(dragNode, dropInfo.node, dropInfo.location, model)) {
            model.doAction(
              Actions.moveNode(
                dragNode.getId(),
                dropInfo.node.getId(),
                dropInfo.location,
                dropInfo.index
              )
            );
            healTabsetPanelTypes(model);
            persistLayout();
          }
        }
      }
      dragNode = null;
      isDragging = false;
    };

    // Disable FlexLayout's HTML5 dragstart so our pointer drag takes over
    const onDragStart = (e: DragEvent) => {
      if ((e.target as Element).closest(".flexlayout__layout")) e.preventDefault();
    };

    document.addEventListener("pointerdown", onPointerDown, true);
    document.addEventListener("pointermove", onPointerMove, true);
    document.addEventListener("pointerup", onPointerUp, true);
    document.addEventListener("dragstart", onDragStart, true);

    return () => {
      document.removeEventListener("pointerdown", onPointerDown, true);
      document.removeEventListener("pointermove", onPointerMove, true);
      document.removeEventListener("pointerup", onPointerUp, true);
      document.removeEventListener("dragstart", onDragStart, true);
    };
  }, [model, persistLayout]);

  if (!model) return null;

  const onAction = (action: Action): Action | undefined => {
    // Closing an assistant tab ends its conversation (moves and popouts keep it).
    if (action.type === Actions.DELETE_TAB) {
      const node = model.getNodeById(action.data?.node as string);
      if (node && node.getType() === "tab" && ["assistant", "sidebar"].includes((node as TabNode).getComponent() ?? "")) {
        useAssistantStore.getState().dispose(conversationKey(node as TabNode));
      }
    }
    if (action.type === Actions.POPOUT_TAB) {
      // FlexLayout popoutTab() creates: { type: POPOUT_TAB, data: { node: id } }
      const nodeId = action.data?.node as string | undefined;
      if (nodeId) {
        const node = model.getNodeById(nodeId);
        if (node && node.getType() === "tab") {
          const tabNode = node as TabNode;
          setTimeout(() => {
            model.doAction(Actions.deleteTab(nodeId));
            persistLayout();
          }, 0);
          addFloatingPanel({
            id: nodeId,
            title: tabNode.getName(),
            component: tabNode.getComponent() ?? "blank",
            config: tabNode.getConfig() ?? undefined,
            x: 120,
            y: 120,
            width: 480,
            height: 320,
          });
        }
      }
      return undefined;
    }
    return action;
  };

  return (
    <div ref={layoutDivRef} className="relative h-full w-full">
      <div 
        id="custom-drag-overlay" 
        className="absolute bg-accent/30 border-2 border-accent pointer-events-none hidden z-50 transition-all duration-75"
      />
      <div 
        id="custom-tab-drag-overlay" 
        className="absolute bg-accent pointer-events-none hidden z-50 rounded-full"
        style={{ width: "3px", transform: "translateX(-50%)" }}
      />
      <Layout
        model={model}
        factory={tabFactory}
        supportsPopout={true}
        onAction={onAction}
        onModelChange={() => persistLayout()}
        icons={{
          close: (
            <svg width="10" height="10" viewBox="0 0 10 10" fill="none" stroke="currentColor" strokeWidth="1.5">
              <path d="M2 2l6 6M8 2L2 8" />
            </svg>
          ),
          maximize: (
            <svg width="14" height="14" viewBox="0 0 14 14" fill="none" stroke="currentColor" strokeWidth="1.5">
              <path d="M2 2h10v10H2z" />
            </svg>
          ),
          restore: (
            <svg width="14" height="14" viewBox="0 0 14 14" fill="none" stroke="currentColor" strokeWidth="1.5">
              <path d="M3.5 3.5h7v7h-7z" />
              <path d="M5.5 2V2H12V8.5" />
            </svg>
          ),
          popout: (
            <svg width="14" height="14" viewBox="0 0 14 14" fill="none" stroke="currentColor" strokeWidth="1.5">
              <path d="M6 2L2 2 2 12 12 12 12 8 M7 7l5-5 M8.5 2l3.5 0 0 3.5" />
            </svg>
          )
        }}
        onRenderTab={(node: TabNode, renderValues) => {
          // Inject node ID onto tab content so pointer-drag can identify the tab
          renderValues.content = (
            <span data-node-id={node.getId()}>
              {renderValues.content as React.ReactNode}
            </span>
          );
        }}
        onRenderTabSet={(tabSetNode: TabSetNode | BorderNode, renderValues) => {
          if (tabSetNode instanceof BorderNode) return;
          renderValues.buttons.push(
            <button
              key="add-tab"
              title="New Tab"
              onClick={() => {
                model.doAction(
                  Actions.addNode(
                    { type: "tab", name: "New Tab", component: "blank" },
                    tabSetNode.getId(),
                    DockLocation.CENTER,
                    -1
                  )
                );
                persistLayout();
              }}
              className="flex items-center justify-center w-5 h-5 rounded text-sm leading-none select-none text-secondary hover:text-primary hover:bg-hover"
            >
              <svg width="10" height="10" viewBox="0 0 10 10" fill="none" stroke="currentColor" strokeWidth="1.5">
                <path d="M5 1v8M1 5h8" />
              </svg>
            </button>
          );
        }}
      />
    </div>
  );
}
