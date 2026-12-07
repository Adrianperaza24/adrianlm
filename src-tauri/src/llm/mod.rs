//! LLM bridge (roadmap Phase 4, L1).
//!
//! In-process HTTP client; no sidecar (D2). A [`Provider`] describes one wire
//! protocol: how to build the chat and model-list requests and how to decode
//! the streamed response. Transport, cancellation and error mapping live in
//! [`stream_chat`] and [`list_models`], shared by every provider.
//!
//! Adapters: [`ollama::OllamaNative`] (`/api/chat`, sets `num_ctx`; default
//! for Ollama), [`openai::OpenAiCompatible`] (`/chat/completions`; LM
//! Studio, llama.cpp server, OpenAI, OpenRouter, Groq) and
//! [`anthropic::Anthropic`] (`/messages`, L6).
//!
//! Embeddings (R1, [`embed`]): Ollama `/api/embed` and OpenAI-compatible
//! `/embeddings`; Anthropic has none. Settings in [`embed_settings`].
//!
//! Provider configs are Rust-owned (`appDataDir/llm_providers.json`, see
//! [`config`], written only by [`registry`]), not part of the frontend-written
//! `settings.json`: the base URL decides where prompts and API keys are sent.
//! API keys are in the OS keychain ([`secrets`]) and never reach the frontend.

pub mod anthropic;
pub mod commands;
pub mod config;
pub mod context;
pub mod embed;
pub mod embed_settings;
mod lines;
mod sse;
pub mod ollama;
pub mod openai;
pub mod registry;
pub mod secrets;
pub mod summarize;

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures_util::StreamExt;
use reqwest::{Client, RequestBuilder};
use serde::{Deserialize, Serialize};
use tokio_util::sync::CancellationToken;

use config::{ProviderConfig, ProviderKind};
use registry::Registry;

/// Bytes of an error response body kept for the error message.
const MAX_ERROR_BODY: usize = 2048;
/// Upper bound on a model-list response.
const MAX_MODELS_BODY: usize = 4 * 1024 * 1024;

// ---------------------------------------------------------------------------
// Types
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    System,
    User,
    Assistant,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChatMessage {
    pub role: Role,
    pub content: String,
}

#[derive(Debug, Clone, Default)]
pub struct ChatRequest {
    pub model: String,
    pub messages: Vec<ChatMessage>,
    /// Cap on generated tokens (Ollama `num_predict`, OpenAI `max_tokens`).
    pub max_tokens: Option<u32>,
    /// Thinking on/off where the protocol supports it (Ollama `think`).
    /// None leaves the model's default.
    pub think: Option<bool>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Usage {
    pub input_tokens: Option<u64>,
    pub output_tokens: Option<u64>,
}

/// Which part of the answer a text fragment belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Channel {
    /// The answer.
    Content,
    /// A thinking model's reasoning (Ollama `message.thinking`,
    /// OpenAI-compatible `delta.reasoning_content` / `delta.reasoning`).
    Reasoning,
}

/// One decoded item of a streamed response.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StreamEvent {
    Delta(String),
    Reasoning(String),
    Done {
        finish_reason: Option<String>,
        usage: Option<Usage>,
    },
}

/// Result of a chat stream that ended without an error.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatOutcome {
    pub finish_reason: Option<String>,
    pub usage: Option<Usage>,
    pub cancelled: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LlmError {
    /// Unknown provider id, bad request id, empty messages, …
    Invalid(String),
    /// Connection refused, DNS, TLS, timeout.
    Network(String),
    /// The server answered with an error status or an error object.
    Api { status: Option<u16>, message: String },
    /// The response did not match the protocol.
    Protocol(String),
}

impl std::fmt::Display for LlmError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            LlmError::Invalid(m) => write!(f, "{m}"),
            LlmError::Network(m) => write!(f, "Connection failed: {m}"),
            LlmError::Api { status: Some(s), message } => write!(f, "Provider error ({s}): {message}"),
            LlmError::Api { status: None, message } => write!(f, "Provider error: {message}"),
            LlmError::Protocol(m) => write!(f, "Unexpected response: {m}"),
        }
    }
}

impl From<LlmError> for String {
    fn from(e: LlmError) -> String {
        e.to_string()
    }
}

fn network_error(e: reqwest::Error) -> LlmError {
    // reqwest's Display omits the cause ("error sending request"); include it.
    let mut msg = e.to_string();
    let mut src = std::error::Error::source(&e);
    while let Some(s) = src {
        msg.push_str(": ");
        msg.push_str(&s.to_string());
        src = s.source();
    }
    LlmError::Network(msg)
}

