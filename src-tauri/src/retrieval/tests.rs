//! Index store and job (R3) against a temp workspace and a fake embedder.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use serde_json::json;
use tokio_util::sync::CancellationToken;

use super::chunk::ChunkKind;
use super::job::{self, Embed, EmbedFuture, Job, JobError, Outcome, Pending, Progress, Stage, Target};
use super::store::{self, content_hash, Index};
use crate::course;
use crate::llm::LlmError;
use crate::workspace::{test_workspace, WorkspaceState};

/// Deterministic unit vectors from the text; records every batch.
#[derive(Default)]
struct Fake {
    dims: usize,
    calls: Vec<Vec<String>>,
    fail_at: Option<usize>,
    cancel_at: Option<usize>,
}

fn fake(dims: usize) -> Fake {
    Fake { dims, ..Default::default() }
}

fn vector_for(text: &str, dims: usize) -> Vec<f32> {
    let h = u64::from_str_radix(&content_hash(text.as_bytes()), 16).unwrap();
    let v: Vec<f32> = (0..dims).map(|i| ((h.rotate_left(i as u32 * 7) & 0xff) as f32) + 1.0).collect();
    let n = v.iter().map(|x| x * x).sum::<f32>().sqrt();
    v.into_iter().map(|x| x / n).collect()
}

impl Embed for Fake {
    fn embed<'a>(&'a mut self, texts: &'a [String], cancel: &'a CancellationToken) -> EmbedFuture<'a> {
        Box::pin(async move {
            self.calls.push(texts.to_vec());
            let n = self.calls.len();
            if self.fail_at == Some(n) {
                return Err(LlmError::Network("connection refused".into()));
            }
            if self.cancel_at == Some(n) {
                cancel.cancel();
                return Ok(None);
            }
            Ok(Some(texts.iter().map(|t| vector_for(t, self.dims)).collect()))
        })
    }
}

impl Fake {
    fn texts(&self) -> Vec<&str> {
        self.calls.iter().flatten().map(String::as_str).collect()
    }
}

fn target(model: &str, dims: Option<u32>) -> Target {
    Target { provider_id: "ollama".into(), model: model.into(), dimensions: dims, batch_size: 4, cloud: false }
}

fn write(path: &Path, text: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

fn transcript(n: usize) -> String {
    let segments: Vec<_> = (0..n)
        .map(|i| json!({ "start": i as f64 * 10.0, "end": i as f64 * 10.0 + 9.0, "text": format!("Bellman equation, part {i}."), "speaker": "SPEAKER_00" }))
        .collect();
    json!({ "segments": segments }).to_string()
}

const RANK: &str = "# Rank\n\nThe rank of a matrix.\n\n# SVD\n\nSingular values.\n\n# Determinant\n\nZero when singular.\n";

/// A marked course with notes, a transcript, and things that must not be indexed.
fn course_fixture(root: &Path) -> PathBuf {
    let c = root.join("Linear Algebra");
    fs::create_dir_all(c.join(course::MARKER_DIR)).unwrap();
    write(&c.join("week1/notes.md"), "# Week 1\n\nVectors and spaces.\n\n## Bases\n\nA basis spans.\n");
    write(&c.join("week1/lecture.mp4"), "video");
    write(&c.join("week1/lecture.transcription.json"), &transcript(5));
    write(&c.join("week2/rank.md"), RANK);
    // Not indexed:
    write(&c.join("orphan.transcription.json"), &transcript(2)); // no media
    write(&c.join(".env"), "SECRET=1");
    write(&c.join("server.pem"), "key");
    write(&c.join("node_modules/pkg/readme.md"), "# x\n\nnode\n");
    write(&c.join(".obsidian/notes.md"), "# x\n\nhidden\n");
    write(&c.join("week1/data.csv"), "a,b\n");
    write(&c.join("sub/other.md"), "# Other course\n\ntext\n");
    fs::create_dir_all(c.join("sub").join(course::MARKER_DIR)).unwrap();
    write(&root.join("outside.md"), "# Outside\n\ntext\n");
    #[cfg(unix)]
    std::os::unix::fs::symlink(root.join("outside.md"), c.join("link.md")).unwrap();
    // Read but skipped:
    fs::write(c.join("week2/bad.md"), [0xff, 0xfe, 0x00, b'#']).unwrap();
    fs::canonicalize(c).unwrap()
}

fn make_job<'a>(ws: &'a WorkspaceState, course_dir: &Path, t: Target, rebuild: bool) -> Job<'a> {
    let marker = course::ensure_marker(ws, course_dir).unwrap();
    Job { ws, course: course_dir.to_path_buf(), marker, target: t, rebuild, cancel: CancellationToken::new(), pdf: crate::pdf::PdfText::InProcess }
}

async fn run_with(job: &Job<'_>, emb: &mut Fake, paused: &(dyn Fn() -> bool + Send + Sync)) -> (Result<Outcome, JobError>, Vec<Progress>) {
    let mut events = Vec::new();
    let r = job.run(emb, paused, &mut |p: &Progress| events.push(p.clone())).await;
    (r, events)
}

async fn run(job: &Job<'_>, emb: &mut Fake) -> Outcome {
    run_with(job, emb, &|| false).await.0.expect("job succeeds")
}

fn load(course_dir: &Path) -> Index {
    store::load(&course_dir.join(course::MARKER_DIR)).unwrap().expect("index exists")
}

fn paths(i: &Index) -> Vec<&str> {
    i.files.keys().map(String::as_str).collect()
}

