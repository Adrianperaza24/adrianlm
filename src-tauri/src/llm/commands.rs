//! Tauri commands for the LLM bridge (L1).
//!
//! Streaming: `llm_chat` returns as soon as the request is accepted; output
//! arrives as events keyed by `requestId`:
//! - `llm:chunk` `{ requestId, delta }`
//! - `llm:done`  `{ requestId, finishReason, usage, cancelled }`
//! - `llm:error` `{ requestId, message }`
//!
//! Exactly one of `llm:done` / `llm:error` ends every accepted request.

use std::time::Instant;

use serde::Serialize;
use tauri::Emitter;
use tokio_util::sync::CancellationToken;

use super::config::ProviderConfig;
use super::{list_models, provider_for, stream_chat, ChatMessage, ChatRequest, LlmError, LlmState};
use crate::commands::TranscriptionJobs;

type Llm<'a> = tauri::State<'a, LlmState>;

const MAX_REQUEST_ID_LEN: usize = 128;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectionInfo {
    pub model_count: usize,
    pub latency_ms: u64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatStarted {
    /// Model actually used (the provider default when none was given).
    pub model: String,
    /// Non-blocking warning, e.g. a local model while transcription runs.
    pub warning: Option<String>,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct ChunkEvent<'a> {
    request_id: &'a str,
    delta: &'a str,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct DoneEvent<'a> {
    request_id: &'a str,
    #[serde(flatten)]
    outcome: super::ChatOutcome,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct ErrorEvent<'a> {
    request_id: &'a str,
    message: String,
}

/// Provider configs (no secrets; keys are L2 and never leave Rust).
#[tauri::command]
pub fn llm_list_providers(llm: Llm<'_>) -> Result<Vec<ProviderConfig>, String> {
    Ok(llm
        .providers
        .read()
        .map_err(|_| "provider list unavailable".to_string())?
        .clone())
}

#[tauri::command]
pub async fn llm_list_models(llm: Llm<'_>, provider_id: String) -> Result<Vec<String>, String> {
    let cfg = llm.provider_config(&provider_id)?;
    let provider = provider_for(&cfg, None);
    Ok(list_models(&llm.client, provider.as_ref()).await?)
}

/// Reachability check: lists models and reports the round-trip time.
#[tauri::command]
pub async fn llm_test_connection(llm: Llm<'_>, provider_id: String) -> Result<ConnectionInfo, String> {
    let cfg = llm.provider_config(&provider_id)?;
    let provider = provider_for(&cfg, None);
    let start = Instant::now();
    let models = list_models(&llm.client, provider.as_ref()).await?;
    Ok(ConnectionInfo {
        model_count: models.len(),
        latency_ms: start.elapsed().as_millis() as u64,
    })
}

#[tauri::command]
pub async fn llm_chat(
    app: tauri::AppHandle,
    llm: Llm<'_>,
    jobs: tauri::State<'_, TranscriptionJobs>,
    request_id: String,
    provider_id: String,
    model: Option<String>,
    messages: Vec<ChatMessage>,
) -> Result<ChatStarted, String> {
    validate_request_id(&request_id)?;
    if messages.is_empty() {
        return Err(LlmError::Invalid("No messages".into()).into());
    }
    let cfg = llm.provider_config(&provider_id)?;
    let model = model
        .filter(|m| !m.trim().is_empty())
        .or_else(|| cfg.default_model.clone())
        .ok_or_else(|| LlmError::Invalid("No model selected".into()))?;

    let warning = (is_local(&cfg) && transcription_running(&jobs)).then(|| {
        "A transcription is running; a local model will compete with it for memory and may be slow."
            .to_string()
    });

    let token = CancellationToken::new();
    {
        let mut active = llm.active.lock().map_err(|_| "request table unavailable")?;
        if active.contains_key(&request_id) {
            return Err(LlmError::Invalid(format!("Request {request_id} is already running")).into());
        }
        active.insert(request_id.clone(), token.clone());
    }

    let provider = provider_for(&cfg, None);
    let client = llm.client.clone();
    let active = llm.active.clone();
    let req = ChatRequest { model: model.clone(), messages };

    tauri::async_runtime::spawn(async move {
        // Removes the entry however the task ends.
        let _guard = ActiveGuard { active, id: request_id.clone() };
        let result = stream_chat(&client, provider.as_ref(), &req, &token, |delta| {
            let _ = app.emit("llm:chunk", ChunkEvent { request_id: &request_id, delta });
        })
        .await;
        match result {
            Ok(outcome) => {
                let _ = app.emit("llm:done", DoneEvent { request_id: &request_id, outcome });
            }
            Err(e) => {
                let _ = app.emit("llm:error", ErrorEvent { request_id: &request_id, message: e.to_string() });
            }
        }
    });

    Ok(ChatStarted { model, warning })
}

/// Stop a running chat. Returns false if it was not running (already ended).
#[tauri::command]
pub fn llm_cancel(llm: Llm<'_>, request_id: String) -> Result<bool, String> {
    let active = llm.active.lock().map_err(|_| "request table unavailable")?;
    Ok(match active.get(&request_id) {
        Some(token) => {
            token.cancel();
            true
        }
        None => false,
    })
}

struct ActiveGuard {
    active: std::sync::Arc<std::sync::Mutex<std::collections::HashMap<String, CancellationToken>>>,
    id: String,
}

impl Drop for ActiveGuard {
    fn drop(&mut self) {
        if let Ok(mut a) = self.active.lock() {
            a.remove(&self.id);
        }
    }
}

pub(crate) fn validate_request_id(id: &str) -> Result<(), String> {
    let ok = !id.is_empty()
        && id.len() <= MAX_REQUEST_ID_LEN
        && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
    if ok { Ok(()) } else { Err(LlmError::Invalid("Invalid request id".into()).into()) }
}

/// Loopback host: the model runs on this machine.
pub(crate) fn is_local(cfg: &ProviderConfig) -> bool {
    let Ok(url) = reqwest::Url::parse(&cfg.base_url) else { return false };
    let Some(host) = url.host_str() else { return false };
    let host = host.trim_start_matches('[').trim_end_matches(']');
    match host.parse::<std::net::IpAddr>() {
        Ok(ip) => ip.is_loopback(),
        Err(_) => host.eq_ignore_ascii_case("localhost"),
    }
}

fn transcription_running(jobs: &TranscriptionJobs) -> bool {
    jobs.0.lock().map(|m| !m.is_empty()).unwrap_or(false)
}
