//! Anthropic Messages API (`/messages`, `/models`), roadmap L6.
//!
//! `base_url` includes the version prefix: `https://api.anthropic.com/v1`.
//! Differences from Chat Completions that this adapter absorbs:
//! - system prompts are a top-level `system` field, not messages;
//! - consecutive messages of one role are merged (the API wants turns);
//! - `max_tokens` is required;
//! - the key goes in `x-api-key`, plus an `anthropic-version` header;
//! - the stream is typed SSE events (`message_start`, `content_block_delta`
//!   with `text_delta` / `thinking_delta`, `message_delta`, `message_stop`,
//!   `error`, `ping`).

use reqwest::{Client, RequestBuilder};
use serde_json::{json, Value};

use super::sse::SseParser;
use super::{join_url, ChatRequest, LlmError, Provider, Role, StreamDecoder, StreamEvent, Usage};

pub const API_VERSION: &str = "2023-06-01";
/// Output cap when the request sets none (the API requires one).
pub const DEFAULT_MAX_TOKENS: u32 = 8192;

pub struct Anthropic {
    base_url: String,
    api_key: Option<String>,
}

impl Anthropic {
    pub fn new(base_url: &str, api_key: Option<String>) -> Self {
        Self { base_url: base_url.to_string(), api_key }
    }

    pub fn chat_body(&self, req: &ChatRequest) -> Value {
        let mut system: Vec<&str> = Vec::new();
        let mut turns: Vec<(&'static str, String)> = Vec::new();
        for m in &req.messages {
            if m.content.trim().is_empty() {
                continue; // the API rejects empty content
            }
            let role = match m.role {
                Role::System => {
                    system.push(&m.content);
                    continue;
                }
                Role::User => "user",
                Role::Assistant => "assistant",
            };
            match turns.last_mut() {
                Some((r, text)) if *r == role => {
                    text.push_str("\n\n");
                    text.push_str(&m.content);
                }
                _ => turns.push((role, m.content.clone())),
            }
        }
        let messages: Vec<Value> = turns.into_iter().map(|(role, content)| json!({ "role": role, "content": content })).collect();
        let mut body = json!({
            "model": req.model,
            "max_tokens": req.max_tokens.unwrap_or(DEFAULT_MAX_TOKENS),
            "messages": messages,
            "stream": true,
        });
        if !system.is_empty() {
            body["system"] = json!(system.join("\n\n"));
        }
        body
    }

    fn headers(&self, rb: RequestBuilder) -> RequestBuilder {
        let rb = rb.header("anthropic-version", API_VERSION);
        match &self.api_key {
            Some(k) if !k.is_empty() => rb.header("x-api-key", k),
            _ => rb,
        }
    }
}

impl Provider for Anthropic {
    fn chat_request(&self, client: &Client, req: &ChatRequest) -> RequestBuilder {
        self.headers(
            client
                .post(join_url(&self.base_url, "/messages"))
                .header("Accept", "text/event-stream")
                .json(&self.chat_body(req)),
        )
    }

    fn models_request(&self, client: &Client) -> RequestBuilder {
        self.headers(client.get(join_url(&self.base_url, "/models?limit=1000")))
    }

    fn parse_models(&self, body: &[u8]) -> Result<Vec<String>, LlmError> {
        let v: Value = serde_json::from_slice(body)
            .map_err(|e| LlmError::Protocol(format!("model list: {e}")))?;
        let data = v
            .get("data")
            .and_then(Value::as_array)
            .ok_or_else(|| LlmError::Protocol("model list: missing \"data\"".into()))?;
        Ok(data
            .iter()
            .filter_map(|m| m.get("id").and_then(Value::as_str))
            .map(str::to_string)
            .collect())
    }

    fn decoder(&self) -> Box<dyn StreamDecoder> {
        Box::new(AnthropicDecoder::default())
    }