#[tokio::test]
async fn first_index_then_only_changes_are_embedded() {
    let (_tmp, root, ws) = test_workspace();
    let c = course_fixture(&root);
    let job = make_job(&ws, &c, target("m", Some(8)), false);

    let mut emb = fake(8);
    let out = run(&job, &mut emb).await;
    let idx = load(&c);
    assert_eq!(paths(&idx), ["week1/lecture.mp4", "week1/notes.md", "week2/rank.md"]);
    assert_eq!((out.files, out.files_indexed, out.files_unchanged, out.files_removed), (3, 3, 0, 0));
    assert_eq!(out.skipped.iter().map(|s| s.path.as_str()).collect::<Vec<_>>(), ["week2/bad.md"]);
    assert!(out.complete && !out.cancelled && idx.complete);
    assert_eq!(out.chunks, idx.chunk_count());
    assert_eq!(out.chunks_embedded, out.chunks);
    assert!(emb.calls.iter().all(|b| b.len() <= 4), "batch size");

    // Transcript: cited as the media file, read from the JSON; anchors are times.
    let t = &idx.files["week1/lecture.mp4"];
    assert_eq!((t.entry.kind, t.entry.source.as_deref()), (ChunkKind::Transcript, Some("week1/lecture.transcription.json")));
    assert_eq!(t.chunks[0].chunk.anchor().as_deref(), Some("t=0"));
    assert!(emb.texts().iter().any(|x| x.starts_with("lecture.mp4 · 00:00–")));
    // Notes: heading path in the embedded text, slug anchors.
    let n = &idx.files["week2/rank.md"];
    assert_eq!(n.chunks.iter().map(|c| c.chunk.slug.clone().unwrap()).collect::<Vec<_>>(), ["rank", "svd", "determinant"]);
    assert!(emb.texts().contains(&"rank.md › SVD\n\n# SVD\n\nSingular values."));
    // Vectors stored in chunk order, normalised, as embedded.
    for f in idx.files.values() {
        assert_eq!(f.vectors.len(), f.chunks.len() * 8);
        for (k, ch) in f.chunks.iter().enumerate() {
            let name = f.entry.path.rsplit('/').next().unwrap();
            assert_eq!(&f.vectors[k * 8..(k + 1) * 8], vector_for(&ch.chunk.embed_text(name), 8).as_slice());
        }
    }
    // Nothing from the deny-list, dot-folders, node_modules, a nested course or a link.
    let chunks_json = fs::read_to_string(c.join(".adrianlm/index/chunks.jsonl")).unwrap();
    for bad in ["SECRET", "\\n\\nnode", "hidden", "Other course", "Outside", "orphan", "node_modules", "link.md"] {
        assert!(!chunks_json.contains(bad), "{bad} leaked");
    }

    // No change: nothing read or embedded.
    let mut emb = fake(8);
    let out = run(&job, &mut emb).await;
    assert_eq!((out.files_unchanged, out.files_indexed, out.chunks_embedded), (3, 0, 0));
    assert!(emb.calls.is_empty());
    // The unreadable note stays skipped without being retried, and is not pending.
    assert_eq!(out.skipped.len(), 1);
    assert_eq!(job::pending(Some(&load(&c).meta()), &job::scan(&c).0), Pending::default());
    assert_eq!(load(&c).meta().skipped[0].reason, "not UTF-8 text");

    // Touched, same content: read and hashed, still nothing embedded.
    let f = fs::File::options().write(true).open(c.join("week1/notes.md")).unwrap();
    f.set_modified(SystemTime::now() + Duration::from_secs(10)).unwrap();
    drop(f);
    assert_eq!(job::pending(Some(&load(&c).meta()), &job::scan(&c).0), Pending { new: 0, changed: 1, removed: 0 });
    let mut emb = fake(8);
    let out = run(&job, &mut emb).await;
    assert_eq!((out.files_unchanged, out.chunks_embedded), (3, 0));
    assert!(emb.calls.is_empty());
    assert_eq!(job::pending(Some(&load(&c).meta()), &job::scan(&c).0), Pending::default(), "new mtime recorded");

    // One section edited: only that chunk is embedded, the others reused.
    write(&c.join("week2/rank.md"), &RANK.replace("Singular values.", "Singular values, sorted."));
    let mut emb = fake(8);
    let out = run(&job, &mut emb).await;
    assert_eq!((out.files_indexed, out.files_unchanged, out.chunks_embedded, out.chunks_reused), (1, 2, 1, 2));
    assert_eq!(emb.texts(), ["rank.md › SVD\n\n# SVD\n\nSingular values, sorted."]);

    // A skipped file that changes is retried.
    write(&c.join("week2/bad.md"), "# Fixed\n\nNow text.\n");
    let out = run(&job, &mut fake(8)).await;
    assert_eq!((out.files_indexed, out.skipped.len(), out.files), (1, 0, 4));

    // A deleted file leaves the index; a new one enters.
    fs::remove_file(c.join("week1/notes.md")).unwrap();
    write(&c.join("week3/new.md"), "# New\n\nFresh.\n");
    let mut emb = fake(8);
    let out = run(&job, &mut emb).await;
    assert_eq!((out.files_removed, out.files_indexed, out.files), (1, 1, 4));
    assert_eq!(paths(&load(&c)), ["week1/lecture.mp4", "week2/bad.md", "week2/rank.md", "week3/new.md"]);
}

fn many_notes(root: &Path, n: usize) -> PathBuf {
    let c = root.join("course");
    fs::create_dir_all(c.join(course::MARKER_DIR)).unwrap();
    for i in 0..n {
        write(&c.join(format!("n{i}.md")), &format!("# Note {i}\n\nText {i}.\n"));
    }
    fs::canonicalize(c).unwrap()
}

#[tokio::test]
async fn cancel_keeps_finished_files_and_resume_completes() {
    let (_tmp, root, ws) = test_workspace();
    let c = many_notes(&root, 6);
    let job = make_job(&ws, &c, target("m", Some(8)), false);

    // One chunk per note → one call per note; the 3rd call cancels.
    let mut emb = Fake { dims: 8, cancel_at: Some(3), ..Default::default() };
    let (r, events) = run_with(&job, &mut emb, &|| false).await;
    let out = r.unwrap();
    assert!(out.cancelled && !out.complete);
    assert_eq!(events.last().unwrap().stage, Stage::Write);
    let partial = load(&c);
    assert!(!partial.complete);
    assert_eq!(paths(&partial), ["n0.md", "n1.md"]);

    // Resume: only the four missing notes are embedded.
    let job = make_job(&ws, &c, target("m", Some(8)), false);
    let mut emb = fake(8);
    let out = run(&job, &mut emb).await;
    assert_eq!((out.files_unchanged, out.files_indexed, out.chunks_embedded), (2, 4, 4));
    let resumed = load(&c);
    assert!(resumed.complete);

    // Same result as indexing from scratch.
    let job = make_job(&ws, &c, target("m", Some(8)), true);
    run(&job, &mut fake(8)).await;
    let fresh = load(&c);
    assert_eq!(resumed.files, fresh.files);
}

#[tokio::test]
async fn cancel_inside_a_long_file_keeps_its_finished_chunks() {
    let (_tmp, root, ws) = test_workspace();
    let c = root.join("course");
    fs::create_dir_all(c.join(course::MARKER_DIR)).unwrap();
    write(&c.join("lecture.mp4"), "video");
    write(&c.join("lecture.transcription.json"), &transcript(400));
    let c = fs::canonicalize(c).unwrap();

    // Batches of 4; cancel on the 3rd: 8 chunks done.
    let mut emb = Fake { dims: 8, cancel_at: Some(3), ..Default::default() };
    let out = run(&make_job(&ws, &c, target("m", Some(8)), false), &mut emb).await;
    assert!(out.cancelled);
    let partial = load(&c);
    let f = &partial.files["lecture.mp4"];
    assert_eq!((f.chunks.len(), f.entry.hash.as_str(), f.entry.mtime_ms), (8, "partial", 0));
    assert_eq!(job::pending(Some(&partial.meta()), &job::scan(&c).0).changed, 1, "always redone");

    let mut emb = fake(8);
    let out = run(&make_job(&ws, &c, target("m", Some(8)), false), &mut emb).await;
    assert!(out.complete);
    assert_eq!(out.chunks_reused, 8);
    assert_eq!(out.chunks_embedded + 8, out.chunks, "nothing embedded twice");
}

