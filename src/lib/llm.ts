import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";

/**
 * LLM bridge (roadmap L1). Requests, keys and streaming live in Rust
 * (`src-tauri/src/llm/`); this module only wraps the commands and events.
 */

export type ProviderKind = "ollama_native" | "openai_compatible" | "anthropic";

export interface ProviderConfig {
  id: string;
  kind: ProviderKind;
  label: string;
  baseUrl: string;
  defaultModel: string | null;
  numCtx: number | null;
  /** A key is stored in the OS keychain. The key itself never reaches the frontend. */
  hasApiKey: boolean;
}

/** Editable fields; `id: null` creates a provider (Rust assigns the id). */
export interface ProviderInput {
  id: string | null;
  kind: ProviderKind;
  label: string;
  baseUrl: string;
  defaultModel: string | null;
  numCtx: number | null;
}

export type KeyUpdate =
  | { action: "keep" }
  | { action: "set"; value: string }
  | { action: "clear" };

export interface SaveResult {
  provider: ProviderConfig;
  /** The stored key was deleted because the base URL moved to another host. */
  keyCleared: boolean;
}

export interface ProviderPreset {
  name: string;
  kind: ProviderKind;
  baseUrl: string;
  numCtx: number | null;
  needsKey: boolean;
}

export const PROVIDER_PRESETS: ProviderPreset[] = [
  { name: "Ollama", kind: "ollama_native", baseUrl: "http://127.0.0.1:11434", numCtx: 16384, needsKey: false },
  { name: "LM Studio", kind: "openai_compatible", baseUrl: "http://127.0.0.1:1234/v1", numCtx: null, needsKey: false },
  { name: "llama.cpp server", kind: "openai_compatible", baseUrl: "http://127.0.0.1:8080/v1", numCtx: null, needsKey: false },
  { name: "OpenAI", kind: "openai_compatible", baseUrl: "https://api.openai.com/v1", numCtx: null, needsKey: true },
  { name: "Anthropic", kind: "anthropic", baseUrl: "https://api.anthropic.com/v1", numCtx: 200000, needsKey: true },
  { name: "OpenRouter", kind: "openai_compatible", baseUrl: "https://openrouter.ai/api/v1", numCtx: null, needsKey: true },
  { name: "Groq", kind: "openai_compatible", baseUrl: "https://api.groq.com/openai/v1", numCtx: null, needsKey: true },
  { name: "Custom (OpenAI-compatible)", kind: "openai_compatible", baseUrl: "", numCtx: null, needsKey: false },
];

/** scheme://host:port, or null for an unparsable URL. Mirrors Rust's origin check. */
export function urlOrigin(url: string): string | null {
  try {
    return new URL(url.trim()).origin;
  } catch {
    return null;
  }
}

/** Saving `baseUrl` without a new key would delete `saved`'s stored key. */
export function wouldClearKey(saved: ProviderConfig | null, baseUrl: string, key: KeyUpdate): boolean {
  if (!saved?.hasApiKey || key.action !== "keep") return false;
  return urlOrigin(saved.baseUrl) !== urlOrigin(baseUrl);
}

export type Role = "system" | "user" | "assistant";

export interface ChatMessage {
  role: Role;
  content: string;
}

export interface Usage {
  inputTokens: number | null;
  outputTokens: number | null;
}

export interface ChatOutcome {
  finishReason: string | null;
  usage: Usage | null;
  cancelled: boolean;
}

/** A reference the assistant attaches (L4). Rust reads and budgets the files. */
export type ContextRef =
  | { kind: "file"; path: string }
  | { kind: "transcript"; mediaPath: string; startSec?: number | null; endSec?: number | null }
  | { kind: "selection"; path: string | null; text: string };

export interface ContextItemReport {
  label: string;
  tokens: number;
  usedTokens: number;
  truncated: boolean;
  error: string | null;
}

export interface ContextReport {
  items: ContextItemReport[];
  contextWindow: number;
  historyTokens: number;
  availableTokens: number;
  usedTokens: number;
  overBudget: boolean;
}

export interface RetrievedPassage {
  /** Workspace-relative (the media file for transcripts). */
  path: string;
  kind: "note" | "transcript" | "pdf";
  /** L8 fragment: heading slug, `t=<seconds>` or `page=<n>`. */
  anchor: string | null;
  /** "week3/notes.md › Week 3 › Rank", "week6/lecture.mp4 · 10:00–14:00" or "books/bda3.pdf · p. 40". */
  label: string;
  /** Transcript range in seconds. */
  start: number | null;
  end: number | null;
  tokens: number;
  similarity: number | null;
}

