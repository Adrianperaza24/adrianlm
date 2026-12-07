import { invoke } from "@tauri-apps/api/core";

/**
 * Hugging Face token for speaker diarization. Stored in the OS keychain by
 * Rust (`src-tauri/src/hf_token.rs`); the frontend can set, clear or ask
 * whether one is stored, but never reads it back.
 */

export function hfTokenStatus(): Promise<boolean> {
  return invoke<boolean>("hf_token_status");
}

export function setHfToken(value: string): Promise<void> {
  return invoke<void>("hf_token_set", { value });
}

export function clearHfToken(): Promise<void> {
  return invoke<void>("hf_token_clear");
}
