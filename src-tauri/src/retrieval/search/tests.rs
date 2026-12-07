use serde_json::json;

use super::*;
use crate::retrieval::chunk::{chunk_note, chunk_transcript, Chunk};
use crate::retrieval::store::{content_hash, FileData, FileEntry};

// --- fixture course -----------------------------------------------------------

pub(crate) const NOTES: &[(&str, &str)] = &[
    (
        "week1/linear-regression.md",
        "# Linear regression\n\n## Least squares\n\nWe minimise the sum of squared residuals. The normal equations XᵀXβ = Xᵀy give the closed-form estimate.\n\n## Gradient descent\n\nInstead of solving the normal equations we can take steps against the gradient; the learning rate sets the step size.\n",
    ),
    (
        "week2/regularisation.md",
        "# Regularisation\n\n## Ridge\n\nRidge regression adds an L2 penalty on the coefficients. It shrinks them towards zero but never exactly to zero.\n\n## Lasso\n\nThe lasso uses an L1 penalty. Unlike ridge it can set coefficients exactly to zero, so it also performs feature selection.\n\n## Bias–variance trade-off\n\nA stronger penalty lowers variance and raises bias; the best strength is chosen on held-out data.\n",
    ),
    (
        "week3/decompositions.md",
        "# Matrix decompositions\n\n## SVD\n\nEvery matrix factorises as UΣVᵀ. The singular values on the diagonal of Σ are sorted, and truncating them gives the best low-rank approximation.\n\n## PCA\n\nPrincipal components are the eigenvectors of the covariance matrix; they point in the directions of greatest variance.\n",
    ),
    (
        "week4/clasificación.md",
        "# Clasificación\n\n## Regresión logística\n\nLa función sigmoide convierte una puntuación lineal en una probabilidad entre cero y uno.\n\n## Árboles de decisión\n\nCada división elige la variable que más reduce la impureza de Gini o la entropía de los nodos hijos.\n",
    ),
    (
        "week5/reinforcement.md",
        "# Reinforcement learning\n\n## Bellman equation\n\nThe value of a state equals the expected reward plus the discounted value of the next state; the discount factor γ weights the future.\n\n## Q-learning\n\nQ-learning updates action values from observed transitions without a model of the environment.\n",
    ),
    (
        "admin.md",
        "# Course logistics\n\nThe final exam takes place on 14 January at 9:00 in the main hall. Office hours are on Tuesdays.\n",
    ),
];

pub(crate) fn transcript() -> serde_json::Value {
    let lines = [
        "Today we talk about how to evaluate a model honestly.",
        "If you test on the training data you will fool yourself.",
        "In k-fold cross-validation we split the data into k folds.",
        "Each fold is held out once while we train on the others.",
        "Then we average the k scores to estimate the test error.",
        "Next week: neural networks and backpropagation.",
    ];
    let segments: Vec<_> = lines
        .iter()
        .enumerate()
        .map(|(i, t)| json!({ "start": 600.0 + i as f64 * 70.0, "end": 660.0 + i as f64 * 70.0, "text": t, "speaker": "SPEAKER_00" }))
        .collect();
    json!({ "segments": segments })
}

pub(crate) const TRANSCRIPT_PATH: &str = "week6/evaluation.mp4";

/// (question, accepted course-relative `path#anchor`s). Keyword-reachable.
pub(crate) const QUESTIONS: &[(&str, &[&str])] = &[
    ("How does the lasso differ from ridge regression?", &["week2/regularisation.md#lasso", "week2/regularisation.md#ridge"]),
    ("What is the Bellman equation?", &["week5/reinforcement.md#bellman-equation"]),
    ("¿Qué mide la impureza de Gini?", &["week4/clasificación.md#árboles-de-decisión"]),
    ("When is the exam?", &["admin.md#course-logistics"]),
    ("Explain k-fold cross validation", &["week6/evaluation.mp4#t=600", "week6/evaluation.mp4#t=670", "week6/evaluation.mp4#t=740"]),
    ("SVD", &["week3/decompositions.md#svd"]),
];

/// Paraphrases with few or no shared words: these need the vectors (live test).
pub(crate) const PARAPHRASES: &[(&str, &[&str])] = &[
    ("Which penalty can switch off variables completely?", &["week2/regularisation.md#lasso"]),
    ("¿Cómo se descompone una matriz en valores singulares?", &["week3/decompositions.md#svd"]),
    ("How do I estimate test performance without a separate test set?", &["week6/evaluation.mp4#t=600", "week6/evaluation.mp4#t=670", "week6/evaluation.mp4#t=740"]),
    ("What turns a linear score into a probability?", &["week4/clasificación.md#regresión-logística"]),
    ("directions of maximum spread in the data", &["week3/decompositions.md#pca"]),
];

