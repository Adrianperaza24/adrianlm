import { useCallback, useEffect, useMemo, useState } from "react";
import { createPortal } from "react-dom";
import { useLlmProviderStore } from "../../store/llmProviderStore";
import {
  PROVIDER_PRESETS,
  listModels,
  testConnection,
  wouldClearKey,
  type KeyUpdate,
  type ProviderConfig,
  type ProviderInput,
  type ProviderKind,
  type ProviderPreset,
} from "../../lib/llm";

/**
 * AI Providers settings (roadmap L2). Provider configs live in Rust
 * (`llm_providers.json`), keys in the OS keychain. This dialog never sees a
 * stored key: it can only set a new one, keep, or remove it.
 */

type KeyMode = "keep" | "set" | "clear";

const KIND_LABELS: Record<ProviderKind, string> = {
  ollama_native: "Ollama (native API)",
  openai_compatible: "OpenAI-compatible",
  anthropic: "Anthropic (Messages API)",
};

const DEFAULT_NUM_CTX = 16384;

function errorText(err: unknown): string {
  return err instanceof Error ? err.message : String(err);
}

function toInput(p: ProviderConfig): ProviderInput {
  return {
    id: p.id,
    kind: p.kind,
    label: p.label,
    baseUrl: p.baseUrl,
    defaultModel: p.defaultModel,
    numCtx: p.numCtx,
  };
}

function sameInput(a: ProviderInput, b: ProviderInput): boolean {
  return (
    a.kind === b.kind &&
    a.label.trim() === b.label.trim() &&
    a.baseUrl.trim().replace(/\/+$/, "") === b.baseUrl.trim().replace(/\/+$/, "") &&
    (a.defaultModel?.trim() || null) === (b.defaultModel?.trim() || null) &&
    a.numCtx === b.numCtx
  );
}

/** Loopback host: a local server that usually needs no key. */
function isLocalUrl(url: string): boolean {
  try {
    const host = new URL(url.trim()).hostname.replace(/^\[|\]$/g, "");
    return host === "localhost" || host === "::1" || /^127\./.test(host);
  } catch {
    return false;
  }
}

function uniqueLabel(name: string, providers: ProviderConfig[]): string {
  const taken = new Set(providers.map((p) => p.label));
  if (!taken.has(name)) return name;
  for (let i = 2; ; i++) if (!taken.has(`${name} ${i}`)) return `${name} ${i}`;
}

const inputClass =
  "w-full px-2.5 py-1.5 bg-hover border border-subtle rounded text-xs text-primary focus:outline-none focus:border-accent disabled:opacity-50";
const buttonClass =
  "px-3 py-1.5 text-xs rounded border border-subtle text-secondary hover:text-primary hover:bg-hover transition-colors disabled:opacity-50 disabled:cursor-not-allowed";
const primaryButtonClass =
  "px-3 py-1.5 text-xs rounded bg-accent hover:bg-accent/85 text-white font-medium transition-colors disabled:opacity-50 disabled:cursor-not-allowed";

function Field({ label, hint, children }: { label: string; hint?: string; children: React.ReactNode }) {
  return (
    <label className="block">
      <span className="block text-[11px] font-medium text-secondary mb-1">{label}</span>
      {children}
      {hint && <span className="block text-[11px] text-muted mt-1">{hint}</span>}
    </label>
  );
}