/** What "Search course" put into the prompt (R5). */
export interface Retrieval {
  course: string;
  /** `keyword`: the question could not be embedded; `none`: no room left in the context window. */
  mode: "hybrid" | "keyword" | "none";
  warning: string | null;
  tokens: number;
  budget: number;
  complete: boolean;
  stale: string | null;
  chunksSearched: number;
  passages: RetrievedPassage[];
}

/** `llm_chat`'s "Search course" request. */
export interface RetrievalRequest {
  /** The course folder (or any path in it). */
  path: string;
  k?: number;
  budget?: number;
}

export interface ChatStarted {
  model: string;
  warning: string | null;
  context: ContextReport | null;
  /** Null when "Search course" was off. */
  retrieval: Retrieval | null;
}

export function previewContext(providerId: string, contextRefs: ContextRef[], messages: ChatMessage[]): Promise<ContextReport> {
  return invoke<ContextReport>("llm_preview_context", { providerId, contextRefs, messages });
}

export interface ConnectionInfo {
  modelCount: number;
  latencyMs: number;
}

export function listProviders(): Promise<ProviderConfig[]> {
  return invoke<ProviderConfig[]>("llm_list_providers");
}

export function saveProvider(input: ProviderInput, apiKey: KeyUpdate): Promise<SaveResult> {
  return invoke<SaveResult>("llm_save_provider", { input, apiKey });
}

export function deleteProvider(providerId: string): Promise<void> {
  return invoke<void>("llm_delete_provider", { providerId });
}

export function listModels(providerId: string): Promise<string[]> {
  return invoke<string[]>("llm_list_models", { providerId });
}

export function testConnection(providerId: string): Promise<ConnectionInfo> {
  return invoke<ConnectionInfo>("llm_test_connection", { providerId });
}

export function cancelChat(requestId: string): Promise<boolean> {
  return invoke<boolean>("llm_cancel", { requestId });
}

/** `content` is the answer; `reasoning` is a thinking model's reasoning. */
export type Channel = "content" | "reasoning";

export interface StreamChatOptions {
  providerId: string;
  /** Omit to use the provider's default model. */
  model?: string;
  messages: ChatMessage[];
  /** Attachments; Rust turns them into a system message. */
  contextRefs?: ContextRef[];
  /** Search the course for the last user message and add the passages (R5). */
  retrieval?: RetrievalRequest | null;
  onDelta: (delta: string, channel: Channel) => void;
}

export interface ChatHandle<S = ChatStarted> {
  requestId: string;
  /** Resolves once Rust accepted the request (model used, optional warning). */
  started: Promise<S>;
  /** Resolves when the stream ends (also on cancel); rejects on error. */
  done: Promise<ChatOutcome>;
  cancel: () => Promise<boolean>;
}

interface ChunkPayload { requestId: string; delta: string; channel?: Channel }
interface DonePayload extends ChatOutcome { requestId: string }
interface ErrorPayload { requestId: string; message: string }

/** Summary step (L5): `map` per transcript part, `reduce` per merge, then `final`. */
export type SummaryStage = "map" | "reduce" | "final";
export interface SummaryProgress { stage: SummaryStage; done: number; total: number }
interface ProgressPayload extends SummaryProgress { requestId: string }

export interface SummaryStarted {
  model: string;
  warning: string | null;
  /** Map steps; 1 when the transcript fits in one request. */
  parts: number;
  transcriptTokens: number;
  contextWindow: number;
}

export interface SummarizeOptions {
  providerId: string;
  model?: string;
  mediaPath: string;
  onDelta: (delta: string, channel: Channel) => void;
  onProgress: (p: SummaryProgress) => void;
}

function newRequestId(): string {
  return `chat-${crypto.randomUUID()}`;
}

/**
 * Run a streamed request. Listeners are attached before the command is sent,
 * so no event is missed; they are removed when the stream ends.
 */
