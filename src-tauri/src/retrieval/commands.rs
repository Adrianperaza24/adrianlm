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
//!
//! Errors are `{code, message}`; `code` is `stale` (rebuild needed),
//! `cloud_consent` (cloud embedder without the course's opt-in, scope R-D1),
//! `running` or `failed`.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use serde::Serialize;
use tauri::Emitter;
use tokio_util::sync::CancellationToken;

use super::job::{self, HttpEmbedder, Job, JobError, Outcome, Pending, Progress, Target};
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
        let job = Job { ws: &ws, course, marker, target, rebuild, cancel: token };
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
