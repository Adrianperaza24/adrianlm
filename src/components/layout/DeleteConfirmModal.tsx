import { useEffect, useRef } from "react";
import { createPortal } from "react-dom";

interface DeleteConfirmModalProps {
  isOpen: boolean;
  item: {
    path: string;
    name: string;
    isDir: boolean;
  } | null;
  onClose: () => void;
  onConfirm: () => void;
}

export function DeleteConfirmModal({
  isOpen,
  item,
  onClose,
  onConfirm,
}: DeleteConfirmModalProps) {
  const cancelBtnRef = useRef<HTMLButtonElement>(null);

  useEffect(() => {
    if (isOpen && cancelBtnRef.current) {
      cancelBtnRef.current.focus();
    }
  }, [isOpen]);

  useEffect(() => {
    const handleKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape") onClose();
    };
    if (isOpen) {
      document.addEventListener("keydown", handleKeyDown);
    }
    return () => document.removeEventListener("keydown", handleKeyDown);
  }, [isOpen, onClose]);

  if (!isOpen || !item) return null;

  return createPortal(
    <div
      className="fixed inset-0 z-50 flex items-center justify-center bg-black/60 backdrop-blur-xs p-4"
      onClick={onClose}
    >
      <div
        className="bg-surface border border-subtle rounded-lg shadow-2xl w-full max-w-sm overflow-hidden flex flex-col p-4 animate-in fade-in zoom-in-95 duration-150"
        onClick={(e) => e.stopPropagation()}
      >
        <div className="flex items-start gap-3">
          <div className="p-2 rounded-full bg-red-500/15 text-red-400 shrink-0 mt-0.5">
            <svg width="18" height="18" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.6">
              <path d="M3 4h10M6 4V2h4v2M5 4v9a1 1 0 0 0 1 1h4a1 1 0 0 0 1-1V4" />
            </svg>
          </div>
          <div className="flex-1 min-w-0">
            <h3 className="text-sm font-semibold text-primary">
              Delete {item.isDir ? "Folder" : "File"}?
            </h3>
            <p className="text-xs text-secondary mt-1 break-words">
              Are you sure you want to permanently delete{" "}
              <span className="font-semibold text-primary">{item.name}</span>?
            </p>
            {item.isDir && (
              <p className="text-[11px] text-red-400/90 mt-1">
                Warning: All contents inside this folder will be deleted.
              </p>
            )}
            <p className="text-[10px] text-muted mt-2 truncate font-mono bg-hover px-1.5 py-0.5 rounded">
              {item.path}
            </p>
          </div>
        </div>

        <div className="flex justify-end items-center gap-2 mt-4 pt-2 border-t border-subtle">
          <button
            ref={cancelBtnRef}
            className="px-3 py-1.5 text-xs rounded border border-subtle text-secondary hover:text-primary hover:bg-hover transition-colors"
            onClick={onClose}
          >
            Cancel
          </button>
          <button
            className="px-3 py-1.5 text-xs rounded bg-red-600 hover:bg-red-500 text-white font-medium transition-colors shadow-sm"
            onClick={() => {
              onConfirm();
              onClose();
            }}
          >
            Delete
          </button>
        </div>
      </div>
    </div>,
    document.body
  );
}
