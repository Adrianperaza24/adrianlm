//! Hugging Face token (speaker diarization). Lives in the OS keychain, like
//! the LLM API keys (L2); it is never written to `settings.json` and never
//! returned to the frontend, which can only ask whether one is stored.
//!
//! Older builds kept it as `hfToken` in the frontend-written `settings.json`;
//! [`migrate_settings`] moves it to the keychain at startup.

use std::path::Path;
use std::sync::Arc;

use crate::llm::secrets::SecretStore;

/// Keychain service and account for the token.
pub const KEYCHAIN_SERVICE: &str = "com.adrianlm.app.hf";
pub const ACCOUNT: &str = "huggingface";

/// `settings.json` field used by older builds.
const LEGACY_FIELD: &str = "hfToken";

/// Keychain entry under [`KEYCHAIN_SERVICE`]; the account is the key name.
pub struct HfKeychainStore;

impl HfKeychainStore {
    fn entry(account: &str) -> Result<keyring::Entry, String> {
        keyring::Entry::new(KEYCHAIN_SERVICE, account).map_err(|e| e.to_string())
    }
}

impl SecretStore for HfKeychainStore {
    fn get(&self, account: &str) -> Result<Option<String>, String> {
        match Self::entry(account)?.get_password() {
            Ok(s) => Ok(Some(s)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(e) => Err(e.to_string()),
        }
    }

    fn set(&self, account: &str, secret: &str) -> Result<(), String> {
        Self::entry(account)?.set_password(secret).map_err(|e| e.to_string())
    }

    fn delete(&self, account: &str) -> Result<(), String> {
        match Self::entry(account)?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(e) => Err(e.to_string()),
        }
    }
}

/// Tauri managed state.
#[derive(Clone)]
pub struct HfTokenState(pub Arc<dyn SecretStore>);

/// Trim and check a token typed by the user.
pub fn normalize(raw: &str) -> Result<String, String> {
    let token = raw.trim();
    if token.is_empty() {
        return Err("Token is empty".into());
    }
    if token.len() > 1024 {
        return Err("Token is too long".into());
    }
    if token.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err("Token contains spaces or control characters".into());
    }
    Ok(token.to_string())
}

pub fn get(store: &dyn SecretStore) -> Result<Option<String>, String> {
    Ok(store.get(ACCOUNT)?.filter(|t| !t.is_empty()))
}

pub fn has(store: &dyn SecretStore) -> Result<bool, String> {
    Ok(get(store)?.is_some())
}

pub fn set(store: &dyn SecretStore, raw: &str) -> Result<(), String> {
    store.set(ACCOUNT, &normalize(raw)?)
}

pub fn clear(store: &dyn SecretStore) -> Result<(), String> {
    store.delete(ACCOUNT)
}

/// Move a legacy `hfToken` from `settings.json` to the keychain and drop the
/// field from the file. Returns whether the file was rewritten.
///
/// The file is only rewritten once the keychain write succeeded, so a failed
/// migration keeps the token where it was and retries on the next launch.
/// A missing or unparsable file is left alone.
pub fn migrate_settings(settings_path: &Path, store: &dyn SecretStore) -> Result<bool, String> {
    let text = match std::fs::read_to_string(settings_path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(e) => return Err(format!("could not read {}: {e}", settings_path.display())),
    };
    let Ok(serde_json::Value::Object(mut obj)) = serde_json::from_str::<serde_json::Value>(&text) else {
        return Ok(false);
    };
    let Some(legacy) = obj.remove(LEGACY_FIELD) else {
        return Ok(false);
    };
    if let Some(token) = legacy.as_str().map(str::trim).filter(|t| !t.is_empty()) {
        // The file held the live value for older builds, so it wins.
        store.set(ACCOUNT, token)?;
    }
    let out = serde_json::to_string_pretty(&serde_json::Value::Object(obj)).map_err(|e| e.to_string())?;
    let tmp = settings_path.with_extension("json.tmp");
    std::fs::write(&tmp, out).map_err(|e| format!("could not write {}: {e}", tmp.display()))?;
    std::fs::rename(&tmp, settings_path).map_err(|e| format!("could not replace {}: {e}", settings_path.display()))?;
    Ok(true)
}

// ---------------------------------------------------------------------------
// Commands. Keychain calls run on a blocking thread (they may show a prompt).
// ---------------------------------------------------------------------------

type Hf<'a> = tauri::State<'a, HfTokenState>;

async fn blocking<T: Send + 'static>(
    state: &HfTokenState,
    f: impl FnOnce(&dyn SecretStore) -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    let store = state.0.clone();
    tauri::async_runtime::spawn_blocking(move || f(store.as_ref()))
        .await
        .map_err(|e| e.to_string())?
}

/// Whether a token is stored. The token itself never leaves Rust.
#[tauri::command]
pub async fn hf_token_status(hf: Hf<'_>) -> Result<bool, String> {
    blocking(&hf, has).await
}

