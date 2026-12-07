//! Indexing job (R3): bring a course's index up to date.
//!
//! 1. **Scan** the course (M2 filters: deny-list, dot-folders,
//!    `node_modules`, symlinks; plus nested courses, which have their own
//!    index): notes (`.md`), transcripts (`X.transcription.json` next to a
//!    media file `X.<ext>`) and PDFs (R7: text per page, see `crate::pdf`).
//! 2. **Plan** against the existing index: a file whose size and mtime match
//!    its entry is kept unread; others are read (through the attach guard),
//!    and kept if their content hash still matches. Entries of files that are
//!    gone are dropped. An index from another model, vector size or chunker
//!    version is stale: the job refuses unless it is a rebuild.
//! 3. **Embed** changed files: chunk (R2), reuse vectors of chunks whose
//!    embedded text is unchanged, embed the rest in batches. Pauses while
//!    `paused()` is true (a transcription runs, L-D3), stops on cancel.
//! 4. **Write** the index (temp folder + swap): every [`CHECKPOINT_SECS`],
//!    on cancel, on an embedding error (keeping the work done), and at the
//!    end. A checkpoint keeps old entries for files not yet redone, marked
//!    `complete: false`; the next update continues from there (resume).

use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::time::{Duration, Instant};

use reqwest::Client;
use serde::Serialize;
use tokio_util::sync::CancellationToken;
use walkdir::WalkDir;

use super::chunk::{chunk_note, chunk_pdf, chunk_transcript, ChunkKind, CHUNKER_VERSION};
use super::store::{self, content_hash, EmbeddingId, FileData, FileEntry, Index, IndexedChunk, Meta, SkippedEntry};
use crate::course::MARKER_DIR;
use crate::llm::context::resolve_for_context;
use crate::llm::{embed, LlmError, Provider};
use crate::pdf::{PdfText, MAX_INDEX_PDF_BYTES};
use crate::workspace::{is_denied_name, WorkspaceState};

/// Media whose transcript is indexed (as in `tabRouter.ts`).
pub const MEDIA_EXTS: &[&str] = &["mp4", "mp3", "wav", "m4a", "flac", "ogg"];
pub const TRANSCRIPT_SUFFIX: &str = ".transcription.json";
/// Notes larger than this are skipped (the L4 attach limit).
pub const MAX_NOTE_BYTES: u64 = 4 * 1024 * 1024;
pub const MAX_TRANSCRIPT_BYTES: u64 = 64 * 1024 * 1024;
/// Files considered per course.
pub const MAX_FILES: usize = 20_000;
pub const CHECKPOINT_SECS: u64 = 60;

// ---------------------------------------------------------------------------
// Embedding
// ---------------------------------------------------------------------------

pub type EmbedFuture<'a> = Pin<Box<dyn Future<Output = Result<Option<Vec<Vec<f32>>>, LlmError>> + Send + 'a>>;

/// One batch of texts → normalised vectors (`None` when cancelled).
/// [`HttpEmbedder`] in the app; tests use a fake.
pub trait Embed: Send {
    fn embed<'a>(&'a mut self, texts: &'a [String], cancel: &'a CancellationToken) -> EmbedFuture<'a>;
}

pub struct HttpEmbedder<'p> {
    pub client: Client,
    pub provider: &'p dyn Provider,
    pub model: String,
    pub dimensions: Option<u32>,
}

impl Embed for HttpEmbedder<'_> {
    fn embed<'a>(&'a mut self, texts: &'a [String], cancel: &'a CancellationToken) -> EmbedFuture<'a> {
        Box::pin(async move {
            let out = embed::embed(
                &self.client,
                self.provider,
                &self.model,
                texts,
                self.dimensions,
                texts.len().clamp(1, embed::MAX_BATCH_SIZE),
                cancel,
                |_, _| {},
            )
            .await?;
            Ok((!out.cancelled).then_some(out.vectors))
        })
    }
}

