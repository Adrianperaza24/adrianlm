import { useEffect, useState } from "react";
import { useHfTokenStore } from "../../store/hfTokenStore";

/**
 * Hugging Face token editor. The token lives in the OS keychain
 * (`src-tauri/src/hf_token.rs`); this field never sees a stored token: it
 * can only set a new one or remove the stored one.
 */

type Mode = "view" | "edit" | "confirmRemove";

const buttonClass =
  "px-2 py-1 text-xs rounded border border-border-color text-secondary hover:text-primary hover:bg-hover transition-colors disabled:opacity-50 disabled:cursor-not-allowed";
const inputClass =
  "flex-1 min-w-0 text-xs bg-surface border border-border-color rounded px-2 py-1.5 text-primary outline-none focus:border-accent placeholder:text-muted/40";

export function HfTokenField() {
  const { hasToken, load, save, clear } = useHfTokenStore();
  const [mode, setMode] = useState<Mode>("view");
  const [value, setValue] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    if (hasToken === null) load().catch((e) => setError(String(e)));
  }, [hasToken, load]);

  const reset = () => {
    setMode("view");
    setValue("");
    setError(null);
  };

  const run = async (op: () => Promise<void>) => {
    setBusy(true);
    setError(null);
    try {
      await op();
      reset();
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(false);
    }
  };

  const onSave = () => {
    if (!value.trim()) {
      setError("Enter a token, or cancel.");
      return;
    }
    void run(() => save(value));
  };

  let body;
  if (hasToken && mode === "view") {
    body = (
      <div className="flex items-center gap-2">
        <span className="flex-1 text-xs text-secondary">Stored in the system keychain</span>
        <button type="button" className={buttonClass} onClick={() => setMode("edit")}>Replace</button>
        <button type="button" className={buttonClass} onClick={() => setMode("confirmRemove")}>Remove</button>
      </div>
    );
  } else if (hasToken && mode === "confirmRemove") {
    body = (
      <div className="flex items-center gap-2">
        <span className="flex-1 text-xs text-amber-400">Remove the stored token?</span>
        <button type="button" className={buttonClass} disabled={busy} onClick={() => void run(clear)}>Remove</button>
        <button type="button" className={buttonClass} disabled={busy} onClick={reset}>Cancel</button>
      </div>
    );
  } else {
    body = (
      <form
        className="flex items-center gap-2"
        onSubmit={(e) => {
          e.preventDefault();
          onSave();
        }}
      >
        <input
          type="password"
          autoComplete="off"
          spellCheck={false}
          value={value}
          onChange={(e) => setValue(e.target.value)}
          placeholder={hasToken ? "New token" : "hf_…"}
          disabled={hasToken === null}
          className={inputClass}
        />
        <button type="submit" className={buttonClass} disabled={busy || !value.trim()}>Save</button>
        {hasToken && (
          <button type="button" className={buttonClass} disabled={busy} onClick={reset}>Cancel</button>
        )}
      </form>
    );
  }

  return (
    <div className="flex flex-col gap-1">
      <span className="text-xs text-secondary">HuggingFace token</span>
      {body}
      {error ? (
        <span className="text-xs text-red-400">{error}</span>
      ) : (
        <span className="text-xs text-muted/60">Required only for speaker diarization.</span>
      )}
    </div>
  );
}
