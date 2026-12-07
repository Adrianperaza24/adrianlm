//! Course search (R4, scope §4.3): hybrid retrieval over one course index.
//!
//! 1. **Vectors:** the question's embedding against every chunk (brute
//!    force; vectors are normalised, so cosine = dot product).
//! 2. **Keywords:** BM25 over each chunk's heading path, file name and text,
//!    built in memory from `chunks.jsonl` (scope §4.2 allows that instead of
//!    a stored `bm25.json`). Tokens are lowercased, accents folded (Spanish
//!    transcripts), English/Spanish stop words dropped, a plural `s` removed.
//! 3. **Fusion:** reciprocal rank fusion of the two rankings (k = 60).
//! 4. **Selection:** best first, skipping near-duplicates (same file and
//!    mostly the same lines/time, or nearly the same words) and passages
//!    that no longer pass the attach guard, up to `k` passages within a
//!    token budget.

use std::collections::{HashMap, HashSet};

use super::chunk::ChunkKind;
use super::store::{EmbeddingId, Index, IndexedChunk};

pub const DEFAULT_K: usize = 8;
pub const MAX_K: usize = 32;
/// Tokens of passages per answer (scope: about 3–4k).
pub const DEFAULT_BUDGET: usize = 3500;
pub const MAX_QUERY_CHARS: usize = 2000;
/// Reciprocal-rank-fusion constant. 10 (not the usual 60) so a passage near
/// the top of one ranking is not outvoted by many passages that are merely
/// present in both (R6: hit@3 95 % → 100 % on the evaluation set).
const RRF_K: f64 = 10.0;
/// Candidates taken from each ranking before fusion.
const CANDIDATES: usize = 100;
const BM25_K1: f64 = 1.2;
const BM25_B: f64 = 0.75;
/// With a vector ranking present, a keyword match joins the fusion only if
/// it covers at least this share of the question's word weight (IDF; words
/// absent from the course count at full weight). One shared common word
/// ("linear") must not outvote a confident vector match.
const MIN_COVERAGE: f64 = 0.5;
/// Two passages of one file sharing at least this share of the shorter
/// one's lines or seconds are duplicates.
const SAME_RANGE: f64 = 0.5;
/// Word-set overlap (Jaccard) above which two passages are duplicates.
const SAME_WORDS: f64 = 0.8;

// ---------------------------------------------------------------------------
// Tokens
// ---------------------------------------------------------------------------

const STOP_WORDS: &[&str] = &[
    // English
    "a", "about", "an", "and", "are", "as", "at", "be", "been", "but", "by", "can", "could", "did", "do", "does", "for", "from",
    "had", "has", "have", "he", "how", "i", "if", "in", "into", "is", "it", "its", "of", "on", "or", "our", "she", "should",
    "so", "than", "that", "the", "their", "them", "then", "there", "these", "they", "this", "those", "to", "was", "we", "were",
    "what", "when", "where", "which", "who", "why", "will", "with", "would", "you", "your",
    // Spanish (accents folded)
    "al", "como", "con", "cual", "cuando", "de", "del", "donde", "el", "ella", "en", "entre", "era", "es", "esa", "ese", "eso",
    "esta", "este", "esto", "fue", "ha", "hay", "la", "las", "le", "les", "lo", "los", "mas", "muy", "no", "o", "para", "pero",
    "por", "que", "quien", "se", "si", "sin", "sobre", "son", "su", "sus", "tambien", "un", "una", "unas", "unos", "y", "ya",
];

