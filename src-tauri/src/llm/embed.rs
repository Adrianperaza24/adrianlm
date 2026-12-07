//! Embeddings (Phase 4b, R1).
//!
//! Like chat, each [`Provider`] only describes the wire format
//! ([`Provider::embed_request`], [`Provider::parse_embeddings`]); batching,
//! cancellation, error mapping, normalisation and the dimension check are
//! shared here in [`embed`].
//!
//! - Ollama native: `POST /api/embed` `{model, input: [...], dimensions?}` →
//!   `{"embeddings": [[...], ...]}`.
//! - OpenAI-compatible: `POST /embeddings` `{model, input: [...], dimensions?}` →
//!   `{"data": [{"index": i, "embedding": [...]}, ...]}`.
//! - Anthropic: no embeddings API; refused with a clear error.
//!
//! Vectors come back L2-normalised (cosine similarity = dot product), all of
//! one length. A response with another length than requested, a wrong count,
//! or a zero / non-finite vector is an error: an index must never mix vectors
//! of two shapes (scope §4.2).

use futures_util::StreamExt;
use reqwest::Client;
use serde::Deserialize;
use tokio_util::sync::CancellationToken;

use super::{error_from_response, error_message_from_json, network_error, LlmError, Provider};

/// Upper bound on one embeddings response (a batch of 256 × 4096 floats as
/// JSON text is about 20 MB).
const MAX_EMBED_BODY: usize = 64 * 1024 * 1024;
/// Largest batch sent in one request.
pub const MAX_BATCH_SIZE: usize = 256;
/// `dimensions` values the settings accept.
pub const DIMENSIONS_RANGE: std::ops::RangeInclusive<u32> = 32..=8192;

/// Result of [`embed`].
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Embeddings {
    /// Vector length (0 only when nothing was embedded).
    pub dims: usize,
    /// One normalised vector per input, in input order. After a cancel only
    /// the batches that completed (a prefix of the inputs).
    pub vectors: Vec<Vec<f32>>,
    pub cancelled: bool,
}

/// Embed `texts` in batches of `batch_size`. `dimensions` is sent to the
/// server and every vector must have that length; without it the first
/// vector sets the length. `on_batch(done, total)` runs after each batch.
/// Cancelling `cancel` drops the open connection and returns `Ok` with
/// `cancelled: true` and the vectors finished so far.
#[allow(clippy::too_many_arguments)]
pub async fn embed(
    client: &Client,
    provider: &dyn Provider,
    model: &str,
    texts: &[String],
    dimensions: Option<u32>,
    batch_size: usize,
    cancel: &CancellationToken,
    mut on_batch: impl FnMut(usize, usize),
) -> Result<Embeddings, LlmError> {
    if model.trim().is_empty() {
        return Err(LlmError::Invalid("No embedding model selected".into()));
    }
    if !(1..=MAX_BATCH_SIZE).contains(&batch_size) {
        return Err(LlmError::Invalid(format!("Batch size must be 1–{MAX_BATCH_SIZE}")));
    }
    // The allowed range for users is checked with the settings
    // (`DIMENSIONS_RANGE`); here only nonsense is refused.
    if dimensions == Some(0) {
        return Err(LlmError::Invalid("Dimensions must be positive".into()));
    }
    if let Some(i) = texts.iter().position(|t| t.trim().is_empty()) {
        return Err(LlmError::Invalid(format!("Text {} is empty", i + 1)));
    }

    let mut out = Embeddings { dims: dimensions.unwrap_or(0) as usize, ..Default::default() };
    for batch in texts.chunks(batch_size) {
        if cancel.is_cancelled() {
            out.cancelled = true;
            break;
        }
        let Some(vectors) = embed_batch(client, provider, model, batch, dimensions, cancel).await? else {
            out.cancelled = true;
            break;
        };
        for v in vectors {
            if out.dims == 0 {
                out.dims = v.len();
            }
            if v.len() != out.dims {
                return Err(LlmError::Protocol(match dimensions {
                    Some(d) => format!(
                        "the model returned {}-dimensional vectors, {d} were requested (does this model or server support `dimensions`?)",
                        v.len()
                    ),
                    None => format!("vectors of different lengths ({} and {})", out.dims, v.len()),
                }));
            }
            out.vectors.push(normalize(v)?);
        }
        on_batch(out.vectors.len(), texts.len());
    }
    if out.vectors.is_empty() && !out.cancelled {
        out.dims = 0;
    }
    Ok(out)
}

