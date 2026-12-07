import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";

/**
 * LLM bridge (roadmap L1). Requests, keys and streaming live in Rust
 * (`src-tauri/src/llm/`); this module only wraps the commands and events.
 */

export type ProviderKind = "ollama_native" | "openai_compatible";

export interface ProviderConfig {
  id: string;
  kind: ProviderKind;
  label: string;
  baseUrl: string;
  defaultModel: string | null;
  numCtx: number | null;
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

export interface ChatStarted {
  model: string;
  warning: string | null;
}

export interface ConnectionInfo {
  modelCount: number;
  latencyMs: number;
}

export function listProviders(): Promise<ProviderConfig[]> {
  return invoke<ProviderConfig[]>("llm_list_providers");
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

export interface StreamChatOptions {
  providerId: string;
  /** Omit to use the provider's default model. */
  model?: string;
  messages: ChatMessage[];
  onDelta: (delta: string) => void;
}

export interface ChatHandle {
  requestId: string;
  /** Resolves once Rust accepted the request (model used, optional warning). */
  started: Promise<ChatStarted>;
  /** Resolves when the stream ends (also on cancel); rejects on error. */
  done: Promise<ChatOutcome>;
  cancel: () => Promise<boolean>;
}

interface ChunkPayload { requestId: string; delta: string }
interface DonePayload extends ChatOutcome { requestId: string }
interface ErrorPayload { requestId: string; message: string }

function newRequestId(): string {
  return `chat-${crypto.randomUUID()}`;
}

/**
 * Start a streamed chat. Listeners are attached before the command is sent,
 * so no chunk is missed; they are removed when the stream ends.
 */
export function streamChat(opts: StreamChatOptions): ChatHandle {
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
        if (e.payload.requestId === requestId) opts.onDelta(e.payload.delta);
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
    try {
      return await invoke<ChatStarted>("llm_chat", {
        requestId,
        providerId: opts.providerId,
        model: opts.model ?? null,
        messages: opts.messages,
      });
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