#[tokio::test]
async fn checkpoint_keeps_old_entries_of_files_not_yet_redone() {
    let (_tmp, root, ws) = test_workspace();
    let c = many_notes(&root, 2);
    let job = make_job(&ws, &c, target("m", Some(8)), false);
    run(&job, &mut fake(8)).await;
    let before = load(&c);

    for i in 0..2 {
        write(&c.join(format!("n{i}.md")), &format!("# Note {i}\n\nEdited text {i}.\n"));
    }
    let mut emb = Fake { dims: 8, cancel_at: Some(1), ..Default::default() };
    assert!(run(&job, &mut emb).await.cancelled);
    let after = load(&c);
    assert!(!after.complete);
    assert_eq!(after.files, before.files, "old entries kept, nothing half-done");

    let mut emb = fake(8);
    let out = run(&make_job(&ws, &c, target("m", Some(8)), false), &mut emb).await;
    assert_eq!(out.files_indexed, 2);
    assert!(load(&c).complete);
}

#[tokio::test]
async fn embedding_error_saves_finished_files() {
    let (_tmp, root, ws) = test_workspace();
    let c = many_notes(&root, 3);
    let job = make_job(&ws, &c, target("m", Some(8)), false);
    let mut emb = Fake { dims: 8, fail_at: Some(2), ..Default::default() };
    let err = run_with(&job, &mut emb, &|| false).await.0.unwrap_err();
    assert!(matches!(&err, JobError::Failed(m) if m.contains("n1.md") && m.contains("connection refused") && m.contains("saved")), "{err:?}");
    let idx = load(&c);
    assert_eq!((paths(&idx), idx.complete), (vec!["n0.md"], false));
}

#[tokio::test]
async fn stale_index_needs_a_rebuild() {
    let (_tmp, root, ws) = test_workspace();
    let c = many_notes(&root, 2);
    run(&make_job(&ws, &c, target("m", Some(8)), false), &mut fake(8)).await;
    let meta = load(&c).meta();

    for t in [target("other-model", Some(8)), target("m", Some(16)), Target { provider_id: "p-1".into(), ..target("m", Some(8)) }] {
        assert!(job::stale_reason(&meta, &t).is_some());
        assert!(matches!(job::preflight(Some(&meta), &t, false, false), Err(JobError::Stale(_))));
        assert!(job::preflight(Some(&meta), &t, true, false).is_ok());
        let r = run_with(&make_job(&ws, &c, t, false), &mut fake(8), &|| false).await.0;
        assert!(matches!(r, Err(JobError::Stale(_))), "{r:?}");
    }
    assert_eq!(load(&c).meta(), meta, "a refused job changes nothing");
    assert!(job::stale_reason(&meta, &target("m", None)).is_none(), "no size requested: the index decides");

    // Rebuild with another model replaces every vector.
    let mut emb = fake(16);
    let out = run(&make_job(&ws, &c, target("other-model", Some(16)), true), &mut emb).await;
    assert_eq!(out.chunks_embedded, 2);
    let idx = load(&c);
    assert_eq!((idx.embedding.model.as_str(), idx.embedding.dimensions), ("other-model", 16));
}

#[tokio::test]
async fn model_without_requested_size_must_keep_its_size() {
    let (_tmp, root, ws) = test_workspace();
    let c = many_notes(&root, 1);
    run(&make_job(&ws, &c, target("m", None), false), &mut fake(8)).await;
    assert_eq!(load(&c).embedding.dimensions, 8, "taken from the first vector");
    write(&c.join("n0.md"), "# Note 0\n\nChanged.\n");
    let r = run_with(&make_job(&ws, &c, target("m", None), false), &mut fake(4), &|| false).await.0;
    assert!(matches!(&r, Err(JobError::Failed(m)) if m.contains("rebuild")), "{r:?}");
    assert_eq!(load(&c).embedding.dimensions, 8);
}

#[test]
fn cloud_embedder_needs_the_course_opt_in() {
    let cloud = Target { cloud: true, ..target("m", Some(8)) };
    assert_eq!(job::preflight(None, &cloud, false, false), Err(JobError::CloudConsent));
    assert!(job::preflight(None, &cloud, false, true).is_ok());
    let mut idx = Index::new(store::EmbeddingId { provider_id: "ollama".into(), model: "m".into(), dimensions: 8 }, true);
    idx.complete = true;
    let meta = idx.meta();
    assert!(job::preflight(Some(&meta), &cloud, false, false).is_ok(), "opt-in stored with the index");
    assert_eq!(job::preflight(Some(&meta), &cloud, true, false), Err(JobError::CloudConsent), "a rebuild asks again");
    idx.cloud_opt_in = false;
    assert_eq!(job::preflight(Some(&idx.meta()), &cloud, false, false), Err(JobError::CloudConsent));
    assert!(job::preflight(None, &target("m", Some(8)), false, false).is_ok(), "local needs no opt-in");
    assert_eq!(JobError::CloudConsent.code(), "cloud_consent");
}

#[tokio::test]
async fn cloud_opt_in_is_stored_with_the_index() {
    let (_tmp, root, ws) = test_workspace();
    let c = many_notes(&root, 1);
    run(&make_job(&ws, &c, Target { cloud: true, ..target("m", Some(8)) }, false), &mut fake(8)).await;
    assert!(load(&c).cloud_opt_in);
}

#[tokio::test]
async fn job_waits_while_paused() {
    let (_tmp, root, ws) = test_workspace();
    let c = many_notes(&root, 1);
    let polls = std::sync::atomic::AtomicUsize::new(0);
    let paused = || polls.fetch_add(1, std::sync::atomic::Ordering::SeqCst) < 2;
    let (r, events) = run_with(&make_job(&ws, &c, target("m", Some(8)), false), &mut fake(8), &paused).await;
    assert!(r.unwrap().complete);
    let flags: Vec<bool> = events.iter().filter(|e| e.stage == Stage::Embed).map(|e| e.paused).collect();
    assert!(flags.windows(2).any(|w| w == [true, false]), "{flags:?}");
}

#[tokio::test]
async fn cancel_while_paused_stops() {
    let (_tmp, root, ws) = test_workspace();
    let c = many_notes(&root, 1);
    let job = make_job(&ws, &c, target("m", Some(8)), false);
    let token = job.cancel.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(200)).await;
        token.cancel();
    });
    let mut emb = fake(8);
    let out = tokio::time::timeout(Duration::from_secs(5), run_with(&job, &mut emb, &|| true)).await.unwrap().0.unwrap();
    assert!(out.cancelled && emb.calls.is_empty());
}

