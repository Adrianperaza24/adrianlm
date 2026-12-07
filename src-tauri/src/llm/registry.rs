//! Provider registry (L2): the in-memory provider list, its file and the
//! keychain, kept in step. Only this module writes `llm_providers.json`.
//!
//! Key rule: a stored key is bound to the origin (scheme, host, port) of the
//! provider's base URL. Changing the origin without entering a key again
//! deletes the stored key, so the frontend cannot redirect a saved key to
//! another host by editing the URL.

use std::path::PathBuf;
use std::sync::{Arc, RwLock};

use serde::{Deserialize, Serialize};

use super::config::{self, ProviderConfig, ProviderKind};
use super::secrets::{normalize_key, SecretStore};
use super::LlmError;

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ProviderInput {
    /// None creates a provider; Rust assigns the id.
    #[serde(default)]
    pub id: Option<String>,
    pub kind: ProviderKind,
    pub label: String,
    pub base_url: String,
    #[serde(default)]
    pub default_model: Option<String>,
    #[serde(default)]
    pub num_ctx: Option<u32>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "action", rename_all = "lowercase", deny_unknown_fields)]
pub enum KeyUpdate {
    Keep,
    Set { value: String },
    Clear,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveResult {
    pub provider: ProviderConfig,
    /// The stored key was deleted because the base URL moved to another origin.
    pub key_cleared: bool,
}

pub struct Registry {
    dir: PathBuf,
    providers: RwLock<Vec<ProviderConfig>>,
    secrets: Arc<dyn SecretStore>,
}

fn origin(url: &str) -> Option<String> {
    reqwest::Url::parse(url).ok().map(|u| u.origin().ascii_serialization())
}

fn new_id() -> String {
    let mut b = [0u8; 4];
    getrandom::fill(&mut b).expect("OS random source");
    format!("p-{}", b.iter().map(|x| format!("{x:02x}")).collect::<String>())
}

impl Registry {
    pub fn new(dir: PathBuf, providers: Vec<ProviderConfig>, secrets: Arc<dyn SecretStore>) -> Self {
        Self { dir, providers: RwLock::new(providers), secrets }
    }

    pub fn list(&self) -> Vec<ProviderConfig> {
        self.providers.read().map(|p| p.clone()).unwrap_or_default()
    }

    pub fn get(&self, id: &str) -> Result<ProviderConfig, LlmError> {
        self.list()
            .into_iter()
            .find(|p| p.id == id)
            .ok_or_else(|| LlmError::Invalid(format!("Unknown provider: {id}")))
    }

    /// The provider's key, read from the keychain only if one was stored.
    /// Blocking (the keychain may show a prompt): call off the main thread.
    pub fn api_key(&self, cfg: &ProviderConfig) -> Result<Option<String>, LlmError> {
        if !cfg.has_api_key {
            return Ok(None);
        }
        self.secrets
            .get(&cfg.id)
            .map_err(|e| LlmError::Invalid(format!("Could not read the API key from the keychain: {e}")))
    }

    /// Create or update a provider. Blocking (file + keychain).
    pub fn save(&self, input: ProviderInput, key: KeyUpdate) -> Result<SaveResult, String> {
        let new_key = match &key {
            KeyUpdate::Set { value } => Some(normalize_key(value)?),
            _ => None,
        };

        let mut guard = self.providers.write().map_err(|_| "provider list unavailable")?;
        let existing = match &input.id {
            Some(id) => Some(
                guard
                    .iter()
                    .find(|p| &p.id == id)
                    .cloned()
                    .ok_or_else(|| format!("Unknown provider: {id}"))?,
            ),
            None => None,
        };

        let mut cfg = ProviderConfig {
            id: input.id.clone().unwrap_or_else(new_id),
            kind: input.kind,
            label: input.label.trim().to_string(),
            base_url: input.base_url.trim().trim_end_matches('/').to_string(),
            default_model: input.default_model.map(|m| m.trim().to_string()).filter(|m| !m.is_empty()),
            num_ctx: if input.kind == ProviderKind::OllamaNative { input.num_ctx } else { None },
            has_api_key: existing.as_ref().is_some_and(|e| e.has_api_key),
        };
        config::validate(&cfg)?;

        let origin_changed = existing.as_ref().is_some_and(|e| origin(&e.base_url) != origin(&cfg.base_url));
        let mut key_cleared = false;
        match key {
            KeyUpdate::Set { .. } => {
                let k = new_key.expect("normalized above");
                self.secrets.set(&cfg.id, &k).map_err(|e| format!("Could not store the API key in the keychain: {e}"))?;
                cfg.has_api_key = true;
            }
            KeyUpdate::Clear => {
                self.secrets.delete(&cfg.id).map_err(|e| format!("Could not remove the API key from the keychain: {e}"))?;
                cfg.has_api_key = false;
            }
            KeyUpdate::Keep if origin_changed && cfg.has_api_key => {
                self.secrets.delete(&cfg.id).map_err(|e| format!("Could not remove the API key from the keychain: {e}"))?;
                cfg.has_api_key = false;
                key_cleared = true;
            }
            KeyUpdate::Keep => {}
        }

        let mut list = guard.clone();
        match list.iter_mut().find(|p| p.id == cfg.id) {
            Some(slot) => *slot = cfg.clone(),
            None => list.push(cfg.clone()),
        }
        config::save(&self.dir, &list)?;
        *guard = list;
        Ok(SaveResult { provider: cfg, key_cleared })
    }

    /// Remove a provider and its key. Blocking (file + keychain).
    pub fn delete(&self, id: &str) -> Result<(), String> {
        let mut guard = self.providers.write().map_err(|_| "provider list unavailable")?;
        if !guard.iter().any(|p| p.id == id) {
            return Err(format!("Unknown provider: {id}"));
        }
        let list: Vec<_> = guard.iter().filter(|p| p.id != id).cloned().collect();
        config::save(&self.dir, &list)?;
        *guard = list;
        drop(guard);
        self.secrets
            .delete(id)
            .map_err(|e| format!("Provider removed, but its API key could not be deleted from the keychain: {e}"))
    }
}