    fn embed_request(
        &self,
        _client: &Client,
        _model: &str,
        _input: &[String],
        _dimensions: Option<u32>,
    ) -> Result<RequestBuilder, LlmError> {
        Err(LlmError::Invalid(EMBEDDINGS_UNSUPPORTED.into()))
    }
}

/// Anthropic offers chat only (scope R-D1).
pub const EMBEDDINGS_UNSUPPORTED: &str =
    "Anthropic has no embeddings API. Choose Ollama (local) or an OpenAI-compatible provider for embeddings.";

#[derive(Default)]
pub struct AnthropicDecoder {
    sse: SseParser,
    finish_reason: Option<String>,
    usage: Usage,
    done: bool,
}

impl AnthropicDecoder {
    fn take_usage(&mut self) -> Option<Usage> {
        let u = std::mem::take(&mut self.usage);
        (u.input_tokens.is_some() || u.output_tokens.is_some()).then_some(u)
    }

    fn record_usage(&mut self, u: Option<&Value>) {
        let Some(u) = u else { return };
        if let Some(n) = u.get("input_tokens").and_then(Value::as_u64) {
            self.usage.input_tokens = Some(n);
        }
        if let Some(n) = u.get("output_tokens").and_then(Value::as_u64) {
            self.usage.output_tokens = Some(n);
        }
    }

    fn event(&mut self, name: Option<&str>, data: &str, out: &mut Vec<StreamEvent>) -> Result<(), LlmError> {
        if self.done {
            return Ok(());
        }
        let v: Value = serde_json::from_str(data)
            .map_err(|e| LlmError::Protocol(format!("invalid event data: {e}")))?;
        let kind = v.get("type").and_then(Value::as_str).or(name).unwrap_or("");
        match kind {
            "error" => {
                let message = super::error_message_from_json(&v).unwrap_or_else(|| data.to_string());
                return Err(LlmError::Api { status: None, message });
            }
            "message_start" => self.record_usage(v.pointer("/message/usage")),
            "content_block_delta" => {
                let delta = v.get("delta");
                let ty = delta.and_then(|d| d.get("type")).and_then(Value::as_str);
                match ty {
                    Some("text_delta") => {
                        if let Some(t) = delta.and_then(|d| d.get("text")).and_then(Value::as_str).filter(|t| !t.is_empty()) {
                            out.push(StreamEvent::Delta(t.to_string()));
                        }
                    }
                    Some("thinking_delta") => {
                        if let Some(t) = delta.and_then(|d| d.get("thinking")).and_then(Value::as_str).filter(|t| !t.is_empty()) {
                            out.push(StreamEvent::Reasoning(t.to_string()));
                        }
                    }
                    _ => {} // signature_delta, input_json_delta, …
                }
            }
            "message_delta" => {
                if let Some(r) = v.pointer("/delta/stop_reason").and_then(Value::as_str) {
                    self.finish_reason = Some(r.to_string());
                }
                self.record_usage(v.get("usage"));
            }
            "message_stop" => {
                self.done = true;
                let usage = self.take_usage();
                out.push(StreamEvent::Done { finish_reason: self.finish_reason.take(), usage });
            }
            _ => {} // ping, content_block_start/stop
        }
        Ok(())
    }
}

impl StreamDecoder for AnthropicDecoder {
    fn feed(&mut self, bytes: &[u8]) -> Result<Vec<StreamEvent>, LlmError> {
        let mut out = Vec::new();
        for ev in self.sse.feed(bytes)? {
            self.event(ev.event.as_deref(), &ev.data, &mut out)?;
        }
        Ok(out)
    }

    /// No `message_stop` → no `Done`: a cut-off stream is an error.
    fn finish(&mut self) -> Result<Vec<StreamEvent>, LlmError> {
        let mut out = Vec::new();
        for ev in self.sse.finish()? {
            self.event(ev.event.as_deref(), &ev.data, &mut out)?;
        }
        Ok(out)
    }
}