function startStream<S>(
  command: string,
  args: Record<string, unknown>,
  onDelta: (delta: string, channel: Channel) => void,
  onProgress?: (p: SummaryProgress) => void,
): ChatHandle<S> {
  const requestId = newRequestId();
  let resolveDone!: (o: ChatOutcome) => void;
  let rejectDone!: (e: Error) => void;
  const done = new Promise<ChatOutcome>((res, rej) => {
    resolveDone = res;
    rejectDone = rej;
  });

  const unlisteners: UnlistenFn[] = [];
  const cleanup = () => unlisteners.splice(0).forEach((u) => u());

  const started = (async () => {
    unlisteners.push(
      await listen<ChunkPayload>("llm:chunk", (e) => {
        if (e.payload.requestId === requestId) onDelta(e.payload.delta, e.payload.channel ?? "content");
      }),
      await listen<DonePayload>("llm:done", (e) => {
        if (e.payload.requestId !== requestId) return;
        cleanup();
        const { requestId: _id, ...outcome } = e.payload;
        resolveDone(outcome);
      }),
      await listen<ErrorPayload>("llm:error", (e) => {
        if (e.payload.requestId !== requestId) return;
        cleanup();
        rejectDone(new Error(e.payload.message));
      }),
    );
    if (onProgress) {
      unlisteners.push(
        await listen<ProgressPayload>("llm:progress", (e) => {
          if (e.payload.requestId !== requestId) return;
          const { requestId: _id, ...p } = e.payload;
          onProgress(p);
        }),
      );
    }
    try {
      return await invoke<S>(command, { requestId, ...args });
    } catch (err) {
      cleanup();
      const e = err instanceof Error ? err : new Error(String(err));
      rejectDone(e);
      throw e;
    }
  })();
  // `done` carries the failure; avoid an unhandled rejection on `started`.
  started.catch(() => {});

  return { requestId, started, done, cancel: () => cancelChat(requestId) };
}

/** Start a streamed chat. */
export function streamChat(opts: StreamChatOptions): ChatHandle {
  return startStream<ChatStarted>(
    "llm_chat",
    {
      providerId: opts.providerId,
      model: opts.model ?? null,
      messages: opts.messages,
      contextRefs: opts.contextRefs?.length ? opts.contextRefs : null,
      retrieval: opts.retrieval ?? null,
    },
    opts.onDelta,
  );
}

/** Summarize a transcript (L5, map-reduce in Rust); the summary streams like a chat reply. */
export function summarizeTranscript(opts: SummarizeOptions): ChatHandle<SummaryStarted> {
  return startStream<SummaryStarted>(
    "llm_summarize_transcript",
    { providerId: opts.providerId, model: opts.model ?? null, mediaPath: opts.mediaPath },
    opts.onDelta,
    opts.onProgress,
  );
}

// --- Embeddings (R1) ---------------------------------------------------------

/** Embedding provider/model/size; Rust-owned `appDataDir/embedding.json`. */
export interface EmbeddingSettings {
  /** A provider id from the AI Providers list (not Anthropic: it has no embeddings API). */
  providerId: string;
  model: string;
  /** Vector length requested from the server; null = the model's own size. */
  dimensions: number | null;
  /** Texts per request. */
  batchSize: number;
}

export interface EmbeddingSettingsView {
  settings: EmbeddingSettings;
  /**
   * The provider runs on this machine. If false, indexing a course sends its
   * whole text to that provider and needs an explicit per-course opt-in (R-D1).
   */
  local: boolean;
  /** Why the settings cannot be used now (provider deleted, Anthropic), else null. */
  problem: string | null;
}

export interface EmbedTestResult {
  providerId: string;
  model: string;
  dimensions: number;
  count: number;
  latencyMs: number;
  cancelled: boolean;
  /** Cosine similarity of the first two texts. */
  similarity: number | null;
  local: boolean;
  warning: string | null;
}

export function getEmbeddingSettings(): Promise<EmbeddingSettingsView> {
  return invoke<EmbeddingSettingsView>("llm_get_embedding_settings");
}

export function saveEmbeddingSettings(settings: EmbeddingSettings): Promise<EmbeddingSettingsView> {
  return invoke<EmbeddingSettingsView>("llm_save_embedding_settings", { settings });
}

/**
 * Embed a few sample texts (or `texts`) with `settings` (unsaved) or the saved
 * settings. `cancel()` stops it; the result then has `cancelled: true`.
 */
export function testEmbeddings(opts: { settings?: EmbeddingSettings; texts?: string[] } = {}): {
  requestId: string;
  result: Promise<EmbedTestResult>;
  cancel: () => Promise<boolean>;
} {
  const requestId = `embed-${crypto.randomUUID()}`;
  const result = invoke<EmbedTestResult>("llm_test_embeddings", {
    requestId,
    settings: opts.settings ?? null,
    texts: opts.texts ?? null,
  });
  return { requestId, result, cancel: () => cancelChat(requestId) };
}
