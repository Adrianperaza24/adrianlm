import { useState, useEffect, useRef } from "react";
import { createPortal } from "react-dom";

interface PromptModalProps {
  isOpen: boolean;
  title: string;
  description?: string;
  initialValue?: string;
  placeholder?: string;
  confirmLabel?: string;
  onClose: () => void;
  /** May be async. If it throws or rejects, the error is shown and the modal stays open. */
  onConfirm: (value: string) => void | Promise<void>;
}

function errorText(err: unknown): string {
  return err instanceof Error ? err.message : String(err);
}

export function PromptModal({
  isOpen,
  title,
  description,
  initialValue = "",
  placeholder = "",
  confirmLabel = "Create",
  onClose,
  onConfirm,
}: PromptModalProps) {
  const [value, setValue] = useState(initialValue);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const inputRef = useRef<HTMLInputElement>(null);

  useEffect(() => {
    if (isOpen) {
      setValue(initialValue);
      setError(null);
      setTimeout(() => {
        if (inputRef.current) {
          inputRef.current.focus();
          const dotIndex = initialValue.lastIndexOf(".");
          if (dotIndex > 0) {
            inputRef.current.setSelectionRange(0, dotIndex);
          } else {
            inputRef.current.select();
          }
        }
      }, 50);
    }
  }, [isOpen, initialValue]);

  useEffect(() => {
    const handleKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape") onClose();
    };
    if (isOpen) {
      document.addEventListener("keydown", handleKeyDown);
    }
    return () => document.removeEventListener("keydown", handleKeyDown);
  }, [isOpen, onClose]);

  if (!isOpen) return null;

  const handleSubmit = async (e?: React.FormEvent) => {
    if (e) e.preventDefault();
    const trimmed = value.trim();
    if (!trimmed || busy) return;
    setBusy(true);
    setError(null);
    try {
      await onConfirm(trimmed);
      onClose();
    } catch (err) {
      setError(errorText(err));
    } finally {
      setBusy(false);
    }
  };

  return createPortal(
    <div
      className="fixed inset-0 z-50 flex items-center justify-center bg-black/60 backdrop-blur-xs p-4"
      onClick={onClose}
    >
      <form
        onSubmit={handleSubmit}
        className="bg-surface border border-subtle rounded-lg shadow-2xl w-full max-w-sm overflow-hidden flex flex-col p-4 animate-in fade-in zoom-in-95 duration-150"
        onClick={(e) => e.stopPropagation()}
      >
        <h3 className="text-sm font-semibold text-primary">{title}</h3>
        {description && (
          <p className="text-xs text-muted mt-1 break-words">{description}</p>
        )}

        <div className="mt-3">
          <input
            ref={inputRef}
            type="text"
            className="w-full px-2.5 py-1.5 bg-hover border border-subtle rounded text-xs text-primary focus:outline-none focus:border-accent"
            placeholder={placeholder}
            value={value}
            onChange={(e) => {
              setValue(e.target.value);
              setError(null);
            }}
          />
          {error && (
            <p role="alert" className="mt-1.5 text-xs text-red-400 break-words">
              {error}
            </p>
          )}
        </div>

        <div className="flex justify-end items-center gap-2 mt-4 pt-2 border-t border-subtle">
          <button
            type="button"
            className="px-3 py-1.5 text-xs rounded border border-subtle text-secondary hover:text-primary hover:bg-hover transition-colors"
            onClick={onClose}
          >
            Cancel
          </button>
          <button
            type="submit"
            disabled={!value.trim() || busy}
            className="px-3 py-1.5 text-xs rounded bg-accent hover:bg-accent/85 text-white font-medium transition-colors disabled:opacity-50 disabled:cursor-not-allowed shadow-sm"
          >
            {confirmLabel}
          </button>
        </div>
      </form>
    </div>,
    document.body
  );
}
