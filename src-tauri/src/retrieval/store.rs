//! Course index on disk (R3, scope §4.2): `<course>/.adrianlm/index/`.
//!
//! - `meta.json`: format and chunker versions, the embedding model that made
//!   the vectors, and one entry per file (course-relative path, size, mtime,
//!   content hash, chunk count). Files are in path order.
//! - `chunks.jsonl`: one chunk per line, in file order (`id`, `path`, `hash`
//!   of the embedded text, then the [`Chunk`] fields).
//! - `vectors.f32`: one normalised little-endian f32 row per chunk, same order.
//!
//! Writes go to `index.tmp-<random>/` and are swapped in (`index` →
//! `index.old-<random>`, tmp → `index`, old removed), so a reader never
//! sees a half-written index. [`recover`] repairs an interrupted swap.

use std::collections::BTreeMap;
use std::io::{BufRead, BufWriter, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::chunk::{Chunk, ChunkKind, CHUNKER_VERSION};

pub const INDEX_DIR: &str = "index";
pub const FORMAT_VERSION: u32 = 1;
const META: &str = "meta.json";
const CHUNKS: &str = "chunks.jsonl";
const VECTORS: &str = "vectors.f32";

/// The embedding model the vectors come from. Vectors of two models are
/// never mixed (scope §4.2).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EmbeddingId {
    pub provider_id: String,
    pub model: String,
    /// Vector length (0 while the index holds no vectors).
    pub dimensions: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileEntry {
    /// Course-relative, `/`-separated. For a transcript: the media file
    /// (what a citation opens).
    pub path: String,
    pub kind: ChunkKind,
    /// Transcripts: the `.transcription.json` that was read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    /// Of the file that was read (the note, or the transcript JSON).
    pub size: u64,
    pub mtime_ms: u64,
    pub hash: String,
    pub chunks: usize,
}

/// A file that could not be indexed (too large, not UTF-8, invalid
/// transcript). Retried only once its size or mtime changes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SkippedEntry {
    pub path: String,
    pub size: u64,
    pub mtime_ms: u64,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Meta {
    pub version: u32,
    pub chunker_version: u32,
    pub embedding: EmbeddingId,
    /// The provider is not on this machine and the user agreed to send the
    /// course text to it (scope R-D1).
    #[serde(default)]
    pub cloud_opt_in: bool,
    /// False for a checkpoint written by a cancelled or failed job: some
    /// files are missing or out of date. The next update finishes it.
    pub complete: bool,
    pub updated_at_ms: u64,
    pub files: Vec<FileEntry>,
    #[serde(default)]
    pub skipped: Vec<SkippedEntry>,
}

impl Meta {
    pub fn chunk_count(&self) -> usize {
        self.files.iter().map(|f| f.chunks).sum()
    }
}

/// A chunk with the hash of the text that was embedded for it (vectors of an
/// unchanged chunk are reused when its file changes).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct IndexedChunk {
    pub hash: String,
    #[serde(flatten)]
    pub chunk: Chunk,
}

#[derive(Debug, Clone, PartialEq)]
pub struct FileData {
    pub entry: FileEntry,
    pub chunks: Vec<IndexedChunk>,
    /// `chunks.len() × dimensions` floats.
    pub vectors: Vec<f32>,
}

/// A whole index in memory.
#[derive(Debug, Clone, PartialEq)]
pub struct Index {
    pub embedding: EmbeddingId,
    pub cloud_opt_in: bool,
    pub complete: bool,
    pub updated_at_ms: u64,
    pub files: BTreeMap<String, FileData>,
    pub skipped: BTreeMap<String, SkippedEntry>,
}

impl Index {
    pub fn new(embedding: EmbeddingId, cloud_opt_in: bool) -> Self {
        Self {
            embedding,
            cloud_opt_in,
            complete: false,
            updated_at_ms: 0,
            files: BTreeMap::new(),
            skipped: BTreeMap::new(),
        }
    }

    pub fn chunk_count(&self) -> usize {
        self.files.values().map(|f| f.chunks.len()).sum()
    }