/// Lowercase letter without its accent (`é` → `e`, `ñ` → `n`, `ß` → `ss`);
/// combining marks vanish.
fn fold(c: char, out: &mut String) {
    for l in c.to_lowercase() {
        let base = match l {
            'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' | 'ā' | 'ă' | 'ą' => 'a',
            'ç' | 'ć' | 'č' => 'c',
            'ď' => 'd',
            'è' | 'é' | 'ê' | 'ë' | 'ē' | 'ė' | 'ę' | 'ě' => 'e',
            'ì' | 'í' | 'î' | 'ï' | 'ī' | 'į' => 'i',
            'ł' => 'l',
            'ñ' | 'ń' | 'ň' => 'n',
            'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ø' | 'ō' | 'ő' => 'o',
            'ř' => 'r',
            'ś' | 'š' => 's',
            'ť' => 't',
            'ù' | 'ú' | 'û' | 'ü' | 'ū' | 'ů' | 'ű' => 'u',
            'ý' | 'ÿ' => 'y',
            'ź' | 'ż' | 'ž' => 'z',
            'ß' => {
                out.push_str("ss");
                continue;
            }
            '\u{300}'..='\u{36f}' => continue,
            other => other,
        };
        out.push(base);
    }
}

fn finish_word(word: &mut String, out: &mut Vec<String>) {
    if word.is_empty() {
        return;
    }
    let mut w = std::mem::take(word);
    let numeric = w.chars().all(|c| c.is_ascii_digit());
    if !numeric && (w.chars().count() < 2 || STOP_WORDS.contains(&w.as_str())) {
        return;
    }
    // Plural `s` (values → value, matrices stays matrice, class stays class).
    if !numeric && w.len() > 4 && w.ends_with('s') && !w.ends_with("ss") {
        w.pop();
    }
    out.push(w);
}

/// Search terms of `text`.
pub fn tokenize(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut word = String::new();
    for c in text.chars() {
        if c.is_alphanumeric() {
            fold(c, &mut word);
        } else if !('\u{300}'..='\u{36f}').contains(&c) {
            finish_word(&mut word, &mut out);
        }
    }
    finish_word(&mut word, &mut out);
    out
}

// ---------------------------------------------------------------------------
// BM25
// ---------------------------------------------------------------------------

pub struct Bm25 {
    docs: Vec<HashMap<String, u32>>,
    lens: Vec<usize>,
    avg_len: f64,
    df: HashMap<String, u32>,
}

impl Bm25 {
    pub fn new(docs: impl IntoIterator<Item = Vec<String>>) -> Self {
        let mut tfs = Vec::new();
        let mut lens = Vec::new();
        let mut df: HashMap<String, u32> = HashMap::new();
        for terms in docs {
            let mut tf: HashMap<String, u32> = HashMap::new();
            for t in &terms {
                *tf.entry(t.clone()).or_default() += 1;
            }
            for t in tf.keys() {
                *df.entry(t.clone()).or_default() += 1;
            }
            lens.push(terms.len());
            tfs.push(tf);
        }
        let avg_len = if lens.is_empty() { 0.0 } else { lens.iter().sum::<usize>() as f64 / lens.len() as f64 };
        Self { docs: tfs, lens, avg_len, df }
    }

    /// Documents with a positive score, best first.
    pub fn rank(&self, query: &[String]) -> Vec<(usize, f64)> {
        let terms: HashSet<&String> = query.iter().collect();
        let idf: Vec<(&String, f64)> =
            terms.into_iter().filter(|t| self.df.contains_key(*t)).map(|t| (t, self.idf(t))).collect();
        let mut out: Vec<(usize, f64)> = Vec::new();
        for (i, tf) in self.docs.iter().enumerate() {
            let norm = BM25_K1 * (1.0 - BM25_B + BM25_B * self.lens[i] as f64 / self.avg_len.max(1.0));
            let score: f64 = idf
                .iter()
                .filter_map(|(t, idf)| tf.get(*t).map(|&f| idf * (f as f64 * (BM25_K1 + 1.0)) / (f as f64 + norm)))
                .sum();
            if score > 0.0 {
                out.push((i, score));
            }
        }
        out.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
        out
    }

    fn idf(&self, term: &str) -> f64 {
        let n = self.docs.len() as f64;
        let df = self.df.get(term).copied().unwrap_or(0) as f64;
        (1.0 + (n - df + 0.5) / (df + 0.5)).ln()
    }

