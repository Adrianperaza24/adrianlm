//! Tauri commands for the LLM bridge (L1).
//!
//! Streaming: `llm_chat` returns as soon as the request is accepted; output
//! arrives as events keyed by `requestId`:
//! - `llm:chunk` `{ requestId, delta, channel }` (`channel`: `content` | `reasoning`)
//! - `llm:done`  `{ requestId, finishReason, usage, cancelled }`
//! - `llm:error` `{ requestId, message }`
//!
//! - `llm:progress` `{ requestId, stage, done, total }` (summaries only)
//!
//! Exactly one of `llm:done` / `llm:error` ends every accepted request.
//!
//! Embeddings (R1): `llm_get_embedding_settings`, `llm_save_embedding_settings`
//! and `llm_test_embeddings` (awaited, no events; `llm_cancel` stops it).

use std::time::Instant;

use serde::Serialize;
use tauri::Emitter;
use tokio_util::sync::CancellationToken;

use super::config::{ProviderConfig, ProviderKind};
use super::embed;
use super::embed_settings::{self, EmbeddingSettings};
use super::summarize::{self, HttpCompleter, Progress};
use super::context::{self, ContextRef, ContextReport};
use super::registry::{KeyUpdate, ProviderInput, SaveResult};
use crate::workspace::WorkspaceState;
use super::{list_models, stream_chat, ChatMessage, ChatRequest, LlmError, LlmState};
use crate::commands::TranscriptionJobs;
use crate::retrieval::commands::{RetrievalRequest, SearchCache};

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
    /// What was attached, and what had to be cut (L4). None without attachments.
    pub context: Option<ContextReport>,
    /// What "Search course" added (R5). None when it was off.
    pub retrieval: Option<crate::retrieval::commands::Retrieval>,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct ChunkEvent<'a> {
    request_id: &'a str,
    delta: &'a str,
    channel: super::Channel,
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

/// Provider configs. No secrets: only `hasApiKey`; keys never leave Rust.
#[tauri::command]
pub fn llm_list_providers(llm: Llm<'_>) -> Vec<ProviderConfig> {
    llm.registry.list()
}

/// Create (`input.id` null) or update a provider and set, keep or clear its
/// key. Changing the base URL's origin with `keep` deletes the stored key.
#[tauri::command]
pub async fn llm_save_provider(llm: Llm<'_>, input: ProviderInput, api_key: KeyUpdate) -> Result<SaveResult, String> {
    let reg = llm.registry.clone();
    tauri::async_runtime::spawn_blocking(move || reg.save(input, api_key))
        .await
        .map_err(|e| e.to_string())?
}