    pub fn meta(&self) -> Meta {
        Meta {
            version: FORMAT_VERSION,
            chunker_version: CHUNKER_VERSION,
            embedding: self.embedding.clone(),
            cloud_opt_in: self.cloud_opt_in,
            complete: self.complete,
            updated_at_ms: self.updated_at_ms,
            files: self.files.values().map(|f| f.entry.clone()).collect(),
            skipped: self.skipped.values().cloned().collect(),
        }
    }
}

#[derive(Serialize, Deserialize)]
struct ChunkLine {
    id: usize,
    path: String,
    #[serde(flatten)]
    chunk: IndexedChunk,
}

/// FNV-1a 64 as 16 hex digits: change detection, not security.
pub fn content_hash(bytes: &[u8]) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in bytes {
        h ^= *b as u64;
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    format!("{h:016x}")
}

pub fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn rand_suffix() -> String {
    let mut b = [0u8; 4];
    getrandom::fill(&mut b).expect("OS random source");
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn io_err(what: &str, path: &Path, e: std::io::Error) -> String {
    format!("Cannot {what} {}: {e}", path.display())
}

/// Write `index` under `marker` (the course's `.adrianlm/`) and swap it in.
/// Blocking. `marker` must already be resolved through the workspace guard.
pub fn write(marker: &Path, index: &Index) -> Result<(), String> {
    let dims = index.embedding.dimensions;
    for f in index.files.values() {
        if f.vectors.len() != f.chunks.len() * dims || f.entry.chunks != f.chunks.len() {
            return Err(format!("index for {} is inconsistent", f.entry.path));
        }
    }
    let tmp = marker.join(format!("{INDEX_DIR}.tmp-{}", rand_suffix()));
    std::fs::create_dir(&tmp).map_err(|e| io_err("create", &tmp, e))?;
    let result = (|| {
        let meta = serde_json::to_string_pretty(&index.meta()).map_err(|e| e.to_string())?;
        std::fs::write(tmp.join(META), meta).map_err(|e| io_err("write", &tmp.join(META), e))?;

        let p = tmp.join(CHUNKS);
        let mut w = BufWriter::new(std::fs::File::create(&p).map_err(|e| io_err("create", &p, e))?);
        let mut id = 0;
        for f in index.files.values() {
            for c in &f.chunks {
                let line = ChunkLine { id, path: f.entry.path.clone(), chunk: c.clone() };
                serde_json::to_writer(&mut w, &line).map_err(|e| e.to_string())?;
                w.write_all(b"\n").map_err(|e| io_err("write", &p, e))?;
                id += 1;
            }
        }
        w.flush().map_err(|e| io_err("write", &p, e))?;

        let p = tmp.join(VECTORS);
        let mut w = BufWriter::new(std::fs::File::create(&p).map_err(|e| io_err("create", &p, e))?);
        for f in index.files.values() {
            for x in &f.vectors {
                w.write_all(&x.to_le_bytes()).map_err(|e| io_err("write", &p, e))?;
            }
        }
        w.into_inner().map_err(|e| e.to_string())?.sync_all().map_err(|e| io_err("write", &p, e))?;
        Ok(())
    })();
    if let Err(e) = result {
        let _ = std::fs::remove_dir_all(&tmp);
        return Err(e);
    }

    let live = marker.join(INDEX_DIR);
    let old = marker.join(format!("{INDEX_DIR}.old-{}", rand_suffix()));
    let had_live = live.exists();
    if had_live {
        std::fs::rename(&live, &old).map_err(|e| io_err("move", &live, e))?;
    }
    if let Err(e) = std::fs::rename(&tmp, &live) {
        if had_live {
            let _ = std::fs::rename(&old, &live);
        }
        let _ = std::fs::remove_dir_all(&tmp);
        return Err(io_err("replace", &live, e));
    }
    if had_live {
        let _ = std::fs::remove_dir_all(&old);
    }
    Ok(())
}

fn leftovers(marker: &Path, prefix: &str) -> Vec<PathBuf> {
    let Ok(rd) = std::fs::read_dir(marker) else { return Vec::new() };
    let mut out: Vec<PathBuf> = rd
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().starts_with(prefix))
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .map(|e| e.path())
        .collect();
    out.sort();
    out
}

