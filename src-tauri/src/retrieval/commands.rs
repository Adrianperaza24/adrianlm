//! Tauri commands for the course index (R3).
//!
//! - `index_status(path)`: the index of the course `path` belongs to, what
//!   an update would do, and whether a job runs.
//! - `index_update(path, rebuild, allowCloud)`: start a job; returns once it
//!   started. Events, keyed by the course's absolute path:
//!   `index:progress {course, stage, filesDone, filesTotal, chunksEmbedded,
//!   chunksReused, current, paused}`, then exactly one of
//!   `index:done {course, …Outcome}` / `index:error {course, code, message}`.
//! - `index_cancel(path)`: stop it; the work done so far is saved.
//! - `index_search(path, query, k?, budget?)` (R4): hybrid search of the
//!   course index; passages with workspace-relative paths and L8 anchors.
//! - `retrieve_for_chat` (R5): the same search for `llm_chat`'s "Search
//!   course", as a block of the system message plus a report for the UI.
//!
//! Errors are `{code, message}`; `code` is `stale` (rebuild needed),
//! `cloud_consent` (cloud embedder without the course's opt-in, scope R-D1),
//! `running`, `no_index` (search before the first indexing) or `failed`.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};
use tauri::Emitter;
use tokio_util::sync::CancellationToken;

use super::chunk::ChunkKind;
use super::job::{self, HttpEmbedder, Job, JobError, Outcome, Pending, Progress, Target};
use super::search::{self, Loaded};
use super::store::{self, EmbeddingId};
use crate::commands::TranscriptionJobs;
use crate::course;
use crate::llm::config::ProviderKind;
use crate::llm::{commands::is_local, LlmState};
use crate::workspace::{PathMode, WorkspaceState};

/// Running index jobs by canonical course folder.
#[derive(Default, Clone)]
pub struct IndexJobs(pub Arc<Mutex<HashMap<PathBuf, CancellationToken>>>);

#[derive(Debug, Serialize)]
pub struct IndexError {
    pub code: &'static str,
    pub message: String,
}

impl From<String> for IndexError {
    fn from(message: String) -> Self {
        Self { code: "failed", message }
    }
}

impl From<JobError> for IndexError {
    fn from(e: JobError) -> Self {
        Self { code: e.code(), message: e.to_string() }
    }
}