// ---------------------------------------------------------------------------
// Scan
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidate {
    /// Course-relative path cited (the note, or the media file).
    pub path: String,
    pub kind: ChunkKind,
    /// The file that is read.
    pub source_abs: PathBuf,
    /// Course-relative path of the transcript JSON (transcripts only).
    pub source_rel: Option<String>,
    pub size: u64,
    pub mtime_ms: u64,
}

fn rel_string(rel: &Path) -> String {
    rel.components().map(|c| c.as_os_str().to_string_lossy()).collect::<Vec<_>>().join("/")
}

fn mtime_ms(md: &std::fs::Metadata) -> u64 {
    md.modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_millis() as u64)
}

/// Notes and transcripts of `course` (canonical, inside the workspace), in
/// path order. Returns the candidates and whether the file cap was hit.
pub fn scan(course: &Path) -> (Vec<Candidate>, bool) {
    let walker = WalkDir::new(course)
        .min_depth(1)
        .follow_links(false)
        .sort_by_file_name()
        .into_iter()
        .filter_entry(|e| {
            let name = e.file_name().to_string_lossy();
            if e.file_type().is_dir() {
                !(name.starts_with('.')
                    || name == "node_modules"
                    || is_denied_name(&name, true)
                    // A nested course has its own index.
                    || e.path().join(MARKER_DIR).is_dir())
            } else {
                e.file_type().is_file() && !is_denied_name(&name, false)
            }
        });
    let mut files: Vec<(String, PathBuf, std::fs::Metadata)> = Vec::new();
    let mut truncated = false;
    for e in walker.flatten() {
        if !e.file_type().is_file() {
            continue;
        }
        let Ok(rel) = e.path().strip_prefix(course) else { continue };
        let Ok(md) = e.metadata() else { continue };
        if files.len() == MAX_FILES {
            truncated = true;
            break;
        }
        files.push((rel_string(rel), e.path().to_path_buf(), md));
    }
    let names: HashSet<&str> = files.iter().map(|(r, _, _)| r.as_str()).collect();
    let mut out = Vec::new();
    for (rel, abs, md) in &files {
        let lower = rel.to_lowercase();
        if lower.ends_with(".md") {
            out.push(Candidate {
                path: rel.clone(),
                kind: ChunkKind::Note,
                source_abs: abs.clone(),
                source_rel: None,
                size: md.len(),
                mtime_ms: mtime_ms(md),
            });
        } else if lower.ends_with(".pdf") {
            out.push(Candidate {
                path: rel.clone(),
                kind: ChunkKind::Pdf,
                source_abs: abs.clone(),
                source_rel: None,
                size: md.len(),
                mtime_ms: mtime_ms(md),
            });
        } else if let Some(stem) = rel.strip_suffix(TRANSCRIPT_SUFFIX) {
            let media = MEDIA_EXTS
                .iter()
                .flat_map(|x| [format!("{stem}.{x}"), format!("{stem}.{}", x.to_uppercase())])
                .find(|m| names.contains(m.as_str()));
            if let Some(media) = media {
                out.push(Candidate {
                    path: media,
                    kind: ChunkKind::Transcript,
                    source_abs: abs.clone(),
                    source_rel: Some(rel.clone()),
                    size: md.len(),
                    mtime_ms: mtime_ms(md),
                });
            }
        }
    }
    out.sort_by(|a, b| a.path.cmp(&b.path));
    (out, truncated)
}

// ---------------------------------------------------------------------------
// Plan
// ---------------------------------------------------------------------------

/// What the index would need: files to read, and entries to drop.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Pending {
    /// Not in the index yet.
    pub new: usize,
    /// Size or mtime differ from the entry (content may still be the same).
    pub changed: usize,
    /// In the index, gone from the course.
    pub removed: usize,
}

fn same_stat(c: &Candidate, e: &FileEntry) -> bool {
    c.size == e.size && c.mtime_ms == e.mtime_ms && c.kind == e.kind && c.source_rel == e.source
}

