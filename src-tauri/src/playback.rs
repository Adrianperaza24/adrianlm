//! Persistent media resume positions (roadmap P1).
//!
//! Rust owns `appDataDir/playback.json`:
//!
//! ```json
//! { "/abs/canonical/lecture.mp4": { "seconds": 754.2, "updated_at": 1796559702 } }
//! ```
//!
//! Keys are canonical paths (resolved through the S3 guard by the commands).
//! `updated_at` is Unix seconds. Pruning:
//! - entries not updated for 90 days are dropped on load and on every write;
//! - a position within 5 s of the end is not stored, and removes the entry
//!   (the file was finished). The duration is known only when the frontend
//!   reports a position, so this check happens at write time.
//!
//! The frontend throttles reports to one per 5 s while playing, plus one on
//! pause, end and close. Each report rewrites the file atomically.

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

pub const FILE_NAME: &str = "playback.json";
pub const MAX_AGE_SECS: u64 = 90 * 24 * 60 * 60;
pub const END_MARGIN_SECS: f64 = 5.0;

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    pub seconds: f64,
    pub updated_at: u64,
}

pub type Entries = HashMap<String, Entry>;

pub fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Drops entries last updated more than 90 days before `now`.
pub fn prune_stale(entries: &mut Entries, now: u64) {
    entries.retain(|_, e| now.saturating_sub(e.updated_at) <= MAX_AGE_SECS);
}

/// True when `seconds` is within 5 s of the end of a known, finite duration.
pub fn is_near_end(seconds: f64, duration: Option<f64>) -> bool {
    match duration {
        Some(d) if d.is_finite() && d > 0.0 => d - seconds <= END_MARGIN_SECS,
        _ => false,
    }
}

/// Applies one position report to `entries` and prunes stale entries.
pub fn apply_report(
    entries: &mut Entries,
    key: String,
    seconds: f64,
    duration: Option<f64>,
    now: u64,
) -> Result<(), String> {
    if !seconds.is_finite() || seconds < 0.0 {
        return Err(format!("Invalid playback position: {}", seconds));
    }
    if is_near_end(seconds, duration) {
        entries.remove(&key);
    } else {
        entries.insert(key, Entry { seconds, updated_at: now });
    }
    prune_stale(entries, now);
    Ok(())
}

pub struct PlaybackStore {
    file: PathBuf,
    entries: Mutex<Entries>,
}

impl PlaybackStore {
    /// Loads `playback.json` from `app_data_dir`. A missing or unreadable
    /// file starts empty; it is replaced on the next write.
    pub fn load(app_data_dir: &Path, now: u64) -> Self {
        let file = app_data_dir.join(FILE_NAME);
        let mut entries: Entries = std::fs::read_to_string(&file)
            .ok()
            .and_then(|raw| serde_json::from_str(&raw).ok())
            .unwrap_or_default();
        prune_stale(&mut entries, now);
        Self { file, entries: Mutex::new(entries) }
    }

    pub fn get(&self, key: &str) -> Option<f64> {
        self.entries.lock().ok()?.get(key).map(|e| e.seconds)
    }

    /// Records a position report and rewrites the file.
    pub fn report(&self, key: String, seconds: f64, duration: Option<f64>, now: u64) -> Result<(), String> {
        let mut entries = self.entries.lock().map_err(|_| "Playback state is unavailable".to_string())?;
        apply_report(&mut entries, key, seconds, duration, now)?;
        self.persist(&entries)
    }