    /// Share of the query's IDF weight whose words occur in `doc` (0..=1).
    /// Words the course never uses count at full weight.
    pub fn coverage(&self, query: &[String], doc: usize) -> f64 {
        let terms: HashSet<&String> = query.iter().collect();
        let (mut hit, mut total) = (0.0, 0.0);
        for t in terms {
            let w = self.idf(t);
            total += w;
            if self.docs[doc].contains_key(t) {
                hit += w;
            }
        }
        if total > 0.0 { hit / total } else { 0.0 }
    }
}

// ---------------------------------------------------------------------------
// Loaded index
// ---------------------------------------------------------------------------

/// An index flattened for search, plus its keyword statistics.
pub struct Loaded {
    pub embedding: EmbeddingId,
    pub complete: bool,
    pub updated_at_ms: u64,
    /// (course-relative path, chunk), in index order.
    pub chunks: Vec<(String, IndexedChunk)>,
    pub vectors: Vec<f32>,
    words: Vec<HashSet<String>>,
    bm25: Bm25,
}

fn keyword_text(path: &str, c: &IndexedChunk) -> String {
    let file = path.rsplit('/').next().unwrap_or(path);
    let stem = file.rsplit_once('.').map_or(file, |(s, _)| s);
    format!("{} {stem} {}", c.chunk.heading_path.join(" "), c.chunk.text)
}

impl Loaded {
    pub fn new(index: Index) -> Self {
        let mut chunks = Vec::with_capacity(index.chunk_count());
        let mut vectors = Vec::with_capacity(index.chunk_count() * index.embedding.dimensions);
        for (path, f) in index.files {
            vectors.extend(f.vectors);
            chunks.extend(f.chunks.into_iter().map(|c| (path.clone(), c)));
        }
        let terms: Vec<Vec<String>> = chunks.iter().map(|(p, c)| tokenize(&keyword_text(p, c))).collect();
        let words = terms.iter().map(|t| t.iter().cloned().collect()).collect();
        Self {
            embedding: index.embedding,
            complete: index.complete,
            updated_at_ms: index.updated_at_ms,
            chunks,
            vectors,
            words,
            bm25: Bm25::new(terms),
        }
    }

    pub fn len(&self) -> usize {
        self.chunks.len()
    }

    /// Chunks by similarity to `q` (normalised), best first.
    fn vector_rank(&self, q: &[f32]) -> Vec<(usize, f32)> {
        let d = self.embedding.dimensions;
        if d == 0 || q.len() != d {
            return Vec::new();
        }
        let mut out: Vec<(usize, f32)> = self
            .vectors
            .chunks_exact(d)
            .enumerate()
            .map(|(i, v)| (i, v.iter().zip(q).map(|(a, b)| a * b).sum()))
            .collect();
        out.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
        out
    }
}

// ---------------------------------------------------------------------------
// Search
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
pub struct Hit {
    /// Position in [`Loaded::chunks`].
    pub idx: usize,
    /// Fused score (higher is better).
    pub score: f64,
    /// Cosine similarity to the question (hybrid search only).
    pub similarity: Option<f32>,
    /// 1-based positions in the two rankings.
    pub vector_rank: Option<usize>,
    pub keyword_rank: Option<usize>,
}

#[derive(Debug, Clone)]
pub struct Options {
    pub k: usize,
    pub budget: usize,
    /// Fusion (tuned in R6): weight of the keyword ranking against the
    /// vector ranking (1.0), the RRF constant, and the minimum keyword
    /// coverage with vectors present.
    pub keyword_weight: f64,
    pub rrf_k: f64,
    pub min_coverage: f64,
    /// Scale each keyword contribution by its coverage of the question.
    pub coverage_weighted: bool,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            k: DEFAULT_K,
            budget: DEFAULT_BUDGET,
            keyword_weight: 1.0,
            rrf_k: RRF_K,
            min_coverage: MIN_COVERAGE,
            coverage_weighted: true,
        }
    }
}

fn range(c: &IndexedChunk) -> Option<(f64, f64)> {
    match c.chunk.kind {
        ChunkKind::Note => c.chunk.lines.map(|(a, b)| (a as f64, b as f64 + 1.0)),
        ChunkKind::Transcript => c.chunk.start.zip(c.chunk.end),
        ChunkKind::Pdf => c.chunk.pages.map(|(a, b)| (a as f64, b as f64 + 1.0)),
    }
}

