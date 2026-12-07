//! Embedding settings (R1), Rust-owned at `appDataDir/embedding.json`.
//!
//! Which provider, model and vector size the course index (R3) uses. Like
//! `llm_providers.json`, only Rust writes it: the provider decides where the
//! course text is sent. The settings name a provider by id; its URL and key
//! stay in the registry and keychain.
//!
//! Default (scope R-D5): local Ollama, `qwen3-embedding:4b`, 1024 dimensions.
//! A provider that is not on this machine sends the whole course text once;
//! scope R-D1 requires an explicit per-course opt-in for it, enforced where
//! a course is indexed (R3/R5). [`is_local`](super::commands::is_local)
//! decides which providers count as local.

use std::path::{Path, PathBuf};
use std::sync::RwLock;

use serde::{Deserialize, Serialize};

use super::embed::{DIMENSIONS_RANGE, MAX_BATCH_SIZE};

pub const FILE_NAME: &str = "embedding.json";
pub const DEFAULT_MODEL: &str = "qwen3-embedding:4b";
pub const DEFAULT_DIMENSIONS: u32 = 1024;
pub const DEFAULT_BATCH: u32 = 16;
const MAX_MODEL_LEN: usize = 200;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct EmbeddingSettings {
    /// A provider id from `llm_providers.json` (not Anthropic).
    pub provider_id: String,
    pub model: String,
    /// Vector length requested from the server. None: the model's own size.
    #[serde(default)]
    pub dimensions: Option<u32>,
    /// Texts per request.
    pub batch_size: u32,
}

impl Default for EmbeddingSettings {
    fn default() -> Self {
        Self {
            provider_id: "ollama".into(),
            model: DEFAULT_MODEL.into(),
            dimensions: Some(DEFAULT_DIMENSIONS),
            batch_size: DEFAULT_BATCH,
        }
    }
}

/// File layout: the settings plus a format version.
#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct SettingsFile {
    version: u32,
    provider_id: String,
    model: String,
    #[serde(default)]
    dimensions: Option<u32>,
    batch_size: u32,
}

/// Checks that need no registry (the provider's existence and kind are
/// checked by the command against the registry).
pub fn validate(s: &EmbeddingSettings) -> Result<(), String> {
    if s.provider_id.trim().is_empty() {
        return Err("No embedding provider selected".into());
    }
    let model = s.model.trim();
    if model.is_empty() {
        return Err("No embedding model selected".into());
    }
    if model.len() > MAX_MODEL_LEN || model.chars().any(char::is_control) {
        return Err("Invalid embedding model name".into());
    }
    if let Some(d) = s.dimensions {
        if !DIMENSIONS_RANGE.contains(&d) {
            return Err(format!("Dimensions must be {}–{}", DIMENSIONS_RANGE.start(), DIMENSIONS_RANGE.end()));
        }
    }
    if s.batch_size == 0 || s.batch_size as usize > MAX_BATCH_SIZE {
        return Err(format!("Batch size must be 1–{MAX_BATCH_SIZE}"));
    }
    Ok(())
}

/// Trimmed copy.
pub fn normalized(s: EmbeddingSettings) -> EmbeddingSettings {
    EmbeddingSettings { provider_id: s.provider_id.trim().into(), model: s.model.trim().into(), ..s }
}

pub fn parse(text: &str) -> Result<EmbeddingSettings, String> {
    let f: SettingsFile = serde_json::from_str(text).map_err(|e| e.to_string())?;
    if f.version != 1 {
        return Err(format!("unsupported version {}", f.version));
    }
    let s = EmbeddingSettings {
        provider_id: f.provider_id,
        model: f.model,
        dimensions: f.dimensions,
        batch_size: f.batch_size,
    };
    validate(&s)?;
    Ok(s)
}

pub fn serialize(s: &EmbeddingSettings) -> String {
    let f = SettingsFile {
        version: 1,
        provider_id: s.provider_id.clone(),
        model: s.model.clone(),
        dimensions: s.dimensions,
        batch_size: s.batch_size,
    };
    serde_json::to_string_pretty(&f).expect("settings serialize")
}

/// The saved settings. Missing file → defaults (not written until saved).
/// Invalid file → log, defaults in memory, file left for a hand fix.
pub fn load(app_data_dir: &Path) -> EmbeddingSettings {
    let path = app_data_dir.join(FILE_NAME);
    match std::fs::read_to_string(&path) {
        Ok(text) => parse(&text).unwrap_or_else(|e| {
            eprintln!("[llm] ignoring {}: {e}", path.display());
            EmbeddingSettings::default()
        }),
        Err(e) => {
            if e.kind() != std::io::ErrorKind::NotFound {
                eprintln!("[llm] could not read {}: {e}", path.display());
            }
            EmbeddingSettings::default()
        }
    }
}

/// In-memory settings plus their file.
pub struct EmbeddingStore {
    dir: PathBuf,
    settings: RwLock<EmbeddingSettings>,
}

impl EmbeddingStore {
    pub fn load(app_data_dir: &Path) -> Self {
        Self::new(app_data_dir.to_path_buf(), load(app_data_dir))
    }

    pub fn new(dir: PathBuf, settings: EmbeddingSettings) -> Self {
        Self { dir, settings: RwLock::new(settings) }
    }

    pub fn get(&self) -> EmbeddingSettings {
        self.settings.read().map(|s| s.clone()).unwrap_or_default()
    }

    /// Validate and write atomically (temp file + rename). Blocking.
    pub fn save(&self, s: EmbeddingSettings) -> Result<EmbeddingSettings, String> {
        let s = normalized(s);
        validate(&s)?;
        let mut guard = self.settings.write().map_err(|_| "embedding settings unavailable")?;
        let path = self.dir.join(FILE_NAME);
        let tmp = self.dir.join(format!("{FILE_NAME}.tmp"));
        std::fs::write(&tmp, serialize(&s)).map_err(|e| format!("could not write {}: {e}", tmp.display()))?;
        std::fs::rename(&tmp, &path).map_err(|e| format!("could not replace {}: {e}", path.display()))?;
        *guard = s.clone();
        Ok(s)
    }
}