#[tokio::test]
async fn damaged_or_linked_index_and_interrupted_swap() {
    let (_tmp, root, ws) = test_workspace();
    let c = many_notes(&root, 2);
    let marker = c.join(course::MARKER_DIR);
    run(&make_job(&ws, &c, target("m", Some(8)), false), &mut fake(8)).await;
    let good = load(&c);

    // A swap that stopped after moving the live index away is repaired.
    fs::rename(marker.join("index"), marker.join("index.old-1234")).unwrap();
    fs::create_dir(marker.join("index.tmp-5678")).unwrap();
    store::recover(&marker);
    assert_eq!(load(&c), good);
    assert!(!marker.join("index.tmp-5678").exists() && !marker.join("index.old-1234").exists());

    // Truncated vectors: refused, a rebuild repairs it.
    let v = marker.join("index/vectors.f32");
    let bytes = fs::read(&v).unwrap();
    fs::write(&v, &bytes[..bytes.len() - 4]).unwrap();
    assert!(store::load(&marker).is_err());
    let r = run_with(&make_job(&ws, &c, target("m", Some(8)), false), &mut fake(8), &|| false).await.0;
    assert!(matches!(&r, Err(JobError::Stale(m)) if m.contains("damaged")), "{r:?}");
    run(&make_job(&ws, &c, target("m", Some(8)), true), &mut fake(8)).await;
    assert_eq!(load(&c).files, good.files);

    // An `index` that is a link is never read.
    #[cfg(unix)]
    {
        let elsewhere = root.join("elsewhere");
        fs::rename(marker.join("index"), &elsewhere).unwrap();
        std::os::unix::fs::symlink(&elsewhere, marker.join("index")).unwrap();
        assert!(store::load_meta(&marker).is_err());
    }
}

#[tokio::test]
async fn files_deleted_or_denied_after_the_scan_are_skipped() {
    // A note that is a hard-to-read file (too large) is skipped with a reason.
    let (_tmp, root, ws) = test_workspace();
    let c = many_notes(&root, 1);
    let big = "x".repeat(job::MAX_NOTE_BYTES as usize + 1);
    write(&c.join("big.md"), &big);
    let out = run(&make_job(&ws, &c, target("m", Some(8)), false), &mut fake(8)).await;
    assert_eq!(out.skipped.len(), 1);
    assert!(out.skipped[0].path == "big.md" && out.skipped[0].reason.contains("larger than"), "{:?}", out.skipped);
    assert_eq!(paths(&load(&c)), ["n0.md"]);
}

#[test]
fn store_roundtrip_and_hash() {
    assert_eq!(content_hash(b""), "cbf29ce484222325");
    assert_ne!(content_hash(b"a"), content_hash(b"b"));
    let tmp = tempfile::tempdir().unwrap();
    assert_eq!(store::load(tmp.path()).unwrap(), None, "no index yet");
    let idx = Index::new(store::EmbeddingId { provider_id: "ollama".into(), model: "m".into(), dimensions: 0 }, false);
    store::write(tmp.path(), &idx).unwrap();
    assert_eq!(store::load(tmp.path()).unwrap().unwrap().files.len(), 0);
}

/// R5: "Search course" in a chat. The question embedder is unreachable, so
/// the search falls back to keywords (and says so).
#[tokio::test]
async fn retrieve_for_chat_builds_cited_passages() {
    use super::commands::{retrieve_for_chat, RetrievalRequest, SearchCache};
    use crate::llm::{config, embed_settings, registry::Registry, secrets::MemoryStore, LlmState};
    use std::sync::Arc;

    let (_tmp, root, ws) = test_workspace();
    let c = root.join("LA");
    write(&c.join("week3/decompositions.md"), "# Decompositions\n\n## SVD\n\nThe singular value decomposition factors any matrix.\n");
    write(&c.join("week1/intro.md"), "# Intro\n\nVectors and matrices.\n");
    write(&c.join("week6/lecture.mp4"), "");
    write(&c.join("week6/lecture.transcription.json"), &transcript(3));
    let c = fs::canonicalize(&c).unwrap();
    run(&make_job(&ws, &c, target("m", None), false), &mut fake(8)).await;

    let app = root.join("../llm");
    fs::create_dir_all(&app).unwrap();
    let mut providers = config::default_providers();
    providers[0].base_url = "http://127.0.0.1:9".into();
    let llm = LlmState::new(
        Registry::new(app.clone(), providers, Arc::new(MemoryStore::default())),
        embed_settings::EmbeddingStore::new(app, embed_settings::EmbeddingSettings { provider_id: "ollama".into(), model: "m".into(), dimensions: None, batch_size: 4 }),
    );
    let cache = SearchCache::default();
    let req = RetrievalRequest { path: c.join("week1/intro.md").display().to_string(), k: None, budget: None };

    let (block, r) = retrieve_for_chat(&llm, &ws, &cache, &req, "What is the SVD?", 10_000).await.unwrap();
    let block = block.unwrap();
    assert_eq!(r.mode, "keyword");
    assert!(r.warning.as_deref().unwrap().contains("keywords only"));
    assert_eq!(r.passages[0].label, "LA/week3/decompositions.md › Decompositions › SVD");
    assert_eq!(r.passages[0].anchor.as_deref(), Some("svd"));
    assert!(block.contains("course \"LA\""));
    assert!(block.contains("path=\"LA/week3/decompositions.md\" cite=\"adrianlm://open?path=LA/week3/decompositions.md#svd\">"));
    assert!(block.contains("singular value decomposition factors"));
    assert_eq!(r.tokens, r.passages.iter().map(|p| p.tokens).sum::<usize>());

    // Transcript passages cite the media file at their start.
    let (block, r) = retrieve_for_chat(&llm, &ws, &cache, &req, "Bellman equation", 10_000).await.unwrap();
    let p = &r.passages[0];
    assert_eq!((p.kind, p.path.as_str(), p.anchor.as_deref()), (super::chunk::ChunkKind::Transcript, "LA/week6/lecture.mp4", Some("t=0")));
    assert!(p.label.starts_with("LA/week6/lecture.mp4 · 00:00–"), "{}", p.label);
    assert!(block.unwrap().contains("cite=\"adrianlm://open?path=LA/week6/lecture.mp4#t=0\""));

    // A full context window: nothing is searched.
    let (block, r) = retrieve_for_chat(&llm, &ws, &cache, &req, "What is the SVD?", 300).await.unwrap();
    assert!(block.is_none() && r.mode == "none" && r.passages.is_empty() && r.warning.is_some());

    // The budget caps the passages; a deleted file is dropped.
    let small = RetrievalRequest { budget: Some(200), ..req.clone() };
    let (_, r) = retrieve_for_chat(&llm, &ws, &cache, &small, "SVD matrices Bellman", 10_000).await.unwrap();
    assert!(r.tokens <= 200 && r.budget == 200);
    fs::remove_file(c.join("week3/decompositions.md")).unwrap();
    let (block, r) = retrieve_for_chat(&llm, &ws, &cache, &req, "What is the SVD?", 10_000).await.unwrap();
    assert!(r.passages.iter().all(|p| !p.path.ends_with("decompositions.md")));
    assert!(!block.unwrap().contains("singular value"));

    // A course without an index.
    write(&root.join("Other/.adrianlm/x"), "");
    write(&root.join("Other/a.md"), "# A\n");
    let other = RetrievalRequest { path: root.join("Other/a.md").display().to_string(), k: None, budget: None };
    let err = retrieve_for_chat(&llm, &ws, &cache, &other, "q", 10_000).await.unwrap_err();
    assert_eq!(err.code, "no_index");
}

