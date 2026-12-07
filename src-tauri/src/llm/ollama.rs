//! Ollama native API (`/api/chat`, `/api/tags`, `/api/embed`).
//!
//! Used instead of Ollama's OpenAI-compatible endpoint because only the
//! native API accepts `options.num_ctx` per request (roadmap §3, L-D3).
//! Responses stream as NDJSON: one JSON object per line, the last with
//! `"done": true`.

use reqwest::{Client, RequestBuilder};
use serde_json::{json, Value};

use super::lines::LineBuffer;
use super::{join_url, ChatRequest, LlmError, Provider, StreamDecoder, StreamEvent, Usage};

pub struct OllamaNative {
    base_url: String,
    num_ctx: Option<u32>,
}

impl OllamaNative {
    pub fn new(base_url: &str, num_ctx: Option<u32>) -> Self {
        Self { base_url: base_url.to_string(), num_ctx }
    }

    pub fn chat_body(&self, req: &ChatRequest) -> Value {
        let mut body = json!({
            "model": req.model,
            "messages": req.messages,
            "stream": true,
        });
        let mut options = serde_json::Map::new();
        if let Some(n) = self.num_ctx {
            options.insert("num_ctx".into(), json!(n));
        }
        if let Some(n) = req.max_tokens {
            options.insert("num_predict".into(), json!(n));
        }
        if !options.is_empty() {
            body["options"] = Value::Object(options);
        }
        if let Some(t) = req.think {
            body["think"] = json!(t);
        }
        body
    }
}

impl Provider for OllamaNative {
    fn chat_request(&self, client: &Client, req: &ChatRequest) -> RequestBuilder {
        client.post(join_url(&self.base_url, "/api/chat")).json(&self.chat_body(req))
    }

    fn models_request(&self, client: &Client) -> RequestBuilder {
        client.get(join_url(&self.base_url, "/api/tags"))
    }

    fn parse_models(&self, body: &[u8]) -> Result<Vec<String>, LlmError> {
        let v: Value = serde_json::from_slice(body)
            .map_err(|e| LlmError::Protocol(format!("model list: {e}")))?;
        let models = v
            .get("models")
            .and_then(Value::as_array)
            .ok_or_else(|| LlmError::Protocol("model list: missing \"models\"".into()))?;
        Ok(models
            .iter()
            .filter_map(|m| m.get("name").or_else(|| m.get("model")))
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect())
    }

    fn decoder(&self) -> Box<dyn StreamDecoder> {
        Box::new(NdjsonDecoder::default())
    }

    fn embed_request(
        &self,
        client: &Client,
        model: &str,
        input: &[String],
        dimensions: Option<u32>,
    ) -> Result<RequestBuilder, LlmError> {
        Ok(client.post(join_url(&self.base_url, "/api/embed")).json(&embed_body(model, input, dimensions)))
    }

    fn parse_embeddings(&self, body: &[u8]) -> Result<Vec<Vec<f32>>, LlmError> {
        super::embed::parse_ollama(body)
    }
}

/// `{model, input, dimensions?}`: the same body for Ollama `/api/embed` and
/// OpenAI-compatible `/embeddings`.
pub(crate) fn embed_body(model: &str, input: &[String], dimensions: Option<u32>) -> Value {
    let mut body = json!({ "model": model, "input": input });
    if let Some(d) = dimensions {
        body["dimensions"] = json!(d);
    }
    body
}

#[derive(Default)]
pub struct NdjsonDecoder {
    lines: LineBuffer,
    done: bool,
}

impl NdjsonDecoder {
    fn line(&mut self, line: &str, out: &mut Vec<StreamEvent>) -> Result<(), LlmError> {
        let line = line.trim();
        if line.is_empty() || self.done {
            return Ok(());
        }
        let v: Value = serde_json::from_str(line)
            .map_err(|e| LlmError::Protocol(format!("invalid JSON line: {e}")))?;
        if let Some(msg) = super::error_message_from_json(&v) {
            return Err(LlmError::Api { status: None, message: msg });
        }
        if let Some(text) = v.pointer("/message/thinking").and_then(Value::as_str) {
            if !text.is_empty() {
                out.push(StreamEvent::Reasoning(text.to_string()));
            }
        }
        if let Some(text) = v.pointer("/message/content").and_then(Value::as_str) {
            if !text.is_empty() {
                out.push(StreamEvent::Delta(text.to_string()));
            }
        }
        if v.get("done").and_then(Value::as_bool) == Some(true) {
            self.done = true;
            let usage = Usage {
                input_tokens: v.get("prompt_eval_count").and_then(Value::as_u64),
                output_tokens: v.get("eval_count").and_then(Value::as_u64),
            };
            let has_usage = usage.input_tokens.is_some() || usage.output_tokens.is_some();
            out.push(StreamEvent::Done {
                finish_reason: v.get("done_reason").and_then(Value::as_str).map(str::to_string),
                usage: has_usage.then_some(usage),
            });
        }
        Ok(())
    }
}

impl StreamDecoder for NdjsonDecoder {
    fn feed(&mut self, bytes: &[u8]) -> Result<Vec<StreamEvent>, LlmError> {
        let mut out = Vec::new();
        for line in self.lines.push(bytes)? {
            self.line(&line, &mut out)?;
        }
        Ok(out)
    }

    fn finish(&mut self) -> Result<Vec<StreamEvent>, LlmError> {
        let mut out = Vec::new();
        if let Some(rest) = self.lines.take_rest()? {
            self.line(&rest, &mut out)?;
        }
        Ok(out)
    }
}