export function LlmProvidersDialog() {
  const { providers, dialogOpen, load, save, remove, closeDialog } = useLlmProviderStore();

  const [selectedId, setSelectedId] = useState<string | null>(null);
  const [draft, setDraft] = useState<ProviderInput | null>(null);
  const [keyMode, setKeyMode] = useState<KeyMode>("keep");
  const [keyValue, setKeyValue] = useState("");
  const [models, setModels] = useState<string[]>([]);
  const [status, setStatus] = useState<{ kind: "ok" | "error" | "info"; text: string } | null>(null);
  const [busy, setBusy] = useState(false);
  const [presetMenu, setPresetMenu] = useState(false);
  const [confirmDelete, setConfirmDelete] = useState(false);

  const saved = useMemo(
    () => (draft?.id ? providers.find((p) => p.id === draft.id) ?? null : null),
    [draft?.id, providers],
  );
  const dirty = !draft || !saved || !sameInput(draft, toInput(saved)) || keyMode !== "keep";

  const keyUpdate: KeyUpdate =
    keyMode === "set" ? { action: "set", value: keyValue } : keyMode === "clear" ? { action: "clear" } : { action: "keep" };
  const willClearKey = draft ? wouldClearKey(saved, draft.baseUrl, keyUpdate) : false;

  const select = useCallback((p: ProviderConfig) => {
    setSelectedId(p.id);
    setDraft(toInput(p));
    setKeyMode("keep");
    setKeyValue("");
    setModels([]);
    setStatus(null);
    setConfirmDelete(false);
  }, []);

  // Load on open; select the first provider.
  useEffect(() => {
    if (!dialogOpen) return;
    setStatus(null);
    load()
      .then(() => {
        const first = useLlmProviderStore.getState().providers[0];
        if (first) select(first);
        else {
          setSelectedId(null);
          setDraft(null);
        }
      })
      .catch((e) => setStatus({ kind: "error", text: errorText(e) }));
  }, [dialogOpen, load, select]);

  useEffect(() => {
    if (!dialogOpen) return;
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") closeDialog();
    };
    document.addEventListener("keydown", onKey);
    return () => document.removeEventListener("keydown", onKey);
  }, [dialogOpen, closeDialog]);

  if (!dialogOpen) return null;

  const startNew = (preset: ProviderPreset) => {
    setPresetMenu(false);
    setSelectedId(null);
    setDraft({
      id: null,
      kind: preset.kind,
      label: uniqueLabel(preset.name, providers),
      baseUrl: preset.baseUrl,
      defaultModel: null,
      numCtx: preset.numCtx,
    });
    setKeyMode("keep");
    setKeyValue("");
    setModels([]);
    setStatus(null);
    setConfirmDelete(false);
  };

  const update = (patch: Partial<ProviderInput>) => setDraft((d) => (d ? { ...d, ...patch } : d));

  const fetchModels = async (id: string, announce: boolean) => {
    try {
      const list = await listModels(id);
      setModels(list);
      if (announce) setStatus({ kind: "ok", text: `${list.length} model${list.length === 1 ? "" : "s"} available` });
    } catch (e) {
      setModels([]);
      setStatus({ kind: "error", text: errorText(e) });
    }
  };

  const handleSave = async () => {
    if (!draft || busy) return;
    if (keyMode === "set" && !keyValue.trim()) {
      setStatus({ kind: "error", text: "Enter an API key, or cancel replacing it." });
      return;
    }
    setBusy(true);
    setStatus(null);
    try {
      const res = await save(
        draft,
        keyUpdate,
      );
      select(res.provider);
      setStatus(
        res.keyCleared
          ? { kind: "info", text: "Saved. The host changed, so the stored API key was removed. Enter it again if needed." }
          : { kind: "ok", text: "Saved" },
      );
      await fetchModels(res.provider.id, false);
    } catch (e) {
      setStatus({ kind: "error", text: errorText(e) });
    } finally {
      setBusy(false);
    }
  };

  const handleTest = async () => {
    if (!saved || busy) return;
    setBusy(true);
    setStatus(null);
    try {
      const info = await testConnection(saved.id);
      setStatus({
        kind: "ok",
        text: `Connected · ${info.modelCount} model${info.modelCount === 1 ? "" : "s"} · ${info.latencyMs} ms`,
      });
      await fetchModels(saved.id, false);
    } catch (e) {
      setStatus({ kind: "error", text: errorText(e) });
    } finally {
      setBusy(false);
    }
  };

  const handleDelete = async () => {
    if (!saved || busy) return;
    if (!confirmDelete) {
      setConfirmDelete(true);
      return;
    }
    setBusy(true);
    try {
      await remove(saved.id);
      const next = useLlmProviderStore.getState().providers[0];
      if (next) select(next);
      else {
        setSelectedId(null);
        setDraft(null);
      }
      setStatus({ kind: "ok", text: "Provider removed" });
    } catch (e) {
      setStatus({ kind: "error", text: errorText(e) });
    } finally {
      setBusy(false);
      setConfirmDelete(false);
    }
  };

  const keySection = (() => {
    if (!draft) return null;
    const hasKey = saved?.hasApiKey ?? false;
    if (hasKey && keyMode === "keep") {
      return (
        <div className="flex items-center gap-2">
          <span className="flex-1 text-xs text-secondary">
            Stored in the system keychain{willClearKey && <span className="text-amber-400"> · will be removed (host changed)</span>}
          </span>
          <button type="button" className={buttonClass} onClick={() => setKeyMode("set")}>Replace</button>
          <button type="button" className={buttonClass} onClick={() => setKeyMode("clear")}>Remove</button>
        </div>
      );
    }
    if (hasKey && keyMode === "clear") {
      return (
        <div className="flex items-center gap-2">
          <span className="flex-1 text-xs text-amber-400">The stored key will be removed on save.</span>
          <button type="button" className={buttonClass} onClick={() => setKeyMode("keep")}>Undo</button>
        </div>
      );
    }
    return (
      <div className="flex items-center gap-2">
        <input
          type="password"
          autoComplete="off"
          spellCheck={false}
          className={inputClass}
          placeholder={hasKey ? "New API key" : isLocalUrl(draft.baseUrl) ? "Not needed for local servers" : "Paste API key"}
          value={keyValue}
          onChange={(e) => {
            setKeyValue(e.target.value);
            setKeyMode(e.target.value || hasKey ? "set" : "keep");
          }}
        />
        {hasKey && (
          <button
            type="button"
            className={buttonClass}
            onClick={() => {
              setKeyMode("keep");
              setKeyValue("");
            }}
          >
            Cancel
          </button>
        )}
      </div>
    );
  })();

  return createPortal(
    <div
      className="fixed inset-0 z-50 flex items-center justify-center bg-black/60 backdrop-blur-xs p-4"
      onClick={closeDialog}
    >
      <div
        role="dialog"
        aria-label="AI Providers"
        className="bg-surface border border-subtle rounded-lg shadow-2xl w-full max-w-2xl h-[min(520px,90vh)] overflow-hidden flex flex-col"
        onClick={(e) => e.stopPropagation()}
      >
        <div className="flex items-center justify-between px-4 py-2.5 border-b border-subtle">
          <h3 className="text-sm font-semibold text-primary">AI Providers</h3>
          <button type="button" onClick={closeDialog} className="text-muted hover:text-primary text-sm px-1" aria-label="Close">
            ✕
          </button>
        </div>

        <div className="flex flex-1 min-h-0">
          {/* Provider list */}
          <div className="w-48 shrink-0 border-r border-subtle flex flex-col">
            <div className="flex-1 overflow-y-auto py-1">
              {providers.map((p) => (
                <button
                  key={p.id}
                  type="button"
                  onClick={() => select(p)}
                  className={`w-full text-left px-3 py-1.5 text-xs flex items-center gap-1.5 ${
                    selectedId === p.id && draft?.id ? "bg-hover text-primary" : "text-secondary hover:bg-hover hover:text-primary"
                  }`}
                >
                  <span className="flex-1 truncate">{p.label}</span>
                  {p.hasApiKey && (
                    <span title="API key in keychain" className="text-[10px] text-muted border border-subtle rounded px-1">
                      key
                    </span>
                  )}
                </button>
              ))}
              {draft && !draft.id && (
                <div className="px-3 py-1.5 text-xs bg-hover text-primary italic truncate">{draft.label || "New provider"}</div>
              )}
              {providers.length === 0 && !draft && (
                <p className="px-3 py-2 text-xs text-muted">No providers yet.</p>
              )}
            </div>
            <div className="relative border-t border-subtle p-2">
              <button type="button" className={`${buttonClass} w-full`} onClick={() => setPresetMenu((v) => !v)}>
                + Add provider
              </button>
              {presetMenu && (
                <div className="absolute bottom-full left-2 right-2 mb-1 z-10 rounded border border-color bg-overlay py-1 shadow-xl">
                  {PROVIDER_PRESETS.map((preset) => (
                    <button
                      key={preset.name}
                      type="button"
                      onClick={() => startNew(preset)}
                      className="w-full text-left px-3 py-1.5 text-xs text-secondary hover:bg-hover hover:text-primary"
                    >
                      {preset.name}
                    </button>
                  ))}
                </div>
              )}
            </div>
          </div>

          {/* Editor */}
          <div className="flex-1 min-w-0 flex flex-col">
            {draft ? (
              <form
                className="flex-1 min-h-0 flex flex-col"
                onSubmit={(e) => {
                  e.preventDefault();
                  void handleSave();
                }}
              >
                <div className="flex-1 overflow-y-auto p-4 space-y-3">
                  <Field label="Name">
                    <input className={inputClass} value={draft.label} onChange={(e) => update({ label: e.target.value })} />
                  </Field>
                  <Field label="API type">
                    <select
                      className={inputClass}
                      value={draft.kind}
                      onChange={(e) => {
                        const kind = e.target.value as ProviderKind;
                        update({ kind, numCtx: draft.numCtx ?? (kind === "ollama_native" ? DEFAULT_NUM_CTX : null) });
                      }}
                    >
                      {(Object.keys(KIND_LABELS) as ProviderKind[]).map((k) => (
                        <option key={k} value={k}>{KIND_LABELS[k]}</option>
                      ))}
                    </select>
                  </Field>
                  <Field
                    label="Base URL"
                    hint={
                      draft.kind === "ollama_native"
                        ? "Server root, e.g. http://127.0.0.1:11434"
                        : draft.kind === "anthropic"
                          ? "Including the version path: https://api.anthropic.com/v1"
                          : "Including the version path, e.g. https://api.openai.com/v1"
                    }
                  >
                    <input
                      className={inputClass}
                      spellCheck={false}
                      value={draft.baseUrl}
                      onChange={(e) => update({ baseUrl: e.target.value })}
                    />
                  </Field>
                  <Field label="API key">{keySection}</Field>
                  <Field
                    label="Default model"
                    hint={saved && !dirty ? undefined : "Save to load the model list"}
                  >
                    <div className="flex gap-2">
                      <input
                        className={inputClass}
                        list="llm-provider-models"
                        spellCheck={false}
                        placeholder={models.length ? "Choose or type a model" : draft.kind === "anthropic" ? "Save, then Load the model list" : "e.g. llama3.1:8b"}
                        value={draft.defaultModel ?? ""}
                        onChange={(e) => update({ defaultModel: e.target.value || null })}
                      />
                      <datalist id="llm-provider-models">
                        {models.map((m) => (
                          <option key={m} value={m} />
                        ))}
                      </datalist>
                      <button
                        type="button"
                        className={buttonClass}
                        disabled={!saved || dirty || busy}
                        onClick={() => saved && void fetchModels(saved.id, true)}
                      >
                        Load
                      </button>
                    </div>
                  </Field>
                  {(
                    <Field
                      label="Context window (tokens)"
                      hint={
                        draft.kind === "ollama_native"
                          ? "Sent as num_ctx with every request, and used to fit attachments. 16384 is the tested baseline."
                          : "Used to fit attachments; set it to the model's context length. Empty = 16384."
                      }
                    >
                      <input
                        type="number"
                        min={512}
                        step={1024}
                        className={inputClass}
                        value={draft.numCtx ?? ""}
                        onChange={(e) => update({ numCtx: e.target.value ? Number(e.target.value) : null })}
                      />
                    </Field>
                  )}
                </div>

                <div className="border-t border-subtle px-4 py-2.5">
                  {status && (
                    <p
                      role={status.kind === "error" ? "alert" : "status"}
                      className={`mb-2 text-xs break-words ${
                        status.kind === "error" ? "text-red-400" : status.kind === "info" ? "text-amber-400" : "text-emerald-400"
                      }`}
                    >
                      {status.text}
                    </p>
                  )}
                  <div className="flex items-center gap-2">
                    {saved && (
                      <button
                        type="button"
                        className={`${buttonClass} ${confirmDelete ? "text-red-400 border-red-400/50" : ""}`}
                        disabled={busy}
                        onClick={() => void handleDelete()}
                        onBlur={() => setConfirmDelete(false)}
                      >
                        {confirmDelete ? "Confirm delete" : "Delete"}
                      </button>
                    )}
                    <div className="flex-1" />
                    <button
                      type="button"
                      className={buttonClass}
                      disabled={!saved || dirty || busy}
                      title={dirty ? "Save first" : undefined}
                      onClick={() => void handleTest()}
                    >
                      Test connection
                    </button>
                    <button type="submit" className={primaryButtonClass} disabled={busy || (!dirty && !!saved)}>
                      {busy ? "Working…" : "Save"}
                    </button>
                  </div>
                </div>
              </form>
            ) : (
              <div className="flex-1 flex items-center justify-center text-xs text-muted p-4 text-center">
                {status ? <span className="text-red-400">{status.text}</span> : "Add a provider to get started."}
              </div>
            )}
          </div>
        </div>
      </div>
    </div>,
    document.body,
  );
}
