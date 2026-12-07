//! Provider configuration, Rust-owned at `appDataDir/llm_providers.json`.
//!
//! Kept out of the frontend-written `settings.json`: a provider's base URL
//! decides where prompts and (from L2) API keys go, so only Rust writes it.
//! Written only through the registry (`registry.rs`, L2). API keys are not
//! stored here: only `hasApiKey`, so listing providers needs no keychain read.

use std::collections::HashSet;
use std::path::Path;

use serde::{Deserialize, Serialize};

pub const FILE_NAME: &str = "llm_providers.json";
const MAX_ID_LEN: usize = 64;
const MAX_LABEL_LEN: usize = 80;
const NUM_CTX_RANGE: std::ops::RangeInclusive<u32> = 512..=1_048_576;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProviderKind {
    OllamaNative,
    #[serde(rename = "openai_compatible")]
    OpenAiCompatible,
    Anthropic,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ProviderConfig {
    pub id: String,
    pub kind: ProviderKind,
    pub label: String,
    /// Ollama native: host root (`http://127.0.0.1:11434`).
    /// OpenAI-compatible and Anthropic: including the version prefix (`…/v1`).
    pub base_url: String,
    #[serde(default)]
    pub default_model: Option<String>,
    /// Context window in tokens. Used for the context budget (L4) with every
    /// provider; sent to the server as `options.num_ctx` only for Ollama.
    #[serde(default)]
    pub num_ctx: Option<u32>,
    /// A key for this provider is in the keychain.
    #[serde(default)]
    pub has_api_key: bool,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ProvidersFile {
    version: u32,
    providers: Vec<ProviderConfig>,
}

/// The seeded default: local Ollama, 16k context (roadmap L-D3 baseline).
pub fn default_providers() -> Vec<ProviderConfig> {
    vec![ProviderConfig {
        id: "ollama".into(),
        kind: ProviderKind::OllamaNative,
        label: "Ollama (local)".into(),
        base_url: "http://127.0.0.1:11434".into(),
        default_model: None,
        num_ctx: Some(16_384),
        has_api_key: false,
    }]
}

pub fn validate(cfg: &ProviderConfig) -> Result<(), String> {
    let id_ok = !cfg.id.is_empty()
        && cfg.id.len() <= MAX_ID_LEN
        && cfg.id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
    if !id_ok {
        return Err(format!("invalid provider id {:?}", cfg.id));
    }
    let label = cfg.label.trim();
    if label.is_empty() || label.chars().count() > MAX_LABEL_LEN || label.chars().any(char::is_control) {
        return Err(format!("provider {}: invalid name", cfg.id));
    }
    let url = reqwest::Url::parse(&cfg.base_url)
        .map_err(|e| format!("provider {}: invalid base URL: {e}", cfg.id))?;
    if !matches!(url.scheme(), "http" | "https") {
        return Err(format!("provider {}: base URL must be http or https", cfg.id));
    }
    if url.host_str().is_none() {
        return Err(format!("provider {}: base URL has no host", cfg.id));
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err(format!("provider {}: credentials in the base URL are not allowed", cfg.id));
    }
    if url.query().is_some() || url.fragment().is_some() {
        return Err(format!("provider {}: base URL must not have a query or fragment", cfg.id));
    }
    if let Some(n) = cfg.num_ctx {
        if !NUM_CTX_RANGE.contains(&n) {
            return Err(format!("provider {}: num_ctx {n} out of range", cfg.id));
        }
    }
    Ok(())
}

pub fn parse(text: &str) -> Result<Vec<ProviderConfig>, String> {
    let file: ProvidersFile = serde_json::from_str(text).map_err(|e| e.to_string())?;
    if file.version != 1 {
        return Err(format!("unsupported version {}", file.version));
    }
    let mut seen = HashSet::new();
    for p in &file.providers {
        validate(p)?;
        if !seen.insert(p.id.as_str()) {
            return Err(format!("duplicate provider id {:?}", p.id));
        }
    }
    Ok(file.providers)
}

pub fn serialize(providers: &[ProviderConfig]) -> String {
    serde_json::to_string_pretty(&ProvidersFile { version: 1, providers: providers.to_vec() })
        .expect("provider config serializes")
}

/// Write the list atomically (temp file + rename).
pub fn save(app_data_dir: &Path, providers: &[ProviderConfig]) -> Result<(), String> {
    let path = app_data_dir.join(FILE_NAME);
    let tmp = app_data_dir.join(format!("{FILE_NAME}.tmp"));
    std::fs::write(&tmp, serialize(providers)).map_err(|e| format!("could not write {}: {e}", tmp.display()))?;
    std::fs::rename(&tmp, &path).map_err(|e| format!("could not replace {}: {e}", path.display()))
}

/// Load the provider list. Missing file → seed the default and write it.
/// Unreadable or invalid file → log, use the default in memory, and leave
/// the file untouched so a hand edit is not lost.
pub fn load(app_data_dir: &Path) -> Vec<ProviderConfig> {
    let path = app_data_dir.join(FILE_NAME);
    match std::fs::read_to_string(&path) {
        Ok(text) => match parse(&text) {
            Ok(list) => list,
            Err(e) => {
                eprintln!("[llm] ignoring {}: {e}", path.display());
                default_providers()
            }
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            let list = default_providers();
            if let Err(e) = std::fs::write(&path, serialize(&list)) {
                eprintln!("[llm] could not write {}: {e}", path.display());
            }
            list
        }
        Err(e) => {
            eprintln!("[llm] could not read {}: {e}", path.display());
            default_providers()
        }
    }
}