/// R7: PDFs are indexed per page and cited with `#page=`.
#[tokio::test]
async fn pdfs_are_indexed_by_page_and_cited() {
    use super::commands::{retrieve_for_chat, RetrievalRequest, SearchCache};
    use crate::llm::{config, embed_settings, registry::Registry, secrets::MemoryStore, LlmState};
    use crate::pdf::test_pdf;
    use std::sync::Arc;

    let (_tmp, root, ws) = test_workspace();
    let c = root.join("Bayes");
    fs::create_dir_all(c.join(course::MARKER_DIR)).unwrap();
    write(&c.join("week1/notes.md"), "# Priors\n\nA prior encodes belief.\n");
    let long = "Hamiltonian Monte Carlo explores the posterior with gradients. ".repeat(40);
    fs::create_dir_all(c.join("books")).unwrap();
    fs::write(c.join("books/stan.pdf"), test_pdf(&["Stan Users Guide", "", "Chapter 2 Regression", &long, "Divergent transitions\nmean the sampler failed."])).unwrap();
    fs::write(c.join("books/scan.pdf"), test_pdf(&["", ""])).unwrap();
    fs::write(c.join("books/fake.pdf"), "not a pdf").unwrap();
    let c = fs::canonicalize(&c).unwrap();

    let job = make_job(&ws, &c, target("m", Some(8)), false);
    let out = run(&job, &mut fake(8)).await;
    let idx = load(&c);
    assert_eq!(paths(&idx), ["books/stan.pdf", "week1/notes.md"]);
    let skipped: Vec<(&str, &str)> = out.skipped.iter().map(|s| (s.path.as_str(), s.reason.as_str())).collect();
    assert_eq!(skipped, [("books/fake.pdf", "not a valid PDF"), ("books/scan.pdf", "no text (a scanned or image-only PDF)")]);
    let stan = &idx.files["books/stan.pdf"];
    assert_eq!(stan.entry.kind, ChunkKind::Pdf);
    let pages: Vec<(u32, u32)> = stan.chunks.iter().map(|c| c.chunk.pages.unwrap()).collect();
    assert_eq!(pages.first(), Some(&(1, 3)));
    assert!(pages.iter().filter(|p| **p == (4, 4)).count() >= 2);
    assert_eq!(pages.last(), Some(&(5, 5)));

    // Unchanged on the next run (skipped files are not retried either).
    let mut emb = fake(8);
    let again = run(&job, &mut emb).await;
    assert!(emb.calls.is_empty());
    assert_eq!((again.files_unchanged, again.files_indexed), (2, 0));

    let app = root.join("../llm");
    fs::create_dir_all(&app).unwrap();
    let mut providers = config::default_providers();
    providers[0].base_url = "http://127.0.0.1:9".into();
    let llm = LlmState::new(
        Registry::new(app.clone(), providers, Arc::new(MemoryStore::default())),
        embed_settings::EmbeddingStore::new(app, embed_settings::EmbeddingSettings { provider_id: "ollama".into(), model: "m".into(), dimensions: None, batch_size: 4 }),
    );
    let req = RetrievalRequest { path: c.display().to_string(), k: None, budget: None };
    let (block, r) = retrieve_for_chat(&llm, &ws, &SearchCache::default(), &req, "divergent transitions sampler", 10_000).await.unwrap();
    let p = &r.passages[0];
    assert_eq!((p.kind, p.path.as_str(), p.anchor.as_deref()), (ChunkKind::Pdf, "Bayes/books/stan.pdf", Some("page=5")));
    assert_eq!(p.label, "Bayes/books/stan.pdf · p. 5");
    assert!(p.start.is_none());
    let block = block.unwrap();
    assert!(block.contains("kind=\"pdf\" name=\"Bayes/books/stan.pdf · p. 5\""), "{block}");
    assert!(block.contains("cite=\"adrianlm://open?path=Bayes/books/stan.pdf#page=5\""));
    assert!(block.contains("#page="));
}

/// R3 live check against local Ollama, in a temp workspace (never in a real
/// course): `LLM_TEST_EMBED_MODEL=qwen3-embedding:4b
/// [INDEX_TEST_TRANSCRIPT=<lecture>.transcription.json] cargo test --lib
/// live_ollama_index -- --ignored --nocapture`. Indexes, cancels part-way,
/// resumes, then re-indexes after editing one note.
#[tokio::test]
#[ignore]
async fn live_ollama_index() {
    use crate::llm::{build_client, ollama::OllamaNative};
    let model = std::env::var("LLM_TEST_EMBED_MODEL").expect("set LLM_TEST_EMBED_MODEL");
    let (_tmp, root, ws) = test_workspace();
    let c = root.join("Course");
    fs::create_dir_all(c.join(course::MARKER_DIR)).unwrap();
    for i in 0..10 {
        let mut note = format!("# Week {i}\n\n");
        for s in 0..6 {
            note.push_str(&format!(
                "## Topic {s}\n\nIn week {i} we discussed topic {s}: Bayesian priors, posteriors and the likelihood; \
                 conjugate families make the posterior easy to compute, and Markov chain Monte Carlo handles the rest.\n\n"
            ));
        }
        write(&c.join(format!("week{i}/notes.md")), &note);
    }
    if let Ok(t) = std::env::var("INDEX_TEST_TRANSCRIPT") {
        fs::copy(&t, c.join("lecture.transcription.json")).unwrap();
        write(&c.join("lecture.mp4"), "video");
    }
    let c = fs::canonicalize(c).unwrap();
    let provider = OllamaNative::new("http://127.0.0.1:11434", None);
    let embedder = || job::HttpEmbedder { client: build_client(), provider: &provider, model: model.clone(), dimensions: Some(1024) };
    let t = Target { provider_id: "ollama".into(), model: model.clone(), dimensions: Some(1024), batch_size: 16, cloud: false };

    // Cancel after ~64 chunks.
    let job = make_job(&ws, &c, t.clone(), false);
    let token = job.cancel.clone();
    let start = std::time::Instant::now();
    let mut on = |p: &Progress| {
        if p.chunks_embedded >= 64 {
            token.cancel();
        }
    };
    let first = job.run(&mut embedder(), &|| false, &mut on).await.unwrap();
    println!("first: {:.1}s {first:?}", start.elapsed().as_secs_f32());
    assert!(first.cancelled && first.chunks_embedded >= 64);

    let start = std::time::Instant::now();
    let job = make_job(&ws, &c, t.clone(), false);
    let resumed = job.run(&mut embedder(), &|| false, &mut |_| {}).await.unwrap();
    let secs = start.elapsed().as_secs_f32();
    println!("resume: {secs:.1}s, {:.1} chunks/s {resumed:?}", resumed.chunks_embedded as f32 / secs);
    assert!(resumed.complete);
    assert_eq!(first.chunks_embedded + resumed.chunks_embedded, resumed.chunks, "nothing embedded twice");
    let idx = load(&c);
    assert_eq!((idx.embedding.dimensions, idx.complete), (1024, true));

    write(&c.join("week3/notes.md"), &fs::read_to_string(c.join("week3/notes.md")).unwrap().replace("topic 2:", "topic two:"));
    let again = make_job(&ws, &c, t, false).run(&mut embedder(), &|| false, &mut |_| {}).await.unwrap();
    println!("after one edit: {again:?}");
    assert_eq!((again.files_indexed, again.chunks_embedded), (1, 1));
}