/// One request. `None` when cancelled.
async fn embed_batch(
    client: &Client,
    provider: &dyn Provider,
    model: &str,
    batch: &[String],
    dimensions: Option<u32>,
    cancel: &CancellationToken,
) -> Result<Option<Vec<Vec<f32>>>, LlmError> {
    let send = provider.embed_request(client, model, batch, dimensions)?.send();
    let resp = tokio::select! {
        biased;
        _ = cancel.cancelled() => return Ok(None),
        r = send => r.map_err(network_error)?,
    };
    if !resp.status().is_success() {
        return Err(error_from_response(resp).await);
    }
    let mut body = Vec::new();
    let mut stream = resp.bytes_stream();
    loop {
        let next = tokio::select! {
            biased;
            _ = cancel.cancelled() => return Ok(None),
            n = stream.next() => n,
        };
        match next {
            Some(chunk) => {
                body.extend_from_slice(&chunk.map_err(network_error)?);
                if body.len() > MAX_EMBED_BODY {
                    return Err(LlmError::Protocol("embeddings response too large; use a smaller batch".into()));
                }
            }
            None => break,
        }
    }
    let vectors = provider.parse_embeddings(&body)?;
    if vectors.len() != batch.len() {
        return Err(LlmError::Protocol(format!(
            "{} vectors for {} inputs",
            vectors.len(),
            batch.len()
        )));
    }
    Ok(Some(vectors))
}

/// Scale to unit length. Zero, NaN or infinite vectors are refused.
pub fn normalize(mut v: Vec<f32>) -> Result<Vec<f32>, LlmError> {
    if v.is_empty() {
        return Err(LlmError::Protocol("empty vector".into()));
    }
    let norm = v.iter().map(|x| (*x as f64) * (*x as f64)).sum::<f64>().sqrt();
    if !norm.is_finite() || norm == 0.0 {
        return Err(LlmError::Protocol("zero or invalid vector".into()));
    }
    for x in &mut v {
        *x = (*x as f64 / norm) as f32;
    }
    Ok(v)
}

/// Cosine similarity of two normalised vectors (their dot product).
pub fn cosine(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}

/// A JSON body that is an error object instead of embeddings.
fn api_error(v: &serde_json::Value) -> Option<LlmError> {
    error_message_from_json(v).map(|message| LlmError::Api { status: None, message })
}

/// Ollama `/api/embed`: `{"embeddings": [[...], ...]}`.
pub(crate) fn parse_ollama(body: &[u8]) -> Result<Vec<Vec<f32>>, LlmError> {
    let v: serde_json::Value =
        serde_json::from_slice(body).map_err(|e| LlmError::Protocol(format!("embeddings: {e}")))?;
    if let Some(e) = api_error(&v) {
        return Err(e);
    }
    let emb = v
        .get("embeddings")
        .ok_or_else(|| LlmError::Protocol("embeddings: missing \"embeddings\"".into()))?;
    Vec::<Vec<f32>>::deserialize(emb).map_err(|e| LlmError::Protocol(format!("embeddings: {e}")))
}

/// OpenAI `/embeddings`: `{"data": [{"index": i, "embedding": [...]}]}`,
/// returned in input order whatever order `data` is in.
pub(crate) fn parse_openai(body: &[u8]) -> Result<Vec<Vec<f32>>, LlmError> {
    #[derive(Deserialize)]
    struct Item {
        index: usize,
        embedding: Vec<f32>,
    }
    let v: serde_json::Value =
        serde_json::from_slice(body).map_err(|e| LlmError::Protocol(format!("embeddings: {e}")))?;
    if let Some(e) = api_error(&v) {
        return Err(e);
    }
    let data = v.get("data").ok_or_else(|| LlmError::Protocol("embeddings: missing \"data\"".into()))?;
    let items = Vec::<Item>::deserialize(data).map_err(|e| LlmError::Protocol(format!("embeddings: {e}")))?;
    let mut slots: Vec<Option<Vec<f32>>> = vec![None; items.len()];
    for it in items {
        match slots.get_mut(it.index) {
            Some(slot @ None) => *slot = Some(it.embedding),
            _ => return Err(LlmError::Protocol(format!("embeddings: bad or repeated index {}", it.index))),
        }
    }
    Ok(slots.into_iter().map(|s| s.expect("every index filled")).collect())
}