// ---------------------------------------------------------------------------
// Provider trait
// ---------------------------------------------------------------------------

/// Incremental decoder for one streamed response body.
pub trait StreamDecoder: Send {
    /// Feed the next bytes; returns the events they complete.
    fn feed(&mut self, bytes: &[u8]) -> Result<Vec<StreamEvent>, LlmError>;
    /// Called once the body ended. Must yield `Done` if the protocol's end
    /// marker was seen, or fail if the stream was cut off.
    fn finish(&mut self) -> Result<Vec<StreamEvent>, LlmError>;
}

/// One wire protocol. Synchronous and object-safe; the HTTP round trip is in
/// [`stream_chat`] / [`list_models`].
pub trait Provider: Send + Sync {
    fn chat_request(&self, client: &Client, req: &ChatRequest) -> RequestBuilder;
    fn models_request(&self, client: &Client) -> RequestBuilder;
    fn parse_models(&self, body: &[u8]) -> Result<Vec<String>, LlmError>;
    fn decoder(&self) -> Box<dyn StreamDecoder>;

    /// Embeddings request for one batch (R1). Protocols without an
    /// embeddings API keep the default, which refuses.
    fn embed_request(
        &self,
        _client: &Client,
        _model: &str,
        _input: &[String],
        _dimensions: Option<u32>,
    ) -> Result<RequestBuilder, LlmError> {
        Err(LlmError::Invalid("This provider does not support embeddings".into()))
    }
    /// Vectors of one embeddings response, in input order (not normalised).
    fn parse_embeddings(&self, _body: &[u8]) -> Result<Vec<Vec<f32>>, LlmError> {
        Err(LlmError::Invalid("This provider does not support embeddings".into()))
    }
}

/// Build the adapter for a config. `api_key` comes from the keychain.
pub fn provider_for(cfg: &ProviderConfig, api_key: Option<String>) -> Box<dyn Provider> {
    match cfg.kind {
        ProviderKind::OllamaNative => Box::new(ollama::OllamaNative::new(&cfg.base_url, cfg.num_ctx)),
        ProviderKind::OpenAiCompatible => {
            Box::new(openai::OpenAiCompatible::new(&cfg.base_url, api_key))
        }
        ProviderKind::Anthropic => Box::new(anthropic::Anthropic::new(&cfg.base_url, api_key)),
    }
}

/// `base` without trailing slashes, then `path`.
pub(crate) fn join_url(base: &str, path: &str) -> String {
    format!("{}{}", base.trim_end_matches('/'), path)
}

// ---------------------------------------------------------------------------
// Transport
// ---------------------------------------------------------------------------

pub fn build_client() -> Client {
    Client::builder()
        .connect_timeout(Duration::from_secs(10))
        // Gap between body reads. Generous: a local model may take a while to
        // load before the first token.
        .read_timeout(Duration::from_secs(300))
        // Never follow a redirect: credentials must reach only the configured host.
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .expect("Failed to build HTTP client")
}

/// Map a non-2xx response to an error, reading a bounded part of the body.
async fn error_from_response(resp: reqwest::Response) -> LlmError {
    let status = resp.status().as_u16();
    let body = read_limited(resp, MAX_ERROR_BODY).await.unwrap_or_default();
    LlmError::Api { status: Some(status), message: error_message_from_body(&body) }
}

/// Pull a readable message out of an error body (`{"error": "..."}`,
/// `{"error": {"message": "..."}}`, or plain text).
pub(crate) fn error_message_from_body(body: &[u8]) -> String {
    if let Ok(v) = serde_json::from_slice::<serde_json::Value>(body) {
        if let Some(m) = error_message_from_json(&v) {
            return m;
        }
    }
    let text = String::from_utf8_lossy(body).trim().to_string();
    if text.is_empty() { "(empty response body)".into() } else { text }
}

/// `{"error": "..."}` or `{"error": {"message": "..."}}`, else None.
pub(crate) fn error_message_from_json(v: &serde_json::Value) -> Option<String> {
    let err = v.get("error")?;
    if let Some(s) = err.as_str() {
        return Some(s.to_string());
    }
    err.get("message").and_then(|m| m.as_str()).map(str::to_string)
}