    /// Write to a temp file, then rename, so a crash never leaves half a file.
    fn persist(&self, entries: &Entries) -> Result<(), String> {
        let text = serde_json::to_string_pretty(entries).map_err(|e| e.to_string())?;
        let tmp = self.file.with_extension("json.tmp");
        std::fs::write(&tmp, text).map_err(|e| format!("Cannot write {}: {}", tmp.display(), e))?;
        std::fs::rename(&tmp, &self.file).map_err(|e| format!("Cannot write {}: {}", self.file.display(), e))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    const DAY: u64 = 24 * 60 * 60;
    const NOW: u64 = 1_800_000_000;

    fn entries(items: &[(&str, f64, u64)]) -> Entries {
        items
            .iter()
            .map(|(k, s, t)| (k.to_string(), Entry { seconds: *s, updated_at: *t }))
            .collect()
    }

    fn keys(e: &Entries) -> Vec<&str> {
        let mut k: Vec<&str> = e.keys().map(String::as_str).collect();
        k.sort();
        k
    }

    #[test]
    fn prune_stale_table() {
        let mut e = entries(&[
            ("fresh", 10.0, NOW),
            ("89d", 10.0, NOW - 89 * DAY),
            ("90d-exact", 10.0, NOW - 90 * DAY),
            ("90d+1s", 10.0, NOW - 90 * DAY - 1),
            ("1y", 10.0, NOW - 365 * DAY),
            ("epoch", 10.0, 0),
            ("future", 10.0, NOW + DAY), // clock moved back: keep
        ]);
        prune_stale(&mut e, NOW);
        assert_eq!(keys(&e), ["89d", "90d-exact", "fresh", "future"]);
    }

    #[test]
    fn near_end_table() {
        let cases: &[(f64, Option<f64>, bool)] = &[
            (100.0, Some(600.0), false),
            (594.9, Some(600.0), false),
            (595.0, Some(600.0), true), // exactly 5 s left
            (599.0, Some(600.0), true),
            (600.0, Some(600.0), true),
            (2.0, Some(4.0), true), // shorter than the margin
            (595.0, None, false),
            (595.0, Some(f64::NAN), false),
            (595.0, Some(f64::INFINITY), false), // live / unknown length
            (0.0, Some(0.0), false),
        ];
        for (s, d, want) in cases {
            assert_eq!(is_near_end(*s, *d), *want, "seconds={s} duration={d:?}");
        }
    }

    #[test]
    fn report_stores_updates_and_removes_near_end() {
        let mut e = Entries::new();
        apply_report(&mut e, "a".into(), 120.5, Some(600.0), NOW).unwrap();
        assert_eq!(e["a"], Entry { seconds: 120.5, updated_at: NOW });

        apply_report(&mut e, "a".into(), 300.0, Some(600.0), NOW + 5).unwrap();
        assert_eq!(e["a"], Entry { seconds: 300.0, updated_at: NOW + 5 });

        apply_report(&mut e, "a".into(), 597.0, Some(600.0), NOW + 10).unwrap();
        assert!(!e.contains_key("a"));
    }

    #[test]
    fn report_prunes_other_stale_entries() {
        let mut e = entries(&[("old", 10.0, NOW - 100 * DAY), ("recent", 10.0, NOW - DAY)]);
        apply_report(&mut e, "new".into(), 1.0, None, NOW).unwrap();
        assert_eq!(keys(&e), ["new", "recent"]);
    }

    #[test]
    fn report_rejects_invalid_positions() {
        let mut e = Entries::new();
        for bad in [f64::NAN, f64::INFINITY, -1.0] {
            assert!(apply_report(&mut e, "a".into(), bad, None, NOW).is_err(), "{bad}");
        }
        assert!(e.is_empty());
    }

    #[test]
    fn store_round_trips_across_reload() {
        let tmp = TempDir::new().unwrap();
        let store = PlaybackStore::load(tmp.path(), NOW);
        store.report("/w/Café.mp4".into(), 42.0, Some(600.0), NOW).unwrap();
        store.report("/w/talk.m4a".into(), 7.5, None, NOW).unwrap();

        let reloaded = PlaybackStore::load(tmp.path(), NOW + DAY);
        assert_eq!(reloaded.get("/w/Café.mp4"), Some(42.0));
        assert_eq!(reloaded.get("/w/talk.m4a"), Some(7.5));
        assert_eq!(reloaded.get("/w/other.mp4"), None);
        assert!(!tmp.path().join("playback.json.tmp").exists());

        let raw: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(tmp.path().join(FILE_NAME)).unwrap()).unwrap();
        assert_eq!(raw["/w/Café.mp4"], serde_json::json!({ "seconds": 42.0, "updated_at": NOW }));
    }

    #[test]
    fn load_prunes_stale_and_survives_bad_files() {
        let tmp = TempDir::new().unwrap();
        let file = tmp.path().join(FILE_NAME);

        let stale = entries(&[("old", 10.0, NOW - 91 * DAY), ("kept", 20.0, NOW - DAY)]);
        std::fs::write(&file, serde_json::to_string(&stale).unwrap()).unwrap();
        let store = PlaybackStore::load(tmp.path(), NOW);
        assert_eq!(store.get("old"), None);
        assert_eq!(store.get("kept"), Some(20.0));

        for bad in ["", "{not json", "[]", r#"{"a": {"seconds": "x"}}"#] {
            std::fs::write(&file, bad).unwrap();
            let store = PlaybackStore::load(tmp.path(), NOW);
            assert_eq!(store.get("a"), None, "{bad:?}");
            store.report("b".into(), 1.0, None, NOW).unwrap(); // replaces the bad file
            assert_eq!(PlaybackStore::load(tmp.path(), NOW).get("b"), Some(1.0));
        }
    }

    #[test]
    fn missing_file_starts_empty() {
        let tmp = TempDir::new().unwrap();
        assert_eq!(PlaybackStore::load(tmp.path(), NOW).get("x"), None);
    }
}