impl From<crate::llm::LlmError> for IndexError {
    fn from(e: crate::llm::LlmError) -> Self {
        Self { code: "failed", message: e.to_string() }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct IndexStatus {
    /// Absolute course folder (the key of the events).
    pub course: String,
    /// Its folder name.
    pub name: String,
    pub exists: bool,
    /// False after a cancelled or failed job: an update finishes it.
    pub complete: bool,
    pub files: usize,
    pub chunks: usize,
    pub updated_at_ms: Option<u64>,
    pub embedding: Option<EmbeddingId>,
    pub cloud_opt_in: bool,
    /// Why the index must be rebuilt (other model, size, chunker), or
    /// unreadable; null if it can be updated.
    pub stale: Option<String>,
    pub running: bool,
    /// What an update would read or drop.
    pub pending: Pending,
    /// The course has more files than are indexed.
    pub truncated: bool,
    /// The embedding settings cannot be used (deleted provider, Anthropic).
    pub settings_problem: Option<String>,
    /// The embedding provider is on this computer.
    pub local: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct IndexStarted {
    pub course: String,
    /// Non-blocking, e.g. a transcription is running (the job waits for it).
    pub warning: Option<String>,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct ProgressEvent<'a> {
    course: &'a str,
    #[serde(flatten)]
    progress: &'a Progress,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct DoneEvent<'a> {
    course: &'a str,
    #[serde(flatten)]
    outcome: Outcome,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct ErrorEvent<'a> {
    course: &'a str,
    code: &'static str,
    message: String,
}

/// Course folder and its `.adrianlm/` (guarded; `create` makes the marker).
fn course_dirs(ws: &WorkspaceState, path: &str, create: bool) -> Result<(PathBuf, PathBuf), String> {
    let course = course::resolve_course(ws, Path::new(path))?;
    let marker = if create {
        course::ensure_marker(ws, &course)?
    } else {
        let m = course.join(course::MARKER_DIR);
        if m.exists() {
            ws.resolve_in_root(&m, PathMode::Existing).map_err(|e| e.to_string())?
        } else {
            m
        }
    };
    if !marker.starts_with(&course) {
        return Err("the course marker folder is not inside the course".into());
    }
    Ok((course, marker))
}

/// The embedding target from the saved settings.
fn target(llm: &LlmState) -> Result<(Target, bool), String> {
    let s = llm.embedding.get();
    let cfg = llm.registry.get(&s.provider_id)?;
    if cfg.kind == ProviderKind::Anthropic {
        return Err(crate::llm::anthropic::EMBEDDINGS_UNSUPPORTED.into());
    }
    let local = is_local(&cfg);
    Ok((
        Target {
            provider_id: s.provider_id,
            model: s.model,
            dimensions: s.dimensions,
            batch_size: s.batch_size as usize,
            cloud: !local,
        },
        local,
    ))
}

fn transcription_running(jobs: &TranscriptionJobs) -> bool {
    jobs.0.lock().map(|m| !m.is_empty()).unwrap_or(false)
}

#[tauri::command]
pub async fn index_status(
    llm: tauri::State<'_, LlmState>,
    ws: tauri::State<'_, WorkspaceState>,
    jobs: tauri::State<'_, IndexJobs>,
    path: String,
) -> Result<IndexStatus, String> {
    let (target, local, settings_problem) = match target(&llm) {
        Ok((t, l)) => (Some(t), l, None),
        Err(e) => (None, false, Some(e)),
    };
    let ws = ws.inner().clone();
    let (course, marker) = course_dirs(&ws, &path, false)?;
    let running = jobs.0.lock().map(|m| m.contains_key(&course)).unwrap_or(false);
    let c2 = course.clone();
    let (meta, candidates, truncated) = tauri::async_runtime::spawn_blocking(move || {
        let meta = store::load_meta(&marker);
        let (candidates, truncated) = job::scan(&c2);
        (meta, candidates, truncated)
    })
    .await
    .map_err(|e| e.to_string())?;
    let (meta, damaged) = match meta {
        Ok(m) => (m, None),
        Err(e) => (None, Some(format!("the index cannot be read ({e})"))),
    };
    let stale = damaged.or_else(|| meta.as_ref().zip(target.as_ref()).and_then(|(m, t)| job::stale_reason(m, t)));
    Ok(IndexStatus {
        course: course.display().to_string(),
        name: course.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
        exists: meta.is_some(),
        complete: meta.as_ref().is_some_and(|m| m.complete),
        files: meta.as_ref().map_or(0, |m| m.files.len()),
        chunks: meta.as_ref().map_or(0, |m| m.chunk_count()),
        updated_at_ms: meta.as_ref().map(|m| m.updated_at_ms),
        embedding: meta.as_ref().map(|m| m.embedding.clone()),
        cloud_opt_in: meta.as_ref().is_some_and(|m| m.cloud_opt_in),
        stale,
        running,
        pending: job::pending(meta.as_ref(), &candidates),
        truncated,
        settings_problem,
        local,
    })
}

/// Start indexing the course `path` belongs to. `rebuild` starts from
/// empty (needed after a model change); `allowCloud` is the user's opt-in
/// for a provider not on this computer (stored with the index).
#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn index_update(
    app: tauri::AppHandle,
    llm: tauri::State<'_, LlmState>,
    ws: tauri::State<'_, WorkspaceState>,
    transcriptions: tauri::State<'_, TranscriptionJobs>,
    jobs: tauri::State<'_, IndexJobs>,
    path: String,
    rebuild: bool,
    allow_cloud: bool,
) -> Result<IndexStarted, IndexError> {
    let (target, local) = target(&llm)?;
    let ws = ws.inner().clone();
    let (course, marker) = course_dirs(&ws, &path, true)?;
    {
        let running = jobs.0.lock().map(|m| m.contains_key(&course)).unwrap_or(false);
        if running {
            return Err(IndexError { code: "running", message: "This course is already being indexed".into() });
        }
    }
    // Stale and opt-in checks before anything starts (meta only).
    let meta = if rebuild { None } else { store::load_meta(&marker).map_err(JobError::Stale)? };
    job::preflight(meta.as_ref(), &target, rebuild, allow_cloud)?;
    let (_, provider) = llm.provider(&target.provider_id).await?;

    let token = CancellationToken::new();
    {
        let mut m = jobs.0.lock().map_err(|_| "job table unavailable".to_string())?;
        if m.contains_key(&course) {
            return Err(IndexError { code: "running", message: "This course is already being indexed".into() });
        }
        m.insert(course.clone(), token.clone());
    }
    let transcribing = transcriptions.0.clone();
    let warning = (local && transcription_running(&transcriptions)).then(|| {
        "A transcription is running; indexing waits until it has finished.".to_string()
    });
    let key = course.display().to_string();
    let started = IndexStarted { course: key.clone(), warning };

    let client = llm.client.clone();
    let model = target.model.clone();
    let dimensions = target.dimensions;
    let all_jobs = jobs.0.clone();
    tauri::async_runtime::spawn(async move {
        let _guard = JobGuard { jobs: all_jobs, course: course.clone() };
        let job = Job { ws: &ws, course, marker, target, rebuild, cancel: token, pdf: crate::pdf::PdfText::for_app() };
        let mut embedder = HttpEmbedder { client, provider: provider.as_ref(), model, dimensions };
        let paused = move || local && transcribing.lock().map(|m| !m.is_empty()).unwrap_or(false);
        let emitter = app.clone();
        let k = key.clone();
        let mut on_progress = move |p: &Progress| {
            let _ = emitter.emit("index:progress", ProgressEvent { course: &k, progress: p });
        };
        match job.run(&mut embedder, &paused, &mut on_progress).await {
            Ok(outcome) => {
                let _ = app.emit("index:done", DoneEvent { course: &key, outcome });
            }
            Err(e) => {
                let _ = app.emit("index:error", ErrorEvent { course: &key, code: e.code(), message: e.to_string() });
            }
        }
    });
    Ok(started)
}

/// Stop the course's job. False if none runs.
#[tauri::command]
pub fn index_cancel(ws: tauri::State<'_, WorkspaceState>, jobs: tauri::State<'_, IndexJobs>, path: String) -> Result<bool, String> {
    let course = course::resolve_course(&ws, Path::new(&path))?;
    let m = jobs.0.lock().map_err(|_| "job table unavailable")?;
    Ok(match m.get(&course) {
        Some(t) => {
            t.cancel();
            true
        }
        None => false,
    })
}

struct JobGuard {
    jobs: Arc<Mutex<HashMap<PathBuf, CancellationToken>>>,
    course: PathBuf,
}

impl Drop for JobGuard {
    fn drop(&mut self) {
        if let Ok(mut m) = self.jobs.lock() {
            m.remove(&self.course);
        }
    }
}

// ---------------------------------------------------------------------------
// Search (R4)
// ---------------------------------------------------------------------------

/// Loaded indexes by course, reloaded when the index on disk changes.
#[derive(Default, Clone)]
pub struct SearchCache(pub Arc<Mutex<HashMap<PathBuf, Arc<Loaded>>>>);

/// Courses kept in memory (an index of a long course is tens of MB).
const CACHED_COURSES: usize = 4;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchHit {
    /// Workspace-relative, as cited in L8 links (the media file for transcripts).
    pub path: String,
    pub kind: ChunkKind,
    /// L8 fragment: heading slug, `t=<seconds>` or `page=<n>`.
    pub anchor: Option<String>,
    pub heading_path: Vec<String>,
    pub start: Option<f64>,
    pub end: Option<f64>,
    pub speakers: Vec<String>,
    /// PDFs: first and last page.
    pub pages: Option<(u32, u32)>,
    pub text: String,
    pub tokens: usize,
    pub score: f64,
    pub similarity: Option<f32>,
    pub vector_rank: Option<usize>,
    pub keyword_rank: Option<usize>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchResponse {
    pub course: String,
    pub hits: Vec<SearchHit>,
    /// `hybrid`, or `keyword` when the question could not be embedded.
    pub mode: &'static str,
    pub warning: Option<String>,
    /// Tokens of all passages.
    pub tokens: usize,
    /// The index misses files (a job was cancelled or failed).
    pub complete: bool,
    /// The index no longer matches the embedding settings (rebuild offered).
    pub stale: Option<String>,
    pub chunks_searched: usize,
}

fn workspace_rel(root: &Path, course: &Path, rel: &str) -> String {
    let base = course.strip_prefix(root).map(|p| p.components().map(|c| c.as_os_str().to_string_lossy()).collect::<Vec<_>>().join("/")).unwrap_or_default();
    if base.is_empty() { rel.to_string() } else { format!("{base}/{rel}") }
}

/// Search the index of the course `path` belongs to.
#[tauri::command]
pub async fn index_search(
    llm: tauri::State<'_, LlmState>,
    ws: tauri::State<'_, WorkspaceState>,
    cache: tauri::State<'_, SearchCache>,
    path: String,
    query: String,
    k: Option<usize>,
    budget: Option<usize>,
) -> Result<SearchResponse, IndexError> {
    let query = query.trim().to_string();
    if query.is_empty() || query.chars().count() > search::MAX_QUERY_CHARS {
        return Err(format!("The question must be 1–{} characters", search::MAX_QUERY_CHARS).into());
    }
    let opts = search::Options {
        k: k.unwrap_or(search::DEFAULT_K).clamp(1, search::MAX_K),
        budget: budget.unwrap_or(search::DEFAULT_BUDGET).clamp(200, 32_000),
        ..Default::default()
    };
    search_course(&llm, ws.inner(), &cache, &path, &query, opts).await
}

/// Hybrid search of the course `path` belongs to (`index_search`, and the
/// assistant's "Search course", R5). `query` must be non-empty.
pub async fn search_course(
    llm: &LlmState,
    ws: &WorkspaceState,
    cache: &SearchCache,
    path: &str,
    query: &str,
    opts: search::Options,
) -> Result<SearchResponse, IndexError> {
    let query = query.to_string();
    let ws = ws.clone();
    let (course, marker) = course_dirs(&ws, path, false)?;
    let root = ws.require_root().map_err(|e| e.to_string())?;

    // The index, from the cache unless it changed on disk.
    let cache = cache.0.clone();
    let c2 = course.clone();
    let loaded: Arc<Loaded> = tauri::async_runtime::spawn_blocking(move || -> Result<Arc<Loaded>, IndexError> {
        let meta = store::load_meta(&marker)?.ok_or_else(|| IndexError {
            code: "no_index",
            message: "This course has no index yet; index it first".into(),
        })?;
        if let Some(l) = cache.lock().ok().and_then(|m| m.get(&c2).cloned()) {
            if l.updated_at_ms == meta.updated_at_ms && l.embedding == meta.embedding && l.len() == meta.chunk_count() {
                return Ok(l);
            }
        }
        let index = store::load(&marker)?.ok_or_else(|| IndexError { code: "no_index", message: "The index disappeared".into() })?;
        let l = Arc::new(Loaded::new(index));
        if let Ok(mut m) = cache.lock() {
            if m.len() >= CACHED_COURSES && !m.contains_key(&c2) {
                if let Some(k) = m.keys().next().cloned() {
                    m.remove(&k);
                }
            }
            m.insert(c2, l.clone());
        }
        Ok(l)
    })
    .await
    .map_err(|e| e.to_string())??;

    let stale = target(llm).ok().and_then(|(t, _)| {
        let mut m = store::Index::new(loaded.embedding.clone(), false);
        m.complete = loaded.complete;
        job::stale_reason(&m.meta(), &t)
    });

    // Embed the question with the model the index was built with.
    let mut warning = None;
    let mut query_vector = None;
    let e = &loaded.embedding;
    if e.dimensions > 0 {
        let settings = llm.embedding.get();
        let dims = (settings.provider_id == e.provider_id && settings.model == e.model)
            .then_some(settings.dimensions)
            .flatten();
        let embedded = async {
            let cfg = llm.registry.get(&e.provider_id)?;
            if cfg.kind == ProviderKind::Anthropic {
                return Err(crate::llm::LlmError::Invalid(crate::llm::anthropic::EMBEDDINGS_UNSUPPORTED.into()));
            }
            let (_, provider) = llm.provider(&e.provider_id).await?;
            let text = vec![search::query_text(&e.model, &query)];
            crate::llm::embed::embed(&llm.client, provider.as_ref(), &e.model, &text, dims, 1, &CancellationToken::new(), |_, _| {}).await
        }
        .await;
        match embedded {
            Ok(out) if out.vectors.first().is_some_and(|v| v.len() == e.dimensions) => query_vector = out.vectors.into_iter().next(),
            Ok(out) => {
                warning = Some(format!(
                    "The embedding model returned {}-dimensional vectors, the index has {}; searched by keywords only",
                    out.dims, e.dimensions
                ))
            }
            Err(err) => warning = Some(format!("Could not embed the question ({err}); searched by keywords only")),
        }
    }

    // Passages whose file can no longer be shown are dropped (deleted,
    // renamed, now denied); results are checked once per file.
    let ws2 = ws.clone();
    let (root2, course2, query2) = (root.clone(), course.clone(), query.clone());
    let l2 = loaded.clone();
    let hits = tauri::async_runtime::spawn_blocking(move || {
        let mut allowed: HashMap<String, bool> = HashMap::new();
        let mut accept = |rel: &str| {
            *allowed
                .entry(rel.to_string())
                .or_insert_with(|| crate::llm::context::check_ref(&ws2, &workspace_rel(&root2, &course2, rel)).is_ok())
        };
        search::search(&l2, &query2, query_vector.as_deref(), &opts, &mut accept)
    })
    .await
    .map_err(|e| e.to_string())?;

    let hits: Vec<SearchHit> = hits
        .into_iter()
        .map(|h| {
            let (rel, c) = &loaded.chunks[h.idx];
            let ch = &c.chunk;
            SearchHit {
                path: workspace_rel(&root, &course, rel),
                kind: ch.kind,
                anchor: ch.anchor(),
                heading_path: ch.heading_path.clone(),
                start: ch.start,
                end: ch.end,
                speakers: ch.speakers.clone(),
                pages: ch.pages,
                text: ch.text.clone(),
                tokens: ch.tokens,
                score: h.score,
                similarity: h.similarity,
                vector_rank: h.vector_rank,
                keyword_rank: h.keyword_rank,
            }
        })
        .collect();
    Ok(SearchResponse {
        course: course.display().to_string(),
        tokens: hits.iter().map(|h| h.tokens).sum(),
        hits,
        mode: if query_vector_used(&warning, &loaded) { "hybrid" } else { "keyword" },
        warning,
        complete: loaded.complete,
        stale,
        chunks_searched: loaded.len(),
    })
}

fn query_vector_used(warning: &Option<String>, l: &Loaded) -> bool {
    warning.is_none() && l.embedding.dimensions > 0
}

// ---------------------------------------------------------------------------
// Assistant "Search course" (R5)
// ---------------------------------------------------------------------------

/// `llm_chat`'s `retrieval` argument.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RetrievalRequest {
    /// The course folder, or any path in it.
    pub path: String,
    #[serde(default)]
    pub k: Option<usize>,
    /// Upper bound for the passages' tokens; the context window may allow less.
    #[serde(default)]
    pub budget: Option<usize>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RetrievedPassage {
    /// Workspace-relative (the media file for transcripts).
    pub path: String,
    pub kind: ChunkKind,
    pub anchor: Option<String>,
    pub label: String,
    /// Transcript range in seconds.
    pub start: Option<f64>,
    pub end: Option<f64>,
    pub tokens: usize,
    pub similarity: Option<f32>,
}

/// What "Search course" put into the prompt (the "Retrieved" row).
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Retrieval {
    /// Absolute course folder.
    pub course: String,
    /// `hybrid`, `keyword` (the question could not be embedded) or `none`
    /// (no room left in the context window).
    pub mode: &'static str,
    pub warning: Option<String>,
    pub tokens: usize,
    /// The token budget the passages had.
    pub budget: usize,
    pub complete: bool,
    pub stale: Option<String>,
    pub chunks_searched: usize,
    pub passages: Vec<RetrievedPassage>,
}

/// Smallest useful passage budget; with less room nothing is searched.
const MIN_PASSAGE_BUDGET: usize = 200;

/// "week3/notes.md › Week 3 › Rank", "week6/lecture.mp4 · 10:00–14:00" or
/// "books/bda3.pdf · p. 40–41".
pub fn passage_label(h: &SearchHit) -> String {
    match h.kind {
        ChunkKind::Note if h.heading_path.is_empty() => h.path.clone(),
        ChunkKind::Note => format!("{} › {}", h.path, h.heading_path.join(" › ")),
        ChunkKind::Transcript => {
            let t = |s: Option<f64>| crate::llm::context::format_timestamp(s.unwrap_or(0.0)).trim_matches(['[', ']']).to_string();
            format!("{} · {}–{}", h.path, t(h.start), t(h.end))
        }
        ChunkKind::Pdf => match super::chunk::page_label(h.pages) {
            Some(p) => format!("{} · {p}", h.path),
            None => h.path.clone(),
        },
    }
}

/// Search the course for `query` within `room` tokens (what the context
/// window has left). Returns the system-message block (None when there was
/// no room) and the report.
pub async fn retrieve_for_chat(
    llm: &LlmState,
    ws: &WorkspaceState,
    cache: &SearchCache,
    req: &RetrievalRequest,
    query: &str,
    room: usize,
) -> Result<(Option<String>, Retrieval), IndexError> {
    use crate::llm::context::{format_passages, Passage, PER_PASSAGE_TOKENS};
    let k = req.k.unwrap_or(search::DEFAULT_K).clamp(1, search::MAX_K);
    let wanted = req.budget.unwrap_or(search::DEFAULT_BUDGET).clamp(MIN_PASSAGE_BUDGET, 32_000);
    let budget = wanted.min(room.saturating_sub(k * PER_PASSAGE_TOKENS));
    let query: String = query.trim().chars().take(search::MAX_QUERY_CHARS).collect();
    let (course, _) = course_dirs(ws, &req.path, false)?;
    let name = course.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    if budget < MIN_PASSAGE_BUDGET || query.is_empty() {
        return Ok((
            None,
            Retrieval {
                course: course.display().to_string(),
                mode: "none",
                warning: Some(if query.is_empty() {
                    "Nothing to search for".into()
                } else {
                    "The conversation leaves no room for course passages; start a new chat".into()
                }),
                tokens: 0,
                budget,
                complete: true,
                stale: None,
                chunks_searched: 0,
                passages: Vec::new(),
            },
        ));
    }
    let r = search_course(llm, ws, cache, &req.path, &query, search::Options { k, budget, ..Default::default() }).await?;
    let passages: Vec<Passage> = r
        .hits
        .iter()
        .map(|h| Passage {
            kind: match h.kind {
                ChunkKind::Note => "note",
                ChunkKind::Transcript => "transcript",
                ChunkKind::Pdf => "pdf",
            },
            label: passage_label(h),
            path: h.path.clone(),
            anchor: h.anchor.clone(),
            text: h.text.clone(),
        })
        .collect();
    let block = format_passages(&name, &passages);
    let report = Retrieval {
        course: r.course,
        mode: r.mode,
        warning: r.warning,
        tokens: r.tokens,
        budget,
        complete: r.complete,
        stale: r.stale,
        chunks_searched: r.chunks_searched,
        passages: r
            .hits
            .iter()
            .map(|h| RetrievedPassage {
                path: h.path.clone(),
                kind: h.kind,
                anchor: h.anchor.clone(),
                label: passage_label(h),
                start: h.start,
                end: h.end,
                tokens: h.tokens,
                similarity: h.similarity,
            })
            .collect(),
    };
    Ok((Some(block), report))
}