/// A temp workspace (or `LIVE_WORKDIR`, to reuse the index) with a copy of
/// the course's notes and transcripts (media files as empty placeholders),
/// plus its PDFs with `LIVE_PDFS=1`, indexed with local Ollama. For the live
/// R5/R6/R7 checks.
struct LiveCourse {
    _tmp: tempfile::TempDir,
    ws: WorkspaceState,
    app: PathBuf,
    course: PathBuf,
}

async fn live_course(src: &Path, embed_model: &str) -> LiveCourse {
    use crate::llm::{build_client, ollama::OllamaNative};
    let embed_model = embed_model.to_string();
    // Workspace: a temp dir, or LIVE_WORKDIR to reuse the index.
    let tmp = tempfile::TempDir::new().unwrap();
    let base = std::env::var("LIVE_WORKDIR").map(PathBuf::from).unwrap_or_else(|_| tmp.path().to_path_buf());
    let (root, app) = (base.join("root"), base.join("appdata"));
    fs::create_dir_all(&root).unwrap();
    fs::create_dir_all(&app).unwrap();
    let (root, app) = (fs::canonicalize(root).unwrap(), fs::canonicalize(app).unwrap());
    let ws = WorkspaceState::new(&app).unwrap();
    ws.set_root(&root).unwrap();

    // Copy notes and transcripts; media files become empty placeholders.
    let c = root.join(src.file_name().unwrap());
    let pdfs = std::env::var("LIVE_PDFS").is_ok_and(|v| v == "1");
    fn copy(from: &Path, to: &Path, counts: &mut (usize, usize, usize), pdfs: bool) {
        for e in fs::read_dir(from).unwrap().flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            let p = e.path();
            if name.starts_with('.') || name == "node_modules" {
                continue;
            }
            if p.is_dir() {
                copy(&p, &to.join(&name), counts, pdfs);
            } else if name.ends_with(".md") || name.ends_with(".transcription.json") {
                fs::create_dir_all(to).unwrap();
                let dest = to.join(&name);
                if !dest.exists() {
                    fs::copy(&p, &dest).unwrap();
                }
                if name.ends_with(".md") { counts.0 += 1 } else { counts.1 += 1 }
            } else if pdfs && name.to_lowercase().ends_with(".pdf") {
                fs::create_dir_all(to).unwrap();
                let dest = to.join(&name);
                if !dest.exists() {
                    fs::copy(&p, &dest).unwrap();
                }
                counts.2 += 1;
            } else if job::MEDIA_EXTS.iter().any(|x| name.to_lowercase().ends_with(&format!(".{x}"))) {
                fs::create_dir_all(to).unwrap();
                let dest = to.join(&name);
                if !dest.exists() {
                    fs::write(dest, "").unwrap();
                }
            }
        }
    }
    let mut counts = (0, 0, 0);
    copy(src, &c, &mut counts, pdfs);
    println!("copied {} notes, {} transcripts, {} PDFs", counts.0, counts.1, counts.2);
    let c = fs::canonicalize(&c).unwrap();

    // Index (resumes / skips unchanged files with LIVE_WORKDIR).
    let provider = OllamaNative::new("http://127.0.0.1:11434", None);
    let t = Target { provider_id: "ollama".into(), model: embed_model.clone(), dimensions: Some(1024), batch_size: 16, cloud: false };
    let started = std::time::Instant::now();
    let mut emb = job::HttpEmbedder { client: build_client(), provider: &provider, model: embed_model.clone(), dimensions: Some(1024) };
    let outcome = make_job(&ws, &c, t, false).run(&mut emb, &|| false, &mut |_| {}).await.unwrap();
    println!("index: {:.0}s {outcome:?}", started.elapsed().as_secs_f32());
    assert!(outcome.complete);
    LiveCourse { _tmp: tmp, ws, app, course: c }
}