fn duplicate(l: &Loaded, a: usize, b: usize) -> bool {
    let (pa, ca) = &l.chunks[a];
    let (pb, cb) = &l.chunks[b];
    if pa == pb {
        if let (Some((a0, a1)), Some((b0, b1))) = (range(ca), range(cb)) {
            let overlap = (a1.min(b1) - a0.max(b0)).max(0.0);
            let shorter = (a1 - a0).min(b1 - b0).max(1e-9);
            if overlap / shorter >= SAME_RANGE {
                return true;
            }
        }
    }
    let (wa, wb) = (&l.words[a], &l.words[b]);
    let union = wa.union(wb).count();
    union > 0 && wa.intersection(wb).count() as f64 / union as f64 >= SAME_WORDS
}

/// Hybrid search. `query_vector`: the question's normalised embedding, or
/// None for keywords only. `accept(path)` drops passages whose file may no
/// longer be shown (deleted, renamed, now denied).
pub fn search(
    l: &Loaded,
    query: &str,
    query_vector: Option<&[f32]>,
    opts: &Options,
    accept: &mut dyn FnMut(&str) -> bool,
) -> Vec<Hit> {
    let vector = query_vector.map(|q| l.vector_rank(q)).unwrap_or_default();
    let terms = tokenize(query);
    let mut keyword = l.bm25.rank(&terms);
    if !vector.is_empty() {
        keyword.retain(|&(i, _)| l.bm25.coverage(&terms, i) >= opts.min_coverage);
    }

    let mut fused: HashMap<usize, Hit> = HashMap::new();
    for (r, &(i, sim)) in vector.iter().take(CANDIDATES).enumerate() {
        let h = fused.entry(i).or_insert(Hit { idx: i, score: 0.0, similarity: None, vector_rank: None, keyword_rank: None });
        h.score += 1.0 / (opts.rrf_k + r as f64 + 1.0);
        h.vector_rank = Some(r + 1);
        h.similarity = Some(sim);
    }
    for (r, &(i, _)) in keyword.iter().take(CANDIDATES).enumerate() {
        let h = fused.entry(i).or_insert(Hit { idx: i, score: 0.0, similarity: None, vector_rank: None, keyword_rank: None });
        let w = if opts.coverage_weighted && !vector.is_empty() { l.bm25.coverage(&terms, i) } else { 1.0 };
        h.score += opts.keyword_weight * w / (opts.rrf_k + r as f64 + 1.0);
        h.keyword_rank = Some(r + 1);
    }
    let mut ranked: Vec<Hit> = fused.into_values().collect();
    ranked.sort_by(|a, b| {
        b.score
            .total_cmp(&a.score)
            .then(b.similarity.unwrap_or(-1.0).total_cmp(&a.similarity.unwrap_or(-1.0)))
            .then(a.idx.cmp(&b.idx))
    });

    let mut chosen: Vec<Hit> = Vec::new();
    let mut tokens = 0;
    for h in ranked {
        if chosen.len() >= opts.k.min(MAX_K) {
            break;
        }
        let (path, c) = &l.chunks[h.idx];
        if tokens + c.chunk.tokens > opts.budget {
            continue;
        }
        if chosen.iter().any(|x| duplicate(l, x.idx, h.idx)) {
            continue;
        }
        if !accept(path) {
            continue;
        }
        tokens += c.chunk.tokens;
        chosen.push(h);
    }
    chosen
}

/// Text sent to the embedder for a question. Qwen3-Embedding is trained
/// with an instruction in front of queries (documents have none).
pub fn query_text(model: &str, query: &str) -> String {
    if model.to_lowercase().contains("qwen3-embedding") {
        format!("Instruct: Given a question about a university course, retrieve the passages of lecture notes and transcripts that answer it\nQuery: {query}")
    } else {
        query.to_string()
    }
}

#[cfg(test)]
mod tests;