#[tauri::command]
pub async fn hf_token_set(hf: Hf<'_>, value: String) -> Result<(), String> {
    blocking(&hf, move |s| set(s, &value)).await
}

#[tauri::command]
pub async fn hf_token_clear(hf: Hf<'_>) -> Result<(), String> {
    blocking(&hf, clear).await
}

/// Token for the transcription sidecar, read off the async runtime.
pub async fn read_for_sidecar(state: &HfTokenState) -> Result<Option<String>, String> {
    blocking(state, get).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::llm::secrets::MemoryStore;

    struct FailingStore;
    impl SecretStore for FailingStore {
        fn get(&self, _: &str) -> Result<Option<String>, String> {
            Err("locked".into())
        }
        fn set(&self, _: &str, _: &str) -> Result<(), String> {
            Err("locked".into())
        }
        fn delete(&self, _: &str) -> Result<(), String> {
            Err("locked".into())
        }
    }

    fn settings_file(content: &str) -> (tempfile::TempDir, std::path::PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        std::fs::write(&path, content).unwrap();
        (dir, path)
    }

    fn read_json(path: &Path) -> serde_json::Value {
        serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
    }

    #[test]
    fn set_has_clear_round_trip() {
        let store = MemoryStore::default();
        assert!(!has(&store).unwrap());
        set(&store, "  hf_abc123 \n").unwrap();
        assert!(has(&store).unwrap());
        assert_eq!(get(&store).unwrap().as_deref(), Some("hf_abc123"));
        clear(&store).unwrap();
        assert!(!has(&store).unwrap());
        clear(&store).unwrap(); // clearing twice is fine
    }

    #[test]
    fn set_rejects_bad_tokens() {
        let store = MemoryStore::default();
        assert!(set(&store, "   ").is_err());
        assert!(set(&store, "hf_a b").is_err());
        assert!(set(&store, "hf_a\u{7}").is_err());
        assert!(set(&store, &"x".repeat(1025)).is_err());
        assert!(!has(&store).unwrap());
    }

    #[test]
    fn empty_stored_value_counts_as_none() {
        let store = MemoryStore::default();
        store.set(ACCOUNT, "").unwrap();
        assert!(!has(&store).unwrap());
    }

    #[test]
    fn migrate_moves_token_and_drops_field() {
        let (_d, path) = settings_file(r#"{"theme":"x","hfToken":"hf_legacy","diarizeEnabled":true}"#);
        let store = MemoryStore::default();
        assert!(migrate_settings(&path, &store).unwrap());
        assert_eq!(get(&store).unwrap().as_deref(), Some("hf_legacy"));
        let json = read_json(&path);
        assert!(json.get("hfToken").is_none());
        assert_eq!(json["theme"], "x");
        assert_eq!(json["diarizeEnabled"], true);
        // Second launch: nothing to do.
        assert!(!migrate_settings(&path, &store).unwrap());
        assert!(!std::fs::read_to_string(&path).unwrap().contains("hf_legacy"));
    }

    #[test]
    fn migrate_overwrites_existing_keychain_value() {
        let (_d, path) = settings_file(r#"{"hfToken":"hf_new"}"#);
        let store = MemoryStore::default();
        store.set(ACCOUNT, "hf_old").unwrap();
        migrate_settings(&path, &store).unwrap();
        assert_eq!(get(&store).unwrap().as_deref(), Some("hf_new"));
    }

    #[test]
    fn migrate_drops_empty_field_without_touching_keychain() {
        let (_d, path) = settings_file(r#"{"hfToken":"","theme":"x"}"#);
        let store = MemoryStore::default();
        store.set(ACCOUNT, "hf_kept").unwrap();
        assert!(migrate_settings(&path, &store).unwrap());
        assert!(read_json(&path).get("hfToken").is_none());
        assert_eq!(get(&store).unwrap().as_deref(), Some("hf_kept"));
    }

    #[test]
    fn migrate_leaves_file_alone_when_keychain_fails() {
        let original = r#"{"hfToken":"hf_legacy"}"#;
        let (_d, path) = settings_file(original);
        assert!(migrate_settings(&path, &FailingStore).is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), original);
    }

    #[test]
    fn migrate_ignores_missing_invalid_or_clean_files() {
        let store = MemoryStore::default();
        let dir = tempfile::tempdir().unwrap();
        assert!(!migrate_settings(&dir.path().join("nope.json"), &store).unwrap());

        let (_d, path) = settings_file("{not json");
        assert!(!migrate_settings(&path, &store).unwrap());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "{not json");

        let clean = r#"{"theme":"x"}"#;
        let (_d2, path2) = settings_file(clean);
        assert!(!migrate_settings(&path2, &store).unwrap());
        assert_eq!(std::fs::read_to_string(&path2).unwrap(), clean);
        assert!(!has(&store).unwrap());
    }
}