fn file_name(p: &str) -> &str {
    p.rsplit('/').next().unwrap()
}

/// The fixture as an index, with vectors from `vec_of(embed_text)`.
pub(crate) fn fixture_index(dims: usize, vec_of: &mut dyn FnMut(&str) -> Vec<f32>) -> Index {
    let mut index = Index::new(EmbeddingId { provider_id: "ollama".into(), model: "m".into(), dimensions: dims }, false);
    let mut add = |path: &str, kind: ChunkKind, chunks: Vec<Chunk>| {
        let mut vectors = Vec::new();
        let indexed: Vec<IndexedChunk> = chunks
            .into_iter()
            .map(|c| {
                let t = c.embed_text(file_name(path));
                vectors.extend(vec_of(&t));
                IndexedChunk { hash: content_hash(t.as_bytes()), chunk: c }
            })
            .collect();
        let entry = FileEntry { path: path.into(), kind, source: None, size: 0, mtime_ms: 0, hash: String::new(), chunks: indexed.len() };
        index.files.insert(path.into(), FileData { entry, chunks: indexed, vectors });
    };
    for (path, text) in NOTES {
        add(path, ChunkKind::Note, chunk_note(text));
    }
    add(TRANSCRIPT_PATH, ChunkKind::Transcript, chunk_transcript(&transcript()).unwrap());
    index.complete = true;
    index
}

pub(crate) fn label(l: &Loaded, h: &Hit) -> String {
    let (p, c) = &l.chunks[h.idx];
    format!("{p}#{}", c.chunk.anchor().unwrap_or_default())
}

pub(crate) fn rank_of(l: &Loaded, hits: &[Hit], accepted: &[&str]) -> Option<usize> {
    hits.iter().position(|h| accepted.contains(&label(l, h).as_str())).map(|p| p + 1)
}

fn zero_vectors(_: &str) -> Vec<f32> {
    vec![0.0; 4]
}

// --- tokens and BM25 ------------------------------------------------------------

#[test]
fn tokens_fold_accents_drop_stop_words_and_plurals() {
    assert_eq!(tokenize("¿Qué mide la impureza de Gini?"), ["mide", "impureza", "gini"]);
    assert_eq!(tokenize("Regularización y REGULARIZACION"), ["regularizacion", "regularizacion"]);
    assert_eq!(tokenize("The singular values of SVD (k=3, 2024)"), ["singular", "value", "svd", "3", "2024"]);
    assert_eq!(tokenize("class glass matrices eigenvalues"), ["class", "glass", "matrice", "eigenvalue"]);
    assert_eq!(tokenize("Fi\u{301}sica straße Ñandú"), ["fisica", "strasse", "nandu"]);
    assert!(tokenize("the of and y de la").is_empty());
}

#[test]
fn bm25_prefers_rare_terms_and_short_documents() {
    let bm = Bm25::new([
        tokenize("ridge penalty penalty shrinks coefficients"),
        tokenize("lasso penalty sets coefficients to zero"),
        tokenize("the exam is in January"),
        tokenize("lasso lasso lasso and a very long passage about many other unrelated things in statistics and data"),
    ]);
    let r = bm.rank(&tokenize("lasso zero"));
    assert_eq!(r[0].0, 1, "both rare terms");
    assert!(r.iter().all(|(i, _)| *i != 2));
    assert!(bm.rank(&tokenize("nothing matches")).is_empty());
    assert!(Bm25::new(Vec::<Vec<String>>::new()).rank(&tokenize("x")).is_empty());

    // Coverage: share of the query's word weight found in a document;
    // words the collection never uses count at full weight.
    let q = tokenize("lasso zero");
    assert!((bm.coverage(&q, 1) - 1.0).abs() < 1e-9);
    assert!(bm.coverage(&q, 3) > 0.0 && bm.coverage(&q, 3) < 1.0);
    assert_eq!(bm.coverage(&q, 2), 0.0);
    assert!(bm.coverage(&tokenize("lasso probability"), 1) < 0.5);
}

// --- search ---------------------------------------------------------------------

#[test]
fn keyword_search_finds_known_questions_in_the_top_3() {
    let l = Loaded::new(fixture_index(4, &mut zero_vectors));
    for (q, accepted) in QUESTIONS {
        let hits = search(&l, q, None, &Options::default(), &mut |_| true);
        let rank = rank_of(&l, &hits, accepted);
        assert!(rank.is_some_and(|r| r <= 3), "{q:?}: got {:?}", hits.iter().map(|h| label(&l, h)).collect::<Vec<_>>());
        assert!(hits.iter().all(|h| h.vector_rank.is_none() && h.keyword_rank.is_some()));
    }
}

