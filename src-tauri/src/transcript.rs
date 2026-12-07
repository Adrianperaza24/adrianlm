//! Companion transcript files: `<dir>/<stem>.transcription.json` next to a
//! media file. Plain functions over `WorkspaceState`; the Tauri commands in
//! `commands.rs` are thin wrappers.

use std::path::{Path, PathBuf};

use crate::workspace::{PathMode, WorkspaceState};

/// "/foo/lecture.mp4" → "/foo/lecture.transcription.json". No guard.
pub fn transcript_path_for(media: &Path) -> Result<PathBuf, String> {
    let stem = media
        .file_stem()
        .ok_or_else(|| format!("No file name in \"{}\"", media.display()))?
        .to_string_lossy();
    Ok(media.with_file_name(format!("{}.transcription.json", stem)))
}

/// Guarded transcript path for an existing media file (the transcript itself
/// need not exist yet).
pub fn transcript_path(ws: &WorkspaceState, media: &Path) -> Result<PathBuf, String> {
    let media = ws.resolve_in_root(media, PathMode::Existing)?;
    Ok(ws.resolve_in_root(transcript_path_for(&media)?, PathMode::New)?)
}

pub fn read_transcript(ws: &WorkspaceState, media: &Path) -> Result<serde_json::Value, String> {
    let media = ws.resolve_in_root(media, PathMode::Existing)?;
    let out_path = ws.resolve_in_root(transcript_path_for(&media)?, PathMode::Existing)?;
    let raw = std::fs::read_to_string(&out_path)
        .map_err(|e| format!("Cannot read {}: {}", out_path.display(), e))?;
    serde_json::from_str(&raw).map_err(|e| e.to_string())
}

/// Writes (overwrites) the transcript, pretty-printed.
pub fn save_transcript(ws: &WorkspaceState, media: &Path, data: &serde_json::Value) -> Result<(), String> {
    let out_path = transcript_path(ws, media)?;
    let pretty = serde_json::to_string_pretty(data).map_err(|e| e.to_string())?;
    std::fs::write(&out_path, pretty).map_err(|e| format!("Cannot write {}: {}", out_path.display(), e))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workspace::test_workspace;
    use serde_json::json;
    use std::fs;

    #[test]
    fn path_derivation() {
        let p = |s: &str| transcript_path_for(Path::new(s)).unwrap();
        assert_eq!(p("/w/lecture.mp4"), Path::new("/w/lecture.transcription.json"));
        assert_eq!(p("/w/Week 1/talk.final.m4a"), Path::new("/w/Week 1/talk.final.transcription.json"));
        assert_eq!(p("/w/noext"), Path::new("/w/noext.transcription.json"));
        assert!(transcript_path_for(Path::new("/")).is_err());
    }

    #[test]
    fn guarded_path_needs_existing_media_in_the_workspace() {
        let (tmp, root, ws) = test_workspace();
        fs::write(root.join("lecture.mp4"), "").unwrap();
        assert_eq!(
            transcript_path(&ws, &root.join("lecture.mp4")).unwrap(),
            root.join("lecture.transcription.json")
        );
        assert!(transcript_path(&ws, &root.join("missing.mp4")).is_err());
        let outside = tmp.path().join("outside.mp4");
        fs::write(&outside, "").unwrap();
        assert!(transcript_path(&ws, &outside).is_err());
    }

    #[test]
    fn save_then_read_round_trips_and_save_overwrites() {
        let (_tmp, root, ws) = test_workspace();
        let media = root.join("lecture.mp4");
        fs::write(&media, "").unwrap();
        assert!(read_transcript(&ws, &media).is_err(), "no transcript yet");

        let data = json!({ "segments": [{ "start": 0.0, "end": 1.5, "text": "Hola" }], "language": "es" });
        save_transcript(&ws, &media, &data).unwrap();
        assert_eq!(read_transcript(&ws, &media).unwrap(), data);

        let edited = json!({ "segments": [], "language": "es" });
        save_transcript(&ws, &media, &edited).unwrap();
        assert_eq!(read_transcript(&ws, &media).unwrap(), edited);
    }

    #[test]
    fn corrupt_transcript_is_an_error() {
        let (_tmp, root, ws) = test_workspace();
        fs::write(root.join("a.mp3"), "").unwrap();
        fs::write(root.join("a.transcription.json"), "{not json").unwrap();
        assert!(read_transcript(&ws, &root.join("a.mp3")).is_err());
    }
}
