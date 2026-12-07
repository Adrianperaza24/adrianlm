//! OpenAI-compatible Chat Completions (`/chat/completions`, `/models`) and
//! embeddings (`/embeddings`).
//!
//! Covers LM Studio, llama.cpp server, OpenAI, OpenRouter, Groq and Ollama's
//! `/v1`. `base_url` includes the version prefix, e.g.
//! `http://127.0.0.1:1234/v1`. Responses stream as Server-Sent Events whose
//! `data:` payloads are JSON chunks, terminated by `data: [DONE]`.

use reqwest::{Client, RequestBuilder};
use serde_json::{json, Value};

use super::sse::SseParser;
use super::{join_url, ChatRequest, LlmError, Provider, StreamDecoder, StreamEvent, Usage};

pub struct OpenAiCompatible {
    base_url: String,
    api_key: Option<String>,
}

impl OpenAiCompatible {
    pub fn new(base_url: &str, api_key: Option<String>) -> Self {
        Self { base_url: base_url.to_string(), api_key }
    }

    pub fn chat_body(&self, req: &ChatRequest) -> Value {
        let mut body = json!({
            "model": req.model,
            "messages": req.messages,
            "stream": true,
        });
        if let Some(n) = req.max_tokens {
            body["max_tokens"] = json!(n);
        }
        body
    }

    fn auth(&self, rb: RequestBuilder) -> RequestBuilder {
        match &self.api_key {
            Some(k) if !k.is_empty() => rb.bearer_auth(k),
            _ => rb,
        }
    }
}

impl Provider for OpenAiCompatible {
    fn chat_request(&self, client: &Client, req: &ChatRequest) -> RequestBuilder {
        self.auth(
            client
                .post(join_url(&self.base_url, "/chat/completions"))
                .header("Accept", "text/event-stream")
                .json(&self.chat_body(req)),
        )
    }

    fn models_request(&self, client: &Client) -> RequestBuilder {
        self.auth(client.get(join_url(&self.base_url, "/models")))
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
        Box::new(SseDecoder::default())
    }

    fn embed_request(
        &self,
        client: &Client,
        model: &str,
        input: &[String],
        dimensions: Option<u32>,
    ) -> Result<RequestBuilder, LlmError> {
        Ok(self.auth(
            client
                .post(join_url(&self.base_url, "/embeddings"))
                .json(&super::ollama::embed_body(model, input, dimensions)),
        ))
    }

    fn parse_embeddings(&self, body: &[u8]) -> Result<Vec<Vec<f32>>, LlmError> {
        super::embed::parse_openai(body)
    }
}

/// Chat Completions chunks over SSE.
#[derive(Default)]
pub struct SseDecoder {
    sse: SseParser,
    finish_reason: Option<String>,
    usage: Option<Usage>,
    done: bool,
}

impl SseDecoder {
    fn event(&mut self, data: &str, out: &mut Vec<StreamEvent>) -> Result<(), LlmError> {
        if self.done {
            return Ok(());
        }
        if data.trim() == "[DONE]" {
            self.done = true;
            out.push(StreamEvent::Done {
                finish_reason: self.finish_reason.take(),
                usage: self.usage.take(),
            });
            return Ok(());
        }
        let v: Value = serde_json::from_str(data)
            .map_err(|e| LlmError::Protocol(format!("invalid event data: {e}")))?;
        if let Some(msg) = super::error_message_from_json(&v) {
            return Err(LlmError::Api { status: None, message: msg });
        }
        if let Some(choice) = v.pointer("/choices/0") {
            let reasoning = choice
                .pointer("/delta/reasoning_content")
                .or_else(|| choice.pointer("/delta/reasoning"))
                .and_then(Value::as_str);
            if let Some(text) = reasoning.filter(|t| !t.is_empty()) {
                out.push(StreamEvent::Reasoning(text.to_string()));
            }
            if let Some(text) = choice.pointer("/delta/content").and_then(Value::as_str) {
                if !text.is_empty() {
                    out.push(StreamEvent::Delta(text.to_string()));
                }
            }
            if let Some(r) = choice.get("finish_reason").and_then(Value::as_str) {
                self.finish_reason = Some(r.to_string());
            }
        }
        if let Some(u) = v.get("usage").filter(|u| u.is_object()) {
            self.usage = Some(Usage {
                input_tokens: u.get("prompt_tokens").and_then(Value::as_u64),
                output_tokens: u.get("completion_tokens").and_then(Value::as_u64),
            });
        }
        Ok(())
    }
}

impl StreamDecoder for SseDecoder {
    fn feed(&mut self, bytes: &[u8]) -> Result<Vec<StreamEvent>, LlmError> {
        let mut out = Vec::new();
        for ev in self.sse.feed(bytes)? {
            self.event(&ev.data, &mut out)?;
        }
        Ok(out)
    }

    fn finish(&mut self) -> Result<Vec<StreamEvent>, LlmError> {
        let mut out = Vec::new();
        for ev in self.sse.finish()? {
            self.event(&ev.data, &mut out)?;
        }
        // Some servers close without `[DONE]` after a final chunk that carries
        // finish_reason; accept that as a normal end.
        if !self.done && self.finish_reason.is_some() {
            self.done = true;
            out.push(StreamEvent::Done {
                finish_reason: self.finish_reason.take(),
                usage: self.usage.take(),
            });
        }
        Ok(out)
    }
}