/// Repair after a crash: put back an `index.old-*` if the swap stopped
/// half-way, and remove temp and old folders. Call only while no job runs
/// for this course.
pub fn recover(marker: &Path) {
    let live = marker.join(INDEX_DIR);
    let olds = leftovers(marker, &format!("{INDEX_DIR}.old-"));
    if !live.exists() {
        if let Some(o) = olds.last() {
            let _ = std::fs::rename(o, &live);
        }
    }
    for p in leftovers(marker, &format!("{INDEX_DIR}.old-")).into_iter().chain(leftovers(marker, &format!("{INDEX_DIR}.tmp-"))) {
        let _ = std::fs::remove_dir_all(p);
    }
}

/// `meta.json` only (status without reading the vectors). `Ok(None)`: no index.
pub fn load_meta(marker: &Path) -> Result<Option<Meta>, String> {
    // A planted link could point the index (and later the prompt) at files
    // outside the workspace.
    if std::fs::symlink_metadata(marker.join(INDEX_DIR)).is_ok_and(|m| !m.is_dir()) {
        return Err("the index folder is not a plain folder".into());
    }
    let p = marker.join(INDEX_DIR).join(META);
    let text = match std::fs::read_to_string(&p) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(io_err("read", &p, e)),
    };
    let meta: Meta = serde_json::from_str(&text).map_err(|e| format!("index metadata is damaged: {e}"))?;
    if meta.version != FORMAT_VERSION {
        return Err(format!("index format {} is not supported", meta.version));
    }
    Ok(Some(meta))
}

/// The whole index. `Ok(None)`: no index. Any inconsistency between the
/// three files is an error (the caller offers a rebuild).
pub fn load(marker: &Path) -> Result<Option<Index>, String> {
    let Some(mut meta) = load_meta(marker)? else { return Ok(None) };
    let skipped = std::mem::take(&mut meta.skipped).into_iter().map(|e| (e.path.clone(), e)).collect();
    let dir = marker.join(INDEX_DIR);
    let dims = meta.embedding.dimensions;
    let total = meta.chunk_count();

    let p = dir.join(VECTORS);
    let bytes = std::fs::read(&p).map_err(|e| io_err("read", &p, e))?;
    if bytes.len() != total * dims * 4 {
        return Err(format!("index is damaged: {} bytes of vectors for {total} chunks of {dims}", bytes.len()));
    }
    let floats: Vec<f32> = bytes.chunks_exact(4).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect();

    let p = dir.join(CHUNKS);
    let file = std::fs::File::open(&p).map_err(|e| io_err("read", &p, e))?;
    let mut lines = std::io::BufReader::new(file).lines();
    let mut files = BTreeMap::new();
    let mut id = 0;
    for entry in meta.files {
        let mut chunks = Vec::with_capacity(entry.chunks);
        for _ in 0..entry.chunks {
            let line = lines
                .next()
                .ok_or("index is damaged: fewer chunks than listed")?
                .map_err(|e| io_err("read", &p, e))?;
            let cl: ChunkLine = serde_json::from_str(&line).map_err(|e| format!("index is damaged: {e}"))?;
            if cl.id != id || cl.path != entry.path {
                return Err("index is damaged: chunks out of order".into());
            }
            chunks.push(cl.chunk);
            id += 1;
        }
        let start = (id - chunks.len()) * dims;
        let vectors = floats[start..id * dims].to_vec();
        files.insert(entry.path.clone(), FileData { entry, chunks, vectors });
    }
    if lines.next().is_some_and(|l| l.is_ok_and(|l| !l.trim().is_empty())) {
        return Err("index is damaged: more chunks than listed".into());
    }
    Ok(Some(Index {
        embedding: meta.embedding,
        cloud_opt_in: meta.cloud_opt_in,
        complete: meta.complete,
        updated_at_ms: meta.updated_at_ms,
        files,
        skipped,
    }))
}
