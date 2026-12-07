//! API key storage (L2). Keys live in the OS keychain, one entry per
//! provider id; they are never written to a file and never returned to the
//! frontend.

#[cfg(test)]
use std::collections::HashMap;
#[cfg(test)]
use std::sync::Mutex;

/// Keychain service name; the account is the provider id.
pub const KEYCHAIN_SERVICE: &str = "com.adrianlm.app.llm";

pub trait SecretStore: Send + Sync {
    fn get(&self, provider_id: &str) -> Result<Option<String>, String>;
    fn set(&self, provider_id: &str, secret: &str) -> Result<(), String>;
    /// Removing a missing entry is not an error.
    fn delete(&self, provider_id: &str) -> Result<(), String>;
}

/// macOS Keychain / Windows Credential Manager / Secret Service.
pub struct KeychainStore;

impl KeychainStore {
    fn entry(provider_id: &str) -> Result<keyring::Entry, String> {
        keyring::Entry::new(KEYCHAIN_SERVICE, provider_id).map_err(|e| e.to_string())
    }
}

impl SecretStore for KeychainStore {
    fn get(&self, provider_id: &str) -> Result<Option<String>, String> {
        match Self::entry(provider_id)?.get_password() {
            Ok(s) => Ok(Some(s)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(e) => Err(e.to_string()),
        }
    }

    fn set(&self, provider_id: &str, secret: &str) -> Result<(), String> {
        Self::entry(provider_id)?.set_password(secret).map_err(|e| e.to_string())
    }

    fn delete(&self, provider_id: &str) -> Result<(), String> {
        match Self::entry(provider_id)?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(e) => Err(e.to_string()),
        }
    }
}

/// In-memory store for tests.
#[cfg(test)]
#[derive(Default)]
pub struct MemoryStore(pub Mutex<HashMap<String, String>>);

#[cfg(test)]
impl SecretStore for MemoryStore {
    fn get(&self, provider_id: &str) -> Result<Option<String>, String> {
        Ok(self.0.lock().unwrap().get(provider_id).cloned())
    }
    fn set(&self, provider_id: &str, secret: &str) -> Result<(), String> {
        self.0.lock().unwrap().insert(provider_id.into(), secret.into());
        Ok(())
    }
    fn delete(&self, provider_id: &str) -> Result<(), String> {
        self.0.lock().unwrap().remove(provider_id);
        Ok(())
    }
}

/// Trim and check a key typed by the user.
pub fn normalize_key(raw: &str) -> Result<String, String> {
    let key = raw.trim();
    if key.is_empty() {
        return Err("API key is empty".into());
    }
    if key.len() > 4096 {
        return Err("API key is too long".into());
    }
    if key.chars().any(char::is_control) {
        return Err("API key contains control characters".into());
    }
    Ok(key.to_string())
}