fn same_skipped(c: &Candidate, s: &SkippedEntry) -> bool {
    c.size == s.size && c.mtime_ms == s.mtime_ms
}

pub fn pending(meta: Option<&Meta>, candidates: &[Candidate]) -> Pending {
    let old: HashMap<&str, &FileEntry> = meta.map(|m| m.files.iter().map(|f| (f.path.as_str(), f)).collect()).unwrap_or_default();
    let skipped: HashMap<&str, &SkippedEntry> =
        meta.map(|m| m.skipped.iter().map(|s| (s.path.as_str(), s)).collect()).unwrap_or_default();
    let mut p = Pending::default();
    let mut seen = HashSet::new();
    for c in candidates {
        seen.insert(c.path.as_str());
        match (old.get(c.path.as_str()), skipped.get(c.path.as_str())) {
            (Some(e), _) if same_stat(c, e) => {}
            (Some(_), _) => p.changed += 1,
            (None, Some(s)) if same_skipped(c, s) => {}
            (None, Some(_)) => p.changed += 1,
            (None, None) => p.new += 1,
        }
    }
    p.removed = old.keys().filter(|k| !seen.contains(*k)).count();
    p
}

/// The model the job embeds with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
    pub provider_id: String,
    pub model: String,
    /// Requested size; None = the model's own.
    pub dimensions: Option<u32>,
    pub batch_size: usize,
    /// The provider is not on this machine (scope R-D1).
    pub cloud: bool,
}

/// Why an existing index cannot be updated with `target` (None: it can).
pub fn stale_reason(meta: &Meta, target: &Target) -> Option<String> {
    if meta.chunker_version != CHUNKER_VERSION {
        return Some("it was built by an older version of AdrianLM".into());
    }
    let e = &meta.embedding;
    if e.provider_id != target.provider_id || e.model != target.model {
        return Some(format!("it was built with {} ({}), the embedding setting is now {} ({})", e.model, e.provider_id, target.model, target.provider_id));
    }
    match target.dimensions {
        Some(d) if e.dimensions != 0 && d as usize != e.dimensions => {
            Some(format!("it has {}-dimensional vectors, the setting asks for {d}", e.dimensions))
        }
        _ => None,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JobError {
    /// The index needs a rebuild (other model, size or chunker).
    Stale(String),
    /// A cloud embedder without the course's opt-in.
    CloudConsent,
    Failed(String),
}

impl std::fmt::Display for JobError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            JobError::Stale(r) => write!(f, "The course index must be rebuilt: {r}."),
            JobError::CloudConsent => write!(
                f,
                "The embedding provider is not on this computer. Indexing sends the text of every note, transcript and PDF in this course to it; confirm to continue."
            ),
            JobError::Failed(m) => write!(f, "{m}"),
        }
    }
}

impl JobError {
    pub fn code(&self) -> &'static str {
        match self {
            JobError::Stale(_) => "stale",
            JobError::CloudConsent => "cloud_consent",
            JobError::Failed(_) => "failed",
        }
    }
}