/// Vectors alone carry a paraphrase; fusion puts a chunk found by both first.
#[test]
fn fusion_combines_vector_and_keyword_rankings() {
    // One axis per file.
    let files: Vec<&str> = NOTES.iter().map(|(p, _)| *p).chain([TRANSCRIPT_PATH]).collect();
    let dims = files.len();
    let mut vec_of = |t: &str| {
        let mut v = vec![0.01; dims];
        let k = files.iter().position(|p| t.starts_with(file_name(p))).unwrap();
        v[k] = 1.0;
        let n = v.iter().map(|x| x * x).sum::<f32>().sqrt();
        v.into_iter().map(|x| x / n).collect::<Vec<_>>()
    };
    let l = Loaded::new(fixture_index(dims, &mut vec_of));
    let mut q = vec![0.0; dims];
    q[files.iter().position(|p| *p == "week3/decompositions.md").unwrap()] = 1.0;

    // No shared words: only the vectors find the file.
    let hits = search(&l, "descomponer matriz", Some(&q), &Options::default(), &mut |_| true);
    assert!(label(&l, &hits[0]).starts_with("week3/decompositions.md"), "{}", label(&l, &hits[0]));
    assert!(hits[0].keyword_rank.is_none() && hits[0].vector_rank == Some(1) && hits[0].similarity.unwrap() > 0.9);

    // Both rankings agree on PCA: it wins over SVD (vectors only) and over
    // other files mentioning variance (keywords only).
    let hits = search(&l, "principal components variance", Some(&q), &Options::default(), &mut |_| true);
    assert_eq!(label(&l, &hits[0]), "week3/decompositions.md#pca");
    assert!(hits[0].vector_rank.is_some() && hits[0].keyword_rank.is_some());
    assert!(hits.windows(2).all(|w| w[0].score >= w[1].score));

    // A keyword match on one word of the question ("linear") does not
    // outvote the vector match; keywords alone still find it.
    let mut q = vec![0.0; dims];
    q[files.iter().position(|p| *p == "week4/clasificación.md").unwrap()] = 1.0;
    let query = "What turns a linear score into a probability?";
    let hits = search(&l, query, Some(&q), &Options::default(), &mut |_| true);
    assert!(label(&l, &hits[0]).starts_with("week4/clasificación.md"), "{}", label(&l, &hits[0]));
    assert!(hits.iter().all(|h| h.keyword_rank.is_none()));
    let keywords = search(&l, query, None, &Options::default(), &mut |_| true);
    assert!(label(&l, &keywords[0]).starts_with("week1/linear-regression.md"));
}

#[test]
fn budget_k_duplicates_and_unavailable_files() {
    let l = Loaded::new(fixture_index(4, &mut zero_vectors));
    let all = search(&l, "penalty coefficients zero variance matrix", None, &Options { k: 32, budget: 100_000, ..Default::default() }, &mut |_| true);
    assert!(all.len() >= 4);

    let two = search(&l, "penalty coefficients zero variance matrix", None, &Options { k: 2, budget: 100_000, ..Default::default() }, &mut |_| true);
    assert_eq!(two, all[..2]);

    // Budget: the total stays within it.
    let budget = l.chunks[all[0].idx].1.chunk.tokens + 5;
    let small = search(&l, "penalty coefficients zero variance matrix", None, &Options { k: 32, budget, ..Default::default() }, &mut |_| true);
    assert!(small.iter().map(|h| l.chunks[h.idx].1.chunk.tokens).sum::<usize>() <= budget);
    assert!(!small.is_empty());

    // A file that may no longer be shown is dropped; the next passage takes its place.
    let first_path = l.chunks[all[0].idx].0.clone();
    let mut asked = Vec::new();
    let filtered = search(&l, "penalty coefficients zero variance matrix", None, &Options { k: 32, budget: 100_000, ..Default::default() }, &mut |p| {
        asked.push(p.to_string());
        p != first_path
    });
    assert!(filtered.iter().all(|h| l.chunks[h.idx].0 != first_path));
    assert!(asked.contains(&first_path));
}

