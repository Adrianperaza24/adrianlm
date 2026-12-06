import { beforeEach, vi } from "vitest";
import { resetInvoke } from "./tauri";

// The Tauri IPC boundary. Every module under test talks to Rust through
// `invoke`; tests script it per command via `mockCommands` (./tauri.ts).
// Any command a test did not script rejects, so unexpected IPC fails loudly.
vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn(),
  convertFileSrc: vi.fn((path: string) => `asset://localhost/${path}`),
}));

beforeEach(() => {
  resetInvoke();
});