/// Checks that need only the metadata: run before a job starts.
pub fn preflight(meta: Option<&Meta>, target: &Target, rebuild: bool, allow_cloud: bool) -> Result<(), JobError> {
    let compatible = meta.filter(|m| stale_reason(m, target).is_none());
    if let (Some(m), false) = (meta, rebuild) {
        if let Some(r) = stale_reason(m, target) {
            return Err(JobError::Stale(r));
        }
    }
    let consented = !rebuild && compatible.is_some_and(|m| m.cloud_opt_in);
    if target.cloud && !allow_cloud && !consented {
        return Err(JobError::CloudConsent);
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Run
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Stage {
    Scan,
    Embed,
    Write,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Progress {
    pub stage: Stage,
    /// Files read so far / files to read (new or changed).
    pub files_done: usize,
    pub files_total: usize,
    pub chunks_embedded: usize,
    pub chunks_reused: usize,
    /// Course-relative path of the file being embedded.
    pub current: Option<String>,
    /// Waiting for a transcription to finish.
    pub paused: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Skipped {
    pub path: String,
    pub reason: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Outcome {
    /// Files and chunks in the index now.
    pub files: usize,
    pub chunks: usize,
    /// Files read and (re)chunked.
    pub files_indexed: usize,
    pub files_unchanged: usize,
    pub files_removed: usize,
    pub chunks_embedded: usize,
    /// Chunks of changed files whose vectors were reused.
    pub chunks_reused: usize,
    pub skipped: Vec<Skipped>,
    /// The scan hit [`MAX_FILES`].
    pub truncated: bool,
    pub cancelled: bool,
    /// Every file is indexed (false after a cancel).
    pub complete: bool,
}

pub struct Job<'a> {
    pub ws: &'a WorkspaceState,
    /// Canonical course folder.
    pub course: PathBuf,
    /// Its `.adrianlm/`, resolved through the workspace guard.
    pub marker: PathBuf,
    pub target: Target,
    pub rebuild: bool,
    pub cancel: CancellationToken,
    /// How PDF text is read (a child process in the app).
    pub pdf: PdfText,
}

fn read_limited(path: &Path, limit: u64) -> Result<Vec<u8>, String> {
    let md = std::fs::metadata(path).map_err(|e| e.to_string())?;
    if md.len() > limit {
        return Err(format!("larger than {} MB", limit / (1024 * 1024)));
    }
    std::fs::read(path).map_err(|e| e.to_string())
}

/// Read a candidate through the attach guard (inside the workspace root,
/// not on the deny-list).
fn read_candidate(ws: &WorkspaceState, c: &Candidate) -> Result<(PathBuf, Vec<u8>), String> {
    let (abs, _) = resolve_for_context(ws, &c.source_abs)?;
    let limit = match c.kind {
        ChunkKind::Note => MAX_NOTE_BYTES,
        ChunkKind::Transcript => MAX_TRANSCRIPT_BYTES,
        ChunkKind::Pdf => MAX_INDEX_PDF_BYTES,
    };
    read_limited(&abs, limit).map(|b| (abs, b))
}

/// A PDF's chunks; its text is read off the async runtime.
async fn pdf_chunks(pdf: &PdfText, abs: PathBuf, bytes: Vec<u8>) -> Result<Vec<super::chunk::Chunk>, String> {
    if !bytes[..bytes.len().min(1024)].windows(4).any(|w| w == b"%PDF") {
        return Err("not a valid PDF".into());
    }
    let pdf = pdf.clone();
    let pages = tauri::async_runtime::spawn_blocking(move || pdf.pages(&abs, &bytes))
        .await
        .map_err(|e| e.to_string())??;
    let chunks = chunk_pdf(&pages);
    if chunks.is_empty() {
        return Err("no text (a scanned or image-only PDF)".into());
    }
    Ok(chunks)
}

fn file_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

impl Job<'_> {
    /// Run to the end, a cancel, or an error. `paused()` is polled between
    /// batches; `on_progress` gets every step.
    pub async fn run<E: Embed>(
        &self,
        embedder: &mut E,
        paused: &(dyn Fn() -> bool + Send + Sync),
        on_progress: &mut (dyn FnMut(&Progress) + Send),
    ) -> Result<Outcome, JobError> {
        let mut progress = Progress {
            stage: Stage::Scan,
            files_done: 0,
            files_total: 0,
            chunks_embedded: 0,
            chunks_reused: 0,
            current: None,
            paused: false,
        };
        on_progress(&progress);

        store::recover(&self.marker);
        let old = if self.rebuild {
            None
        } else {
            match store::load(&self.marker) {
                Ok(i) => i,
                Err(e) => return Err(JobError::Stale(e)),
            }
        };
        if let Some(old) = &old {
            if let Some(r) = stale_reason(&old.meta(), &self.target) {
                return Err(JobError::Stale(r));
            }
        }
        let (candidates, truncated) = scan(&self.course);

        let embedding = EmbeddingId {
            provider_id: self.target.provider_id.clone(),
            model: self.target.model.clone(),
            dimensions: old.as_ref().map_or(self.target.dimensions.unwrap_or(0) as usize, |o| o.embedding.dimensions),
        };
        let mut index = Index::new(embedding, self.target.cloud);
        let (mut old_files, mut old_skipped) = old.map(|o| (o.files, o.skipped)).unwrap_or_default();
        let mut out = Outcome { truncated, ..Default::default() };

        // Vectors by embedded-text hash, from the files that will be redone.
        let mut cache: HashMap<String, Vec<f32>> = HashMap::new();
        let mut todo: Vec<&Candidate> = Vec::new();
        for c in &candidates {
            match old_files.get(&c.path) {
                Some(f) if same_stat(c, &f.entry) => {
                    let f = old_files.remove(&c.path).expect("just found");
                    index.files.insert(c.path.clone(), f);
                    out.files_unchanged += 1;
                }
                // Skipped before and unchanged: not retried.
                None if old_skipped.get(&c.path).is_some_and(|s| same_skipped(c, s)) => {
                    let s = old_skipped.remove(&c.path).expect("just found");
                    index.skipped.insert(c.path.clone(), s);
                }
                _ => todo.push(c),
            }
        }
        let dims_now = index.embedding.dimensions;
        for f in old_files.values() {
            for (k, ch) in f.chunks.iter().enumerate() {
                cache.insert(ch.hash.clone(), f.vectors[k * dims_now..(k + 1) * dims_now].to_vec());
            }
        }
        let candidate_paths: HashSet<&str> = candidates.iter().map(|c| c.path.as_str()).collect();
        out.files_removed = old_files.keys().filter(|p| !candidate_paths.contains(p.as_str())).count();
        // Files still to redo keep their old entry until done (checkpoints).
        let mut waiting: HashMap<String, FileData> =
            old_files.into_iter().filter(|(p, _)| candidate_paths.contains(p.as_str())).collect();

        progress.stage = Stage::Embed;
        progress.files_total = todo.len();
        on_progress(&progress);

        let mut last_write = Instant::now();
        for c in todo {
            if self.cancel.is_cancelled() {
                return self.stop(index, waiting, out, &mut progress, on_progress, None);
            }
            progress.current = Some(c.path.clone());
            let (abs, bytes) = match read_candidate(self.ws, c) {
                Ok(b) => b,
                Err(reason) => {
                    waiting.remove(&c.path);
                    index.skipped.insert(c.path.clone(), SkippedEntry { path: c.path.clone(), size: c.size, mtime_ms: c.mtime_ms, reason });
                    progress.files_done += 1;
                    on_progress(&progress);
                    continue;
                }
            };
            let hash = content_hash(&bytes);
            let entry = FileEntry {
                path: c.path.clone(),
                kind: c.kind,
                source: c.source_rel.clone(),
                size: c.size,
                mtime_ms: c.mtime_ms,
                hash: hash.clone(),
                chunks: 0,
            };
            // Same content, new mtime: keep the vectors.
            if waiting.get(&c.path).is_some_and(|f| f.entry.hash == hash && f.entry.kind == c.kind) {
                let mut f = waiting.remove(&c.path).expect("just checked");
                index.skipped.remove(&c.path);
                f.entry = FileEntry { chunks: f.chunks.len(), ..entry };
                index.files.insert(c.path.clone(), f);
                out.files_unchanged += 1;
                progress.files_done += 1;
                on_progress(&progress);
                continue;
            }
            let chunks = match c.kind {
                ChunkKind::Note => match String::from_utf8(bytes) {
                    Ok(t) => Ok(chunk_note(&t)),
                    Err(_) => Err("not UTF-8 text".to_string()),
                },
                ChunkKind::Transcript => serde_json::from_slice::<serde_json::Value>(&bytes)
                    .map_err(|e| format!("invalid transcript: {e}"))
                    .and_then(|v| chunk_transcript(&v)),
                ChunkKind::Pdf => pdf_chunks(&self.pdf, abs, bytes).await,
            };
            let chunks = match chunks {
                Ok(c) => c,
                Err(reason) => {
                    waiting.remove(&c.path);
                    index.skipped.insert(c.path.clone(), SkippedEntry { path: c.path.clone(), size: c.size, mtime_ms: c.mtime_ms, reason });
                    progress.files_done += 1;
                    on_progress(&progress);
                    continue;
                }
            };

            let name = file_name(&c.path);
            let texts: Vec<String> = chunks.iter().map(|ch| ch.embed_text(name)).collect();
            let hashes: Vec<String> = texts.iter().map(|t| content_hash(t.as_bytes())).collect();
            let mut vectors: Vec<Option<Vec<f32>>> = hashes.iter().map(|h| cache.get(h).cloned()).collect();
            let reused = vectors.iter().filter(|v| v.is_some()).count();
            let missing: Vec<usize> = (0..texts.len()).filter(|&k| vectors[k].is_none()).collect();

            for batch in missing.chunks(self.target.batch_size.max(1)) {
                // L-D3: wait while a transcription runs.
                if paused() {
                    progress.paused = true;
                    on_progress(&progress);
                    while paused() && !self.cancel.is_cancelled() {
                        tokio::time::sleep(Duration::from_millis(500)).await;
                    }
                    progress.paused = false;
                    on_progress(&progress);
                }
                if self.cancel.is_cancelled() {
                    keep_partial(&mut index, &mut waiting, &entry, &chunks, &hashes, &vectors);
                    return self.stop(index, waiting, out, &mut progress, on_progress, None);
                }
                let batch_texts: Vec<String> = batch.iter().map(|&k| texts[k].clone()).collect();
                let got = match embedder.embed(&batch_texts, &self.cancel).await {
                    Ok(Some(v)) => v,
                    Ok(None) => {
                        keep_partial(&mut index, &mut waiting, &entry, &chunks, &hashes, &vectors);
                        return self.stop(index, waiting, out, &mut progress, on_progress, None);
                    }
                    Err(e) => {
                        let msg = format!("Embedding {} failed: {e}", c.path);
                        keep_partial(&mut index, &mut waiting, &entry, &chunks, &hashes, &vectors);
                        return self.stop(index, waiting, out, &mut progress, on_progress, Some(msg));
                    }
                };
                if got.len() != batch.len() {
                    let msg = format!("Embedding {} failed: wrong number of vectors", c.path);
                    keep_partial(&mut index, &mut waiting, &entry, &chunks, &hashes, &vectors);
                    return self.stop(index, waiting, out, &mut progress, on_progress, Some(msg));
                }
                for (&k, v) in batch.iter().zip(got) {
                    if index.embedding.dimensions == 0 {
                        index.embedding.dimensions = v.len();
                    }
                    if v.len() != index.embedding.dimensions {
                        let msg = format!(
                            "The embedding model now returns {}-dimensional vectors, the index has {}; rebuild the index",
                            v.len(),
                            index.embedding.dimensions
                        );
                        keep_partial(&mut index, &mut waiting, &entry, &chunks, &hashes, &vectors);
                        return self.stop(index, waiting, out, &mut progress, on_progress, Some(msg));
                    }
                    vectors[k] = Some(v);
                }
                progress.chunks_embedded += batch.len();
                out.chunks_embedded += batch.len();
                on_progress(&progress);
            }

            let dims = index.embedding.dimensions;
            let mut flat = Vec::with_capacity(chunks.len() * dims);
            for v in vectors {
                let v = v.expect("every chunk embedded or reused");
                if v.len() != dims {
                    // A reused vector from an index of another size cannot happen (stale check).
                    let msg = "vector size mismatch; rebuild the index".to_string();
                    return self.stop(index, waiting, out, &mut progress, on_progress, Some(msg));
                }
                flat.extend(v);
            }
            let indexed: Vec<IndexedChunk> = chunks.into_iter().zip(hashes).map(|(chunk, hash)| IndexedChunk { hash, chunk }).collect();
            waiting.remove(&c.path);
            index.skipped.remove(&c.path);
            index.files.insert(c.path.clone(), FileData { entry: FileEntry { chunks: indexed.len(), ..entry }, chunks: indexed, vectors: flat });
            out.files_indexed += 1;
            out.chunks_reused += reused;
            progress.chunks_reused += reused;
            progress.files_done += 1;
            on_progress(&progress);

            if last_write.elapsed() >= Duration::from_secs(CHECKPOINT_SECS) {
                self.write(&index, &waiting, false).map_err(JobError::Failed)?;
                last_write = Instant::now();
            }
        }

        progress.stage = Stage::Write;
        progress.current = None;
        on_progress(&progress);
        index.complete = true;
        self.write(&index, &waiting, true).map_err(JobError::Failed)?;
        out.files = index.files.len();
        out.chunks = index.chunk_count();
        out.skipped = skipped_list(&index);
        out.complete = true;
        Ok(out)
    }

    /// Write `index` plus the old entries of files not yet redone.
    fn write(&self, index: &Index, waiting: &HashMap<String, FileData>, complete: bool) -> Result<(), String> {
        let mut all = index.clone();
        for (p, f) in waiting {
            all.files.entry(p.clone()).or_insert_with(|| f.clone());
        }
        all.complete = complete && waiting.is_empty();
        all.updated_at_ms = store::now_ms();
        store::write(&self.marker, &all)
    }

    /// Cancel or error: save the work done, then report.
    fn stop(
        &self,
        index: Index,
        waiting: HashMap<String, FileData>,
        mut out: Outcome,
        progress: &mut Progress,
        on_progress: &mut (dyn FnMut(&Progress) + Send),
        error: Option<String>,
    ) -> Result<Outcome, JobError> {
        progress.stage = Stage::Write;
        progress.current = None;
        progress.paused = false;
        on_progress(progress);
        let saved = self.write(&index, &waiting, false);
        if let Some(e) = error {
            return Err(JobError::Failed(match saved {
                Ok(()) => format!("{e} (the files finished so far are saved)"),
                Err(w) => format!("{e}; saving the files finished so far also failed: {w}"),
            }));
        }
        saved.map_err(JobError::Failed)?;
        out.files = index.files.len() + waiting.len();
        out.chunks = index.chunk_count() + waiting.values().map(|f| f.chunks.len()).sum::<usize>();
        out.skipped = skipped_list(&index);
        out.cancelled = true;
        Ok(out)
    }
}

/// On a stop part-way through a file, keep its chunks embedded so far as an
/// entry that is always redone (`hash` "partial", mtime 0): the next update
/// reuses their vectors by text hash instead of embedding them again.
fn keep_partial(
    index: &mut Index,
    waiting: &mut HashMap<String, FileData>,
    entry: &FileEntry,
    chunks: &[super::chunk::Chunk],
    hashes: &[String],
    vectors: &[Option<Vec<f32>>],
) {
    let dims = index.embedding.dimensions;
    let mut kept = Vec::new();
    let mut flat = Vec::new();
    for ((chunk, hash), v) in chunks.iter().zip(hashes).zip(vectors) {
        if let Some(v) = v.as_ref().filter(|v| dims > 0 && v.len() == dims) {
            kept.push(IndexedChunk { hash: hash.clone(), chunk: chunk.clone() });
            flat.extend_from_slice(v);
        }
    }
    if kept.is_empty() {
        return;
    }
    waiting.remove(&entry.path);
    index.skipped.remove(&entry.path);
    let entry = FileEntry { hash: "partial".into(), mtime_ms: 0, chunks: kept.len(), ..entry.clone() };
    index.files.insert(entry.path.clone(), FileData { entry, chunks: kept, vectors: flat });
}

fn skipped_list(index: &Index) -> Vec<Skipped> {
    index.skipped.values().map(|s| Skipped { path: s.path.clone(), reason: s.reason.clone() }).collect()
}