/// R5 live check of the phase exit criterion on the local stack:
/// `LIVE_COURSE=<course folder> LIVE_QUESTION=<question> LIVE_EXPECT=<part of
/// the expected lecture's path> LLM_TEST_EMBED_MODEL=qwen3-embedding:4b
/// LLM_TEST_CHAT_MODEL=gemma4:e4b cargo test --lib live_course_answer --
/// --ignored --nocapture`. Copies the course's notes and transcripts (media
/// files as empty placeholders) into a temp workspace (`LIVE_WORKDIR` keeps
/// it between runs), indexes it, then asks the question the way `llm_chat`
/// does with "Search course" on and checks the answer cites the lecture with
/// a `#t=` link that resolves. R7: with `LIVE_PDFS=1` and a PDF as
/// `LIVE_EXPECT`, a `#page=` link to it counts; `LIVE_EXPECT_TEXT` must then
/// be on the cited page (as pdf.js numbers pages: from 1, in file order).
#[tokio::test]
#[ignore]
async fn live_course_answer() {
    use super::commands::{retrieve_for_chat, RetrievalRequest, SearchCache};
    use crate::llm::{config, context, embed_settings, registry::Registry, secrets::MemoryStore};
    use crate::llm::{stream_chat, Channel, ChatMessage, ChatRequest, LlmState, Role};
    use std::sync::Arc;

    let env = |k: &str| std::env::var(k).unwrap_or_else(|_| panic!("set {k}"));
    let (src, question, expect) = (PathBuf::from(env("LIVE_COURSE")), env("LIVE_QUESTION"), env("LIVE_EXPECT"));
    let (embed_model, chat_model) = (env("LLM_TEST_EMBED_MODEL"), env("LLM_TEST_CHAT_MODEL"));

    let LiveCourse { _tmp, ws, app, course: c } = live_course(&src, &embed_model).await;

    // The chat request, as llm_chat builds it.
    let mut providers = config::default_providers();
    providers[0].default_model = Some(chat_model.clone());
    let llm = LlmState::new(
        Registry::new(app.clone(), providers, Arc::new(MemoryStore::default())),
        embed_settings::EmbeddingStore::new(app.clone(), embed_settings::EmbeddingSettings { provider_id: "ollama".into(), model: embed_model, dimensions: Some(1024), batch_size: 16 }),
    );
    let messages = vec![ChatMessage { role: Role::User, content: question.clone() }];
    let (_, report) = context::build(&ws, &[], &messages, context::DEFAULT_CONTEXT_WINDOW);
    let room = context::room_for_passages(&report);
    let req = RetrievalRequest { path: c.display().to_string(), k: None, budget: None };
    let started = std::time::Instant::now();
    let (block, r) = retrieve_for_chat(&llm, &ws, &SearchCache::default(), &req, &question, room).await.unwrap();
    println!("search: {:.2}s, mode {}, {} tokens of {} budget, {} chunks searched", started.elapsed().as_secs_f32(), r.mode, r.tokens, r.budget, r.chunks_searched);
    for (i, p) in r.passages.iter().enumerate() {
        println!("  {}. {:.3?} {}", i + 1, p.similarity, p.label);
    }
    let top3 = r.passages.iter().take(3).any(|p| p.path.contains(&expect));
    assert_eq!(r.mode, "hybrid");

    let mut all = vec![ChatMessage { role: Role::System, content: block.unwrap() }];
    all.extend(messages);
    let (_, chat) = llm.provider("ollama").await.unwrap();
    let mut answer = String::new();
    let started = std::time::Instant::now();
    stream_chat(&llm.client, chat.as_ref(), &ChatRequest { model: chat_model, messages: all, ..Default::default() }, &CancellationToken::new(), |ch, d| {
        if matches!(ch, Channel::Content) {
            answer.push_str(d);
        }
    })
    .await
    .unwrap();
    println!("answer ({:.0}s):\n{answer}\n", started.elapsed().as_secs_f32());

    // Links: each must resolve; one must be a moment in the expected lecture.
    // Markdown links count as written; bare or bracketed URLs as the app
    // links them (`linkBareRefs`).
    // Each URL: (url, Markdown link, clickable in the app). The app links
    // `[url]`, `[label (url)]` and bare URLs (`linkBareRefs`), not `(url)`.
    let mut links: Vec<(&str, bool, bool)> = Vec::new();
    for (i, _) in answer.match_indices("adrianlm://open?path=") {
        let l = answer[i..].split([')', ' ', '>', '"', ']', '\n']).next().unwrap().trim_end_matches(['.', ',', ';', ':']);
        let (before, after) = (&answer[..i], &answer[i + l.len()..]);
        let markdown = before.ends_with("](");
        let line = before.rsplit('\n').next().unwrap_or("");
        let clickable = markdown
            || before.ends_with('[')
            || (before.ends_with('(') && after.starts_with(")]") && line.contains('['))
            || !before.ends_with(|c: char| c == '(' || c == '<' || c == '[' || c.is_alphanumeric());
        links.push((l, markdown, clickable));
    }
    let proper = links.iter().filter(|l| l.1).count();
    let clickable = links.iter().filter(|l| l.2).count();
    println!("links: {} Markdown, {} more linked by the app, {} not clickable", proper, clickable - proper, links.len() - clickable);
    let mut cited = false;
    for (l, _, clickable) in &links {
        if !clickable {
            println!("  link {l} -> NOT CLICKABLE");
            continue;
        }
        let (path, frag) = l["adrianlm://open?path=".len()..].split_once('#').unwrap_or((&l["adrianlm://open?path=".len()..], ""));
        let path = urlencoding_decode(path);
        let ok = crate::llm::context::check_ref(&ws, &path).is_ok();
        println!("  link {l} -> {}", if ok { "ok" } else { "DOES NOT RESOLVE" });
        cited |= ok && path.contains(&expect) && frag.starts_with("t=");
        if let (true, Some(page), Ok(want)) = (ok && path.contains(&expect), frag.strip_prefix("page="), std::env::var("LIVE_EXPECT_TEXT")) {
            let abs = crate::llm::context::check_ref(&ws, &path).unwrap();
            let pages = crate::pdf::extract_pages(&fs::read(abs).unwrap()).unwrap();
            let n: usize = page.parse().unwrap();
            let text = pages.get(n - 1).map(|t| t.to_lowercase()).unwrap_or_default();
            let found = text.contains(&want.to_lowercase());
            println!("    page {n} of {}: {}", pages.len(), if found { format!("contains \"{want}\"") } else { format!("does NOT contain \"{want}\"") });
            cited |= found;
        }
    }
    // Bare [mm:ss] the app links (linkPassageTimes): inside exactly one lecture's passage.
    let mut linked_by_app = 0;
    let mut rest = answer.as_str();
    while let Some(i) = rest.find('[') {
        rest = &rest[i + 1..];
        let Some(j) = rest.find(']') else { break };
        let (ts, after) = (&rest[..j], &rest[j + 1..]);
        let parts: Vec<u64> = ts.split(':').filter_map(|x| x.parse().ok()).collect();
        if after.starts_with('(') || !(2..=3).contains(&parts.len()) || parts.len() != ts.split(':').count() {
            continue;
        }
        let t = parts.iter().fold(0, |acc, x| acc * 60 + x) as f64;
        let media: std::collections::BTreeSet<&str> = r
            .passages
            .iter()
            .filter(|p| p.start.is_some_and(|s| t >= s - 5.0) && p.end.is_some_and(|e| t <= e + 5.0))
            .map(|p| p.path.as_str())
            .collect();
        if media.len() == 1 && media.first().unwrap().contains(&expect) && crate::llm::context::check_ref(&ws, media.first().unwrap()).is_ok() {
            linked_by_app += 1;
        }
    }
    println!("cited with a working link (#t=, or #page= with the expected text): {cited}; bare timestamps the app links: {linked_by_app}");
    assert!(top3, "expected lecture not in the top 3 passages");
    assert!(cited || linked_by_app > 0, "the answer does not cite the expected lecture with a working #t= link");
}