#[test]
fn near_duplicates_are_dropped() {
    // The same note twice under two names, and overlapping transcript windows.
    let text = "# Lasso\n\nThe lasso uses an L1 penalty and sets coefficients exactly to zero.\n";
    let mut index = Index::new(EmbeddingId { provider_id: "p".into(), model: "m".into(), dimensions: 0 }, false);
    for path in ["a/lasso.md", "b/lasso copy.md"] {
        let chunks: Vec<IndexedChunk> = chunk_note(text).into_iter().map(|c| IndexedChunk { hash: String::new(), chunk: c }).collect();
        let entry = FileEntry { path: path.into(), kind: ChunkKind::Note, source: None, size: 0, mtime_ms: 0, hash: String::new(), chunks: chunks.len() };
        index.files.insert(path.into(), FileData { entry, chunks, vectors: Vec::new() });
    }
    let mut t1 = chunk_transcript(&json!({"segments": [{"start": 0.0, "end": 100.0, "text": "Lasso penalty explained."}]})).unwrap();
    let mut t2 = t1.clone();
    t2[0].text = "Lasso penalty explained again with zero coefficients.".into();
    t2[0].start = Some(10.0);
    t1.extend(t2);
    let chunks: Vec<IndexedChunk> = t1.into_iter().map(|c| IndexedChunk { hash: String::new(), chunk: c }).collect();
    let entry = FileEntry { path: "talk.mp4".into(), kind: ChunkKind::Transcript, source: None, size: 0, mtime_ms: 0, hash: String::new(), chunks: 2 };
    index.files.insert("talk.mp4".into(), FileData { entry, chunks, vectors: Vec::new() });

    let l = Loaded::new(index);
    let hits = search(&l, "lasso penalty zero", None, &Options::default(), &mut |_| true);
    let labels: Vec<String> = hits.iter().map(|h| label(&l, h)).collect();
    assert_eq!(labels.iter().filter(|x| x.ends_with(".md#lasso")).count(), 1, "{labels:?}");
    assert_eq!(labels.iter().filter(|x| x.starts_with("talk.mp4")).count(), 1, "{labels:?}");
}

#[test]
fn wrong_sized_query_vector_falls_back_to_keywords() {
    let l = Loaded::new(fixture_index(4, &mut zero_vectors));
    let hits = search(&l, "Bellman", Some(&[1.0, 0.0]), &Options::default(), &mut |_| true);
    assert_eq!(label(&l, &hits[0]), "week5/reinforcement.md#bellman-equation");
    assert!(hits.iter().all(|h| h.vector_rank.is_none()));
}

#[test]
fn query_instruction_only_for_qwen3() {
    assert!(query_text("qwen3-embedding:4b", "q").starts_with("Instruct: ") && query_text("Qwen3-Embedding-0.6B", "q").ends_with("Query: q"));
    assert_eq!(query_text("nomic-embed-text", "q"), "q");
}

// --- live --------------------------------------------------------------------------

/// R4 live check: `LLM_TEST_EMBED_MODEL=qwen3-embedding:4b cargo test --lib
/// live_ollama_search -- --ignored --nocapture`. Embeds the fixture course with
/// local Ollama and checks every question and paraphrase lands in the top 3
/// of the hybrid search (and reports keyword-only and no-instruction ranks).
#[tokio::test]
#[ignore]
async fn live_ollama_search() {
    use crate::llm::{build_client, embed::embed, ollama::OllamaNative};
    use tokio_util::sync::CancellationToken;
    let model = std::env::var("LLM_TEST_EMBED_MODEL").expect("set LLM_TEST_EMBED_MODEL");
    let client = build_client();
    let p = OllamaNative::new("http://127.0.0.1:11434", None);
    let run = |texts: Vec<String>| {
        let (client, p, model) = (&client, &p, &model);
        async move { embed(client, p, model, &texts, Some(1024), 16, &CancellationToken::new(), |_, _| {}).await.unwrap().vectors }
    };

    // Embed every chunk (same texts the index job sends).
    let mut texts = Vec::new();
    fixture_index(4, &mut |t| {
        texts.push(t.to_string());
        vec![0.0; 4]
    });
    let vectors = run(texts.clone()).await;
    let mut it = vectors.into_iter();
    let l = Loaded::new(fixture_index(1024, &mut |_| it.next().unwrap()));
    println!("{} chunks", l.len());

    let mut failures = Vec::new();
    for (q, accepted) in QUESTIONS.iter().chain(PARAPHRASES) {
        let with = run(vec![query_text(&model, q)]).await.remove(0);
        let without = run(vec![q.to_string()]).await.remove(0);
        let hybrid = search(&l, q, Some(&with), &Options::default(), &mut |_| true);
        let plain = search(&l, q, Some(&without), &Options::default(), &mut |_| true);
        let keyword = search(&l, q, None, &Options::default(), &mut |_| true);
        let r = rank_of(&l, &hybrid, accepted);
        println!(
            "{:>5?} hybrid  {:>5?} no-instruction  {:>5?} keywords  sim {:.3}  {q}",
            r,
            rank_of(&l, &plain, accepted),
            rank_of(&l, &keyword, accepted),
            hybrid.first().and_then(|h| h.similarity).unwrap_or(0.0),
        );
        if r.is_none_or(|r| r > 3) {
            for h in hybrid.iter().take(6) {
                println!("    {} v{:?} k{:?} sim {:?}", label(&l, h), h.vector_rank, h.keyword_rank, h.similarity);
            }
            failures.push(q);
        }
    }
    assert!(failures.is_empty(), "not in the top 3: {failures:?}");
}