/// Read at most `limit` bytes of the body (truncating the rest).
async fn read_limited(resp: reqwest::Response, limit: usize) -> Result<Vec<u8>, LlmError> {
    let mut out = Vec::new();
    let mut stream = resp.bytes_stream();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(network_error)?;
        let room = limit - out.len();
        out.extend_from_slice(&chunk[..chunk.len().min(room)]);
        if out.len() >= limit {
            break;
        }
    }
    Ok(out)
}

/// Fetch the provider's model list.
pub async fn list_models(client: &Client, provider: &dyn Provider) -> Result<Vec<String>, LlmError> {
    let resp = provider.models_request(client).send().await.map_err(network_error)?;
    if !resp.status().is_success() {
        return Err(error_from_response(resp).await);
    }
    let body = read_limited(resp, MAX_MODELS_BODY).await?;
    let mut models = provider.parse_models(&body)?;
    models.sort();
    models.dedup();
    Ok(models)
}

/// Run one streamed chat. `on_delta` gets each text fragment in order,
/// tagged with its [`Channel`].
/// Cancelling `cancel` drops the connection (the server stops generating)
/// and returns `Ok` with `cancelled: true`.
pub async fn stream_chat(
    client: &Client,
    provider: &dyn Provider,
    req: &ChatRequest,
    cancel: &CancellationToken,
    mut on_delta: impl FnMut(Channel, &str),
) -> Result<ChatOutcome, LlmError> {
    let cancelled = || Ok(ChatOutcome { cancelled: true, ..Default::default() });

    let send = provider.chat_request(client, req).send();
    let resp = tokio::select! {
        biased;
        _ = cancel.cancelled() => return cancelled(),
        r = send => r.map_err(network_error)?,
    };
    if !resp.status().is_success() {
        return Err(error_from_response(resp).await);
    }

    let mut decoder = provider.decoder();
    let mut body = resp.bytes_stream();
    let mut outcome = ChatOutcome::default();
    let mut done = false;

    let mut handle = |events: Vec<StreamEvent>, outcome: &mut ChatOutcome, done: &mut bool| {
        for ev in events {
            match ev {
                StreamEvent::Delta(s) if !*done => on_delta(Channel::Content, &s),
                StreamEvent::Reasoning(s) if !*done => on_delta(Channel::Reasoning, &s),
                StreamEvent::Delta(_) | StreamEvent::Reasoning(_) => {}
                StreamEvent::Done { finish_reason, usage } => {
                    outcome.finish_reason = finish_reason;
                    outcome.usage = usage;
                    *done = true;
                }
            }
        }
    };

    while !done {
        let next = tokio::select! {
            biased;
            _ = cancel.cancelled() => return cancelled(),
            n = body.next() => n,
        };
        match next {
            Some(chunk) => {
                let chunk = chunk.map_err(network_error)?;
                handle(decoder.feed(&chunk)?, &mut outcome, &mut done);
            }
            None => {
                handle(decoder.finish()?, &mut outcome, &mut done);
                if !done {
                    return Err(LlmError::Protocol("stream ended without a completion marker".into()));
                }
            }
        }
    }
    Ok(outcome)
}

// ---------------------------------------------------------------------------
// Managed state
// ---------------------------------------------------------------------------

/// Tauri managed state for the LLM bridge.
pub struct LlmState {
    pub client: Client,
    pub registry: Arc<Registry>,
    /// Running chats by request id.
    pub active: Arc<Mutex<HashMap<String, CancellationToken>>>,
    /// Embedding provider/model/dimensions (R1), `appDataDir/embedding.json`.
    pub embedding: Arc<embed_settings::EmbeddingStore>,
}

impl LlmState {
    pub fn new(registry: Registry, embedding: embed_settings::EmbeddingStore) -> Self {
        Self {
            client: build_client(),
            registry: Arc::new(registry),
            active: Arc::new(Mutex::new(HashMap::new())),
            embedding: Arc::new(embedding),
        }
    }

    /// Config plus adapter with its key loaded. The keychain read runs on a
    /// blocking thread (it may show a system prompt).
    pub async fn provider(&self, id: &str) -> Result<(ProviderConfig, Box<dyn Provider>), LlmError> {
        let cfg = self.registry.get(id)?;
        let reg = self.registry.clone();
        let c = cfg.clone();
        let key = tauri::async_runtime::spawn_blocking(move || reg.api_key(&c))
            .await
            .map_err(|e| LlmError::Invalid(e.to_string()))??;
        let provider = provider_for(&cfg, key);
        Ok((cfg, provider))
    }
}

#[cfg(test)]
mod tests;