/// Percent-decoding for the live test's link check.
fn urlencoding_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let Ok(v) = u8::from_str_radix(&s[i + 1..i + 3], 16) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// R6 evaluation: `EVAL_FILE=../eval/retrieval/<course>.json LIVE_COURSE=<course
/// folder> LIVE_WORKDIR=<dir> LLM_TEST_EMBED_MODEL=qwen3-embedding:4b cargo
/// test --lib live_eval -- --ignored --nocapture`. Ranks each question's
/// expected source in the passages search returns (k = 8, default budget)
/// for hybrid / hybrid without the query instruction / vectors only /
/// keywords only, and follow-ups with the last message alone or joined to
/// the previous question. Prints hit@1/3/8 and MRR; `EVAL_OUT` writes JSON.
#[tokio::test]
#[ignore]
async fn live_eval() {
    use super::search::{query_text, search, Hit, Loaded, Options};
    use crate::llm::{build_client, embed::embed, ollama::OllamaNative};
    use serde_json::Value;

    let env = |k: &str| std::env::var(k).unwrap_or_else(|_| panic!("set {k}"));
    let eval: Value = serde_json::from_str(&fs::read_to_string(env("EVAL_FILE")).unwrap()).unwrap();
    let model = env("LLM_TEST_EMBED_MODEL");
    let LiveCourse { _tmp, course, .. } = live_course(Path::new(&env("LIVE_COURSE")), &model).await;
    let l = Loaded::new(store::load(&course.join(course::MARKER_DIR)).unwrap().unwrap());
    println!("{} chunks", l.len());

    let client = build_client();
    let p = OllamaNative::new("http://127.0.0.1:11434", None);
    let embed_all = async |texts: Vec<String>| -> Vec<Vec<f32>> {
        embed(&client, &p, &model, &texts, Some(1024), 16, &CancellationToken::new(), |_, _| {}).await.unwrap().vectors
    };

    // Is passage `h` one of the expected sources?
    let hit = |h: &Hit, expect: &Value| -> bool {
        let (path, c) = &l.chunks[h.idx];
        expect.as_array().unwrap().iter().any(|e| {
            if e["path"].as_str() != Some(path.as_str()) {
                return false;
            }
            if let Some(slug) = e["slug"].as_str() {
                return c.chunk.anchor().as_deref() == Some(slug);
            }
            match (e["from"].as_f64(), e["to"].as_f64(), c.chunk.start, c.chunk.end) {
                (Some(a), Some(b), Some(s), Some(t)) => s < b && t > a,
                (None, None, ..) => true,
                _ => false,
            }
        })
    };
    let rank = |hits: &[Hit], expect: &Value| hits.iter().position(|h| hit(h, expect)).map(|i| i + 1);

    #[derive(Default, Clone)]
    struct Score { n: usize, at1: usize, at3: usize, at8: usize, rr: f64 }
    impl Score {
        fn add(&mut self, r: Option<usize>) {
            self.n += 1;
            if let Some(r) = r {
                self.at1 += (r <= 1) as usize;
                self.at3 += (r <= 3) as usize;
                self.at8 += (r <= 8) as usize;
                self.rr += 1.0 / r as f64;
            }
        }
        fn line(&self, name: &str) -> String {
            let pct = |x: usize| 100.0 * x as f64 / self.n.max(1) as f64;
            format!("{name:<22} hit@1 {:>5.1}%  hit@3 {:>5.1}%  hit@8 {:>5.1}%  MRR {:.3}  (n={})", pct(self.at1), pct(self.at3), pct(self.at8), self.rr / self.n.max(1) as f64, self.n)
        }
    }
    let opts = Options::default();
    let mut out = serde_json::Map::new();

    // Questions.
    let qs = eval["questions"].as_array().unwrap();
    let texts: Vec<&str> = qs.iter().map(|q| q["q"].as_str().unwrap()).collect();
    let with = embed_all(texts.iter().map(|q| query_text(&model, q)).collect()).await;
    let plain = embed_all(texts.iter().map(|q| q.to_string()).collect()).await;
    let names = ["hybrid", "hybrid-no-instruction", "vectors", "keywords"];
    let mut scores = vec![Score::default(); names.len()];
    let mut by_style: std::collections::BTreeMap<String, Score> = Default::default();
    println!("\n{:<4} {:>6} {:>6} {:>6} {:>6}  question", "id", "hyb", "noins", "vec", "kw");
    for (i, q) in qs.iter().enumerate() {
        let runs = [
            search(&l, texts[i], Some(&with[i]), &opts, &mut |_| true),
            search(&l, texts[i], Some(&plain[i]), &opts, &mut |_| true),
            search(&l, "", Some(&with[i]), &opts, &mut |_| true),
            search(&l, texts[i], None, &opts, &mut |_| true),
        ];
        let ranks: Vec<Option<usize>> = runs.iter().map(|h| rank(h, &q["expect"])).collect();
        for (s, r) in scores.iter_mut().zip(&ranks) {
            s.add(*r);
        }
        by_style.entry(q["style"].as_str().unwrap_or("?").to_string()).or_default().add(ranks[0]);
        let f = |r: Option<usize>| r.map(|r| r.to_string()).unwrap_or("-".into());
        println!("{:<4} {:>6} {:>6} {:>6} {:>6}  {}", q["id"].as_str().unwrap(), f(ranks[0]), f(ranks[1]), f(ranks[2]), f(ranks[3]), texts[i]);
        if ranks[0].is_none_or(|r| r > 3) {
            for h in runs[0].iter().take(4) {
                let (path, c) = &l.chunks[h.idx];
                println!("        got {path} {:?} {:?}", c.chunk.anchor(), h.similarity);
            }
        }
        out.insert(q["id"].as_str().unwrap().into(), serde_json::json!(ranks));
    }
    println!();
    for (s, n) in scores.iter().zip(names) {
        println!("{}", s.line(n));
    }
    for (style, s) in &by_style {
        println!("{}", s.line(&format!("hybrid / {style}")));
    }

    // Follow-ups.
    let fs_ = eval["followUps"].as_array().cloned().unwrap_or_default();
    if !fs_.is_empty() {
        let last: Vec<String> = fs_.iter().map(|f| f["q"].as_str().unwrap().to_string()).collect();
        let joined: Vec<String> = fs_.iter().map(|f| format!("{}\n{}", f["previous"].as_str().unwrap(), f["q"].as_str().unwrap())).collect();
        let vl = embed_all(last.iter().map(|q| query_text(&model, q)).collect()).await;
        let vj = embed_all(joined.iter().map(|q| query_text(&model, q)).collect()).await;
        let (mut sl, mut sj) = (Score::default(), Score::default());
        println!();
        for (i, f) in fs_.iter().enumerate() {
            let rl = rank(&search(&l, &last[i], Some(&vl[i]), &opts, &mut |_| true), &f["expect"]);
            let rj = rank(&search(&l, &joined[i], Some(&vj[i]), &opts, &mut |_| true), &f["expect"]);
            sl.add(rl);
            sj.add(rj);
            println!("{:<4} last {:?} joined {:?}  {}", f["id"].as_str().unwrap(), rl, rj, last[i]);
            out.insert(f["id"].as_str().unwrap().into(), serde_json::json!([rl, rj]));
        }
        println!("{}", sl.line("follow-up / last"));
        println!("{}", sj.line("follow-up / joined"));
    }
    // EVAL_SWEEP=1: hybrid scores over fusion settings (questions + follow-ups).
    if std::env::var("EVAL_SWEEP").is_ok() {
        let fl: Vec<(String, Vec<f32>, Value)> = {
            let qs: Vec<String> = fs_.iter().map(|f| f["q"].as_str().unwrap().to_string()).collect();
            let v = embed_all(qs.iter().map(|q| query_text(&model, q)).collect()).await;
            qs.into_iter().zip(v).zip(fs_.iter()).map(|((q, v), f)| (q, v, f["expect"].clone())).collect()
        };
        let mut rows = Vec::new();
        for kw in [1.0, 0.7, 0.5, 0.3] {
            for rk in [60.0, 20.0, 10.0] {
                for cov in [0.34, 0.5, 0.67] {
                    for cw in [false, true] {
                        let o = Options { keyword_weight: kw, rrf_k: rk, min_coverage: cov, coverage_weighted: cw, ..Options::default() };
                        let (mut s, mut sf) = (Score::default(), Score::default());
                        for (i, q) in qs.iter().enumerate() {
                            s.add(rank(&search(&l, texts[i], Some(&with[i]), &o, &mut |_| true), &q["expect"]));
                        }
                        for (q, v, e) in &fl {
                            sf.add(rank(&search(&l, q, Some(v), &o, &mut |_| true), e));
                        }
                        rows.push((s.at8, s.at3, s.rr + sf.rr, format!("kw {kw:.1} rrf_k {rk:>2} cov {cov:.2} cov_w {cw:<5} | {} | follow-ups MRR {:.3}", s.line("hybrid"), sf.rr / sf.n.max(1) as f64)));
                    }
                }
            }
        }
        rows.sort_by(|a, b| (b.0, b.1).cmp(&(a.0, a.1)).then(b.2.total_cmp(&a.2)));
        println!();
        for r in rows.iter().take(15).chain(rows.iter().rev().take(3)) {
            println!("{}", r.3);
        }
    }
    if let Ok(path) = std::env::var("EVAL_OUT") {
        fs::write(path, serde_json::to_string_pretty(&out).unwrap()).unwrap();
    }
}
