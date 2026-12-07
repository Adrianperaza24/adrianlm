import { invoke } from "@tauri-apps/api/core";
import type { ContextRef, Usage } from "./llm";

/**
 * Saved assistant chats (roadmap L7). Rust owns the files:
 * `<course>/.adrianlm/chats/<id>.json`, or `appDataDir/chats/` for global chats.
 */

export type ChatScope = { kind: "course"; path: string } | { kind: "global" };

export interface StoredMessage {
  id: string;
  role: "user" | "assistant";
  content: string;
  reasoning: string;
  status: "done" | "cancelled" | "error";
  error?: string;
  model?: string;
  usage?: Usage | null;
  parts?: number;
  source?: string;
  /** Passages "Search course" used (R5), without their text. */
  retrieved?: StoredRetrieval;
}

export interface StoredRetrieval {
  mode: "hybrid" | "keyword" | "none";
  tokens: number;
  warning?: string;
  passages: { path: string; kind: "note" | "transcript" | "pdf"; anchor?: string; label: string; start?: number; end?: number }[];
}

export interface Chat {
  version: number;
  id: string;
  title: string;
  createdAt: number;
  updatedAt: number;
  providerId: string | null;
  model: string | null;
  attachments: ContextRef[];
  /** "Search course" was on (R5). Missing in older chats. */
  searchCourse?: boolean;
  messages: StoredMessage[];
}

export interface ChatSummary {
  id: string;
  title: string;
  createdAt: number;
  updatedAt: number;
  messageCount: number;
  model: string | null;
}

export interface ChatMeta {
  title?: string | null;
  providerId: string | null;
  model: string | null;
  attachments: ContextRef[];
  searchCourse: boolean;
}

export function newChatId(): string {
  return `chat-${crypto.randomUUID()}`;
}

export function sameScope(a: ChatScope | null | undefined, b: ChatScope | null | undefined): boolean {
  if (!a || !b) return a === b;
  return a.kind === b.kind && (a.kind === "global" || a.path === (b as { path: string }).path);
}

export function scopeLabel(s: ChatScope): string {
  return s.kind === "global" ? "Global chats" : (s.path.split("/").pop() ?? s.path);
}

/** "just now", "5 min ago", "3 h ago", "yesterday", else a date. */
export function relativeTime(ms: number, now = Date.now()): string {
  const s = Math.max(0, Math.round((now - ms) / 1000));
  if (s < 60) return "just now";
  if (s < 3600) return `${Math.floor(s / 60)} min ago`;
  if (s < 86_400) return `${Math.floor(s / 3600)} h ago`;
  if (s < 2 * 86_400) return "yesterday";
  return new Date(ms).toLocaleDateString(undefined, { day: "numeric", month: "short", year: "numeric" });
}

export function listChats(scope: ChatScope): Promise<ChatSummary[]> {
  return invoke<ChatSummary[]>("chat_list", { scope });
}

export function loadChat(scope: ChatScope, id: string): Promise<Chat> {
  return invoke<Chat>("chat_load", { scope, id });
}

export function appendChat(scope: ChatScope, id: string, meta: ChatMeta, messages: StoredMessage[]): Promise<ChatSummary> {
  return invoke<ChatSummary>("chat_append", { scope, id, meta, messages });
}

export function renameChat(scope: ChatScope, id: string, title: string): Promise<string> {
  return invoke<string>("chat_rename", { scope, id, title });
}

export function deleteChat(scope: ChatScope, id: string): Promise<void> {
  return invoke<void>("chat_delete", { scope, id });
}