/// Remove a provider and its keychain entry.
#[tauri::command]
pub async fn llm_delete_provider(llm: Llm<'_>, provider_id: String) -> Result<(), String> {
    let reg = llm.registry.clone();
    tauri::async_runtime::spawn_blocking(move || reg.delete(&provider_id))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn llm_list_models(llm: Llm<'_>, provider_id: String) -> Result<Vec<String>, String> {
    let (_, provider) = llm.provider(&provider_id).await?;
    Ok(list_models(&llm.client, provider.as_ref()).await?)
}

/// Reachability check: lists models and reports the round-trip time.
#[tauri::command]
pub async fn llm_test_connection(llm: Llm<'_>, provider_id: String) -> Result<ConnectionInfo, String> {
    let (_, provider) = llm.provider(&provider_id).await?;
    let start = Instant::now();
    let models = list_models(&llm.client, provider.as_ref()).await?;
    Ok(ConnectionInfo {
        model_count: models.len(),
        latency_ms: start.elapsed().as_millis() as u64,
    })
}

/// Load and budget attachments off the main thread.
async fn build_context(
    ws: &WorkspaceState,
    cfg: &ProviderConfig,
    refs: Vec<ContextRef>,
    messages: Vec<ChatMessage>,
) -> Result<(Option<String>, ContextReport), String> {
    context::validate_refs(&refs)?;
    let ws = ws.clone();
    let window = cfg.num_ctx.map(|n| n as usize).unwrap_or(context::DEFAULT_CONTEXT_WINDOW);
    tauri::async_runtime::spawn_blocking(move || context::build(&ws, &refs, &messages, window))
        .await
        .map_err(|e| e.to_string())
}

/// Budget report for attachments without sending anything: the assistant
/// shows it on the chips before the user sends.
#[tauri::command]
pub async fn llm_preview_context(
    llm: Llm<'_>,
    ws: tauri::State<'_, WorkspaceState>,
    provider_id: String,
    context_refs: Vec<ContextRef>,
    messages: Vec<ChatMessage>,
) -> Result<ContextReport, String> {
    let cfg = llm.registry.get(&provider_id)?;
    Ok(build_context(&ws, &cfg, context_refs, messages).await?.1)
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn llm_chat(
    app: tauri::AppHandle,
    llm: Llm<'_>,
    ws: tauri::State<'_, WorkspaceState>,
    jobs: tauri::State<'_, TranscriptionJobs>,
    request_id: String,
    provider_id: String,
    model: Option<String>,
    messages: Vec<ChatMessage>,
    context_refs: Option<Vec<ContextRef>>,
    search: tauri::State<'_, SearchCache>,
    retrieval: Option<RetrievalRequest>,
) -> Result<ChatStarted, String> {
    validate_request_id(&request_id)?;
    if messages.is_empty() {
        return Err(LlmError::Invalid("No messages".into()).into());
    }
    let (cfg, provider) = llm.provider(&provider_id).await?;

    // Attachments (L4) and course passages (R5) become one system message
    // in front of the conversation; passages get the room attachments leave.
    let refs = context_refs.unwrap_or_default();
    let mut context = None;
    let mut retrieved = None;
    let mut system = Vec::new();
    if !refs.is_empty() || retrieval.is_some() {
        let (attached, report) = build_context(&ws, &cfg, refs.clone(), messages.clone()).await?;
        system.extend(attached);
        if let Some(req) = &retrieval {
            let question = messages.iter().rev().find(|m| m.role == super::Role::User).map(|m| m.content.as_str()).unwrap_or("");
            let room = context::room_for_passages(&report);
            let (block, r) = crate::retrieval::commands::retrieve_for_chat(&llm, &ws, &search, req, question, room)
                .await
                .map_err(|e| e.message)?;
            system.extend(block);
            retrieved = Some(r);
        }
        if !refs.is_empty() {
            context = Some(report);
        }
    }
    let messages = if system.is_empty() {
        messages
    } else {
        let mut all = Vec::with_capacity(messages.len() + 1);
        all.push(ChatMessage { role: super::Role::System, content: system.join("\n\n") });
        all.extend(messages);
        all
    };
    let model = model
        .filter(|m| !m.trim().is_empty())
        .or_else(|| cfg.default_model.clone())
        .ok_or_else(|| LlmError::Invalid("No model selected".into()))?;

    let warning = (is_local(&cfg) && transcription_running(&jobs)).then(|| {
        "A transcription is running; a local model will compete with it for memory and may be slow."
            .to_string()
    });

    let token = register(&llm, &request_id)?;

    let client = llm.client.clone();
    let active = llm.active.clone();
    let req = ChatRequest { model: model.clone(), messages, ..Default::default() };

    tauri::async_runtime::spawn(async move {
        // Removes the entry however the task ends.
        let _guard = ActiveGuard { active, id: request_id.clone() };
        let result = stream_chat(&client, provider.as_ref(), &req, &token, |channel, delta| {
            let _ = app.emit("llm:chunk", ChunkEvent { request_id: &request_id, delta, channel });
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

    Ok(ChatStarted { model, warning, context, retrieval: retrieved })
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SummaryStarted {
    pub model: String,
    pub warning: Option<String>,
    /// Map steps (1: the transcript fits in one request).
    pub parts: usize,
    /// Estimated transcript size.
    pub transcript_tokens: usize,
    pub context_window: usize,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct ProgressEvent<'a> {
    request_id: &'a str,
    #[serde(flatten)]
    progress: Progress,
}

/// Summarize a media file's transcript (L5): map-reduce in the background.
/// Progress arrives as `llm:progress`, the summary itself as `llm:chunk`,
/// then `llm:done` / `llm:error` as for a chat. `llm_cancel` stops it.
#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn llm_summarize_transcript(
    app: tauri::AppHandle,
    llm: Llm<'_>,
    ws: tauri::State<'_, WorkspaceState>,
    jobs: tauri::State<'_, TranscriptionJobs>,
    request_id: String,
    provider_id: String,
    model: Option<String>,
    media_path: String,
) -> Result<SummaryStarted, String> {
    validate_request_id(&request_id)?;
    let (cfg, provider) = llm.provider(&provider_id).await?;
    let window = cfg.num_ctx.map(|n| n as usize).unwrap_or(context::DEFAULT_CONTEXT_WINDOW);
    // Ollama without a configured window would use its own (often 4096) and
    // silently cut the parts; pin it to the window the parts are sized for.
    let provider = if cfg.kind == ProviderKind::OllamaNative && cfg.num_ctx.is_none() {
        super::provider_for(&ProviderConfig { num_ctx: Some(window as u32), ..cfg.clone() }, None)
    } else {
        provider
    };
    let budget = summarize::budget(window)?;
    let model = model
        .filter(|m| !m.trim().is_empty())
        .or_else(|| cfg.default_model.clone())
        .ok_or_else(|| LlmError::Invalid("No model selected".into()))?;

    let ws = ws.inner().clone();
    let (title, text) = tauri::async_runtime::spawn_blocking(move || -> Result<(String, String), String> {
        let (abs, _) = context::resolve_for_context(&ws, std::path::Path::new(&media_path))?;
        let data = crate::transcript::read_transcript(&ws, &abs)
            .map_err(|_| "No transcript yet; transcribe the file first".to_string())?;
        let text = context::format_transcript(&data, None, None)?;
        let title = abs.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        Ok((title, text))
    })
    .await
    .map_err(|e| e.to_string())??;
    let parts = summarize::split_transcript(&text, budget.part);
    if parts.is_empty() {
        return Err("The transcript is empty".into());
    }

    let warning = (is_local(&cfg) && transcription_running(&jobs)).then(|| {
        "A transcription is running; a local model will compete with it for memory and may be slow."
            .to_string()
    });
    let token = register(&llm, &request_id)?;
    let started = SummaryStarted {
        model: model.clone(),
        warning,
        parts: parts.len(),
        transcript_tokens: context::estimate_tokens(&text),
        context_window: window,
    };

    let client = llm.client.clone();
    let active = llm.active.clone();
    tauri::async_runtime::spawn(async move {
        let _guard = ActiveGuard { active, id: request_id.clone() };
        let mut completer = HttpCompleter { client, provider: provider.as_ref(), cancel: token, no_think: false };
        let result = summarize::summarize(
            &mut completer,
            &model,
            &title,
            &parts,
            budget,
            &mut |progress| {
                let _ = app.emit("llm:progress", ProgressEvent { request_id: &request_id, progress });
            },
            &mut |channel, delta| {
                let _ = app.emit("llm:chunk", ChunkEvent { request_id: &request_id, delta, channel });
            },
        )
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

    Ok(started)
}

/// Embedding settings plus what the UI needs to warn about them.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EmbeddingSettingsView {
    pub settings: EmbeddingSettings,
    /// The provider runs on this machine. If not, indexing a course needs an
    /// explicit per-course opt-in (scope R-D1), because the whole course
    /// text is sent to it.
    pub local: bool,
    /// Why the settings cannot be used right now (provider deleted, no
    /// embeddings API), else null.
    pub problem: Option<String>,
}

/// The provider the settings name, if it can embed.
fn embedding_provider(llm: &LlmState, s: &EmbeddingSettings) -> Result<ProviderConfig, String> {
    let cfg = llm.registry.get(&s.provider_id)?;
    if cfg.kind == ProviderKind::Anthropic {
        return Err(super::anthropic::EMBEDDINGS_UNSUPPORTED.into());
    }
    Ok(cfg)
}

fn embedding_view(llm: &LlmState, settings: EmbeddingSettings) -> EmbeddingSettingsView {
    let (local, problem) = match embedding_provider(llm, &settings) {
        Ok(cfg) => (is_local(&cfg), None),
        Err(e) => (false, Some(e)),
    };
    EmbeddingSettingsView { settings, local, problem }
}

#[tauri::command]
pub fn llm_get_embedding_settings(llm: Llm<'_>) -> EmbeddingSettingsView {
    embedding_view(&llm, llm.embedding.get())
}

/// Validate against the registry and save. Anthropic and unknown providers
/// are refused; nothing is written then.
#[tauri::command]
pub async fn llm_save_embedding_settings(llm: Llm<'_>, settings: EmbeddingSettings) -> Result<EmbeddingSettingsView, String> {
    let settings = embed_settings::normalized(settings);
    embed_settings::validate(&settings)?;
    embedding_provider(&llm, &settings)?;
    let store = llm.embedding.clone();
    let saved = tauri::async_runtime::spawn_blocking(move || store.save(settings))
        .await
        .map_err(|e| e.to_string())??;
    Ok(embedding_view(&llm, saved))
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EmbedTestResult {
    pub provider_id: String,
    pub model: String,
    /// Length of the returned vectors.
    pub dimensions: usize,
    /// Texts embedded (fewer than sent when cancelled).
    pub count: usize,
    pub latency_ms: u64,
    pub cancelled: bool,
    /// Cosine similarity of the first two texts, as a sanity check.
    pub similarity: Option<f32>,
    pub local: bool,
    pub warning: Option<String>,
}

const MAX_TEST_TEXTS: usize = 64;
const MAX_TEST_TEXT_BYTES: usize = 32 * 1024;

/// Sample texts for the test: two related (one Spanish, as in the
/// transcripts) so the similarity is meaningful.
fn sample_texts() -> Vec<String> {
    vec![
        "Regularisation adds a penalty on large weights to the loss, which reduces overfitting.".into(),
        "La regularización penaliza los pesos grandes para evitar el sobreajuste del modelo.".into(),
        "The lecture on Thursday starts at nine in room 2.14.".into(),
    ]
}

/// Embed a few texts with the given (possibly unsaved) or saved settings and
/// report the vector size and timing. `llm_cancel(requestId)` stops it.
#[tauri::command]
pub async fn llm_test_embeddings(
    llm: Llm<'_>,
    jobs: tauri::State<'_, TranscriptionJobs>,
    request_id: String,
    settings: Option<EmbeddingSettings>,
    texts: Option<Vec<String>>,
) -> Result<EmbedTestResult, String> {
    validate_request_id(&request_id)?;
    let settings = embed_settings::normalized(settings.unwrap_or_else(|| llm.embedding.get()));
    embed_settings::validate(&settings)?;
    let texts = texts.filter(|t| !t.is_empty()).unwrap_or_else(sample_texts);
    if texts.len() > MAX_TEST_TEXTS || texts.iter().any(|t| t.len() > MAX_TEST_TEXT_BYTES) {
        return Err(LlmError::Invalid(format!(
            "At most {MAX_TEST_TEXTS} texts of {} KB each",
            MAX_TEST_TEXT_BYTES / 1024
        ))
        .into());
    }
    let cfg = embedding_provider(&llm, &settings)?;
    let (_, provider) = llm.provider(&cfg.id).await?;
    let local = is_local(&cfg);
    let warning = (local && transcription_running(&jobs)).then(|| {
        "A transcription is running; a local embedding model will compete with it for memory and may be slow."
            .to_string()
    });

    let token = register(&llm, &request_id)?;
    let _guard = ActiveGuard { active: llm.active.clone(), id: request_id.clone() };
    let start = Instant::now();
    let out = embed::embed(
        &llm.client,
        provider.as_ref(),
        &settings.model,
        &texts,
        settings.dimensions,
        settings.batch_size as usize,
        &token,
        |_, _| {},
    )
    .await?;
    let similarity = match out.vectors.as_slice() {
        [a, b, ..] => Some(embed::cosine(a, b)),
        _ => None,
    };
    Ok(EmbedTestResult {
        provider_id: cfg.id,
        model: settings.model,
        dimensions: out.dims,
        count: out.vectors.len(),
        latency_ms: start.elapsed().as_millis() as u64,
        cancelled: out.cancelled,
        similarity,
        local,
        warning,
    })
}

/// Add a request to the active table; its token cancels it.
fn register(llm: &LlmState, request_id: &str) -> Result<CancellationToken, String> {
    let token = CancellationToken::new();
    let mut active = llm.active.lock().map_err(|_| "request table unavailable")?;
    if active.contains_key(request_id) {
        return Err(LlmError::Invalid(format!("Request {request_id} is already running")).into());
    }
    active.insert(request_id.to_string(), token.clone());
    Ok(token)
}

/// Check paths cited in reference links (L8); only allowed, existing files
/// get an `abs` path to open.
#[tauri::command]
pub async fn llm_check_refs(ws: tauri::State<'_, WorkspaceState>, paths: Vec<String>) -> Result<Vec<context::RefTarget>, String> {
    if paths.len() > 64 {
        return Err("Too many references".into());
    }
    let ws = ws.inner().clone();
    tauri::async_runtime::spawn_blocking(move || context::check_refs(&ws, &paths))
        .await
        .map_err(|e| e.to_string())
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
