//! Course model (roadmap §4). A course is the nearest folder, from a path up to
//! the workspace root, that contains a `.adrianlm/` marker folder; without one
//! the workspace root is the course (its marker is created on first chat /
//! whiteboard). `.adrianlm/` holds `chats/` and `whiteboard.excalidraw`.
//!
//! Plain functions over `WorkspaceState` so L7 (course chats) can reuse them;
//! the Tauri commands in `commands.rs` are thin wrappers.

use std::io::Write;
use std::path::{Path, PathBuf};

use crate::workspace::{PathMode, WorkspaceState};

pub const MARKER_DIR: &str = ".adrianlm";
pub const WHITEBOARD_FILE: &str = "whiteboard.excalidraw";

/// Minimal valid Excalidraw scene (dark background matches Catppuccin Mocha base).
pub fn empty_scene_json() -> String {
    let scene = serde_json::json!({
        "type": "excalidraw",
        "version": 2,
        "source": "adrianlm",
        "elements": [],
        "appState": { "viewBackgroundColor": "#1e1e2e" },
        "files": {}
    });
    serde_json::to_string_pretty(&scene).expect("static JSON serializes")
}

/// Canonical workspace root and the canonical folder for `path` (a file maps
/// to its parent). Only the workspace root counts: appDataDir is rejected.
fn folder_in_workspace(ws: &WorkspaceState, path: &Path) -> Result<(PathBuf, PathBuf), String> {
    let root = ws.require_root()?;
    let resolved = ws.resolve_in_root(path, PathMode::Existing)?;
    if !resolved.starts_with(&root) {
        return Err(format!("\"{}\" is not inside the workspace folder", path.display()));
    }
    let folder = if resolved.is_dir() {
        resolved
    } else {
        resolved
            .parent()
            .map(Path::to_path_buf)
            .ok_or_else(|| format!("\"{}\" has no parent folder", path.display()))?
    };
    Ok((root, folder))
}

/// Course facts about one folder, for the explorer badge.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CourseMarks {
    pub has_whiteboard: bool,
}

/// `Some` when `dir` itself is marked as a course. No path guard: callers
/// pass folders they already resolved inside the workspace.
pub fn marks(dir: &Path) -> Option<CourseMarks> {
    let marker = dir.join(MARKER_DIR);
    marker.is_dir().then(|| CourseMarks {
        has_whiteboard: marker.join(WHITEBOARD_FILE).is_file(),
    })
}

/// `marks` for a folder in the workspace (guarded).
pub fn course_status(ws: &WorkspaceState, folder: &Path) -> Result<Option<CourseMarks>, String> {
    let (_, dir) = folder_in_workspace(ws, folder)?;
    Ok(marks(&dir))
}

fn has_marker(dir: &Path) -> bool {
    dir.join(MARKER_DIR).is_dir()
}

/// Creates `<course>/.adrianlm/` if missing and returns it. Guarded, so a
/// marker that is a symlink out of the workspace is refused.
pub(crate) fn ensure_marker(ws: &WorkspaceState, course: &Path) -> Result<PathBuf, String> {
    let marker = ws.resolve_in_root(course.join(MARKER_DIR), PathMode::New)?;
    std::fs::create_dir_all(&marker)
        .map_err(|e| format!("Cannot create course folder \"{}\": {}", marker.display(), e))?;
    Ok(marker)
}

/// The course `path` (file or folder) belongs to: the nearest ancestor with a
/// `.adrianlm/` marker, else the workspace root. Creates nothing.
pub fn resolve_course(ws: &WorkspaceState, path: &Path) -> Result<PathBuf, String> {
    let (root, folder) = folder_in_workspace(ws, path)?;
    for dir in folder.ancestors() {
        if has_marker(dir) {
            return Ok(dir.to_path_buf());
        }
        if dir == root {
            break;
        }
    }
    Ok(root)
}

/// "Mark as course": creates `<folder>/.adrianlm/`. Idempotent.
pub fn mark_course(ws: &WorkspaceState, folder: &Path) -> Result<PathBuf, String> {
    let (_, dir) = folder_in_workspace(ws, folder)?;
    let resolved = ws.resolve_in_root(folder, PathMode::Existing)?;
    if resolved != dir {
        return Err(format!("\"{}\" is not a folder", folder.display()));
    }
    ensure_marker(ws, &dir)?;
    Ok(dir)
}

/// "Open course whiteboard": the whiteboard of the course `folder` belongs to
/// (see `resolve_course`). Creates the marker and an empty scene on first use;
/// an existing whiteboard is never overwritten. Returns the whiteboard path.
pub fn ensure_course_whiteboard(ws: &WorkspaceState, folder: &Path) -> Result<PathBuf, String> {
    let course = resolve_course(ws, folder)?;
    let marker = ensure_marker(ws, &course)?;
    let whiteboard = ws.resolve_in_root(marker.join(WHITEBOARD_FILE), PathMode::New)?;
    match std::fs::OpenOptions::new().write(true).create_new(true).open(&whiteboard) {
        Ok(mut file) => file
            .write_all(empty_scene_json().as_bytes())
            .map_err(|e| format!("Cannot write \"{}\": {}", whiteboard.display(), e))?,
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
            if !whiteboard.is_file() {
                return Err(format!("\"{}\" exists but is not a file", whiteboard.display()));
            }
        }
        Err(e) => return Err(format!("Cannot create \"{}\": {}", whiteboard.display(), e)),
    }
    Ok(whiteboard)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::os::unix::fs::symlink;
    use tempfile::TempDir;

    struct Fixture {
        _tmp: TempDir,
        root: PathBuf,
        outside: PathBuf,
        app_data: PathBuf,
        ws: WorkspaceState,
    }

    /// base/{root/{a/b, notes.md}, outside, appdata}; root is the workspace.
    fn fixture() -> Fixture {
        let tmp = TempDir::new().unwrap();
        let base = fs::canonicalize(tmp.path()).unwrap();
        let (root, outside, app_data) = (base.join("root"), base.join("outside"), base.join("appdata"));
        for d in [&root.join("a/b"), &outside, &app_data] {
            fs::create_dir_all(d).unwrap();
        }
        fs::write(root.join("a/b/lecture.md"), "x").unwrap();
        let ws = WorkspaceState::new(&app_data).unwrap();
        ws.set_root(&root).unwrap();
        Fixture { _tmp: tmp, root, outside, app_data, ws }
    }

    #[test]
    fn unmarked_workspace_root_is_the_course() {
        let f = fixture();
        assert_eq!(resolve_course(&f.ws, &f.root.join("a/b/lecture.md")).unwrap(), f.root);
        assert_eq!(resolve_course(&f.ws, &f.root).unwrap(), f.root);
        assert!(!f.root.join(MARKER_DIR).exists(), "resolve creates nothing");
    }

    #[test]
    fn nearest_marked_ancestor_wins() {
        let f = fixture();
        mark_course(&f.ws, &f.root).unwrap();
        mark_course(&f.ws, &f.root.join("a")).unwrap();
        assert_eq!(resolve_course(&f.ws, &f.root.join("a/b/lecture.md")).unwrap(), f.root.join("a"));
        assert_eq!(resolve_course(&f.ws, &f.root.join("a")).unwrap(), f.root.join("a"));
        fs::create_dir(f.root.join("c")).unwrap();
        assert_eq!(resolve_course(&f.ws, &f.root.join("c")).unwrap(), f.root);
    }

    #[test]
    fn mark_course_creates_marker_and_is_idempotent() {
        let f = fixture();
        let a = f.root.join("a");
        assert_eq!(mark_course(&f.ws, &a).unwrap(), a);
        assert!(a.join(MARKER_DIR).is_dir());
        fs::write(a.join(MARKER_DIR).join("keep"), "x").unwrap();
        mark_course(&f.ws, &a).unwrap();
        assert!(a.join(MARKER_DIR).join("keep").exists());
    }

    #[test]
    fn mark_course_rejects_files_and_paths_outside_the_workspace() {
        let f = fixture();
        assert!(mark_course(&f.ws, &f.root.join("a/b/lecture.md")).is_err());
        assert!(mark_course(&f.ws, &f.outside).is_err());
        assert!(mark_course(&f.ws, &f.app_data).is_err(), "appDataDir is not a workspace");
        assert!(mark_course(&f.ws, &f.root.join("missing")).is_err());
        assert!(!f.outside.join(MARKER_DIR).exists());
        assert!(!f.app_data.join(MARKER_DIR).exists());
    }

    #[test]
    fn whiteboard_is_created_on_first_open_and_reopened_after() {
        let f = fixture();
        let wb = ensure_course_whiteboard(&f.ws, &f.root.join("a/b")).unwrap();
        assert_eq!(wb, f.root.join(MARKER_DIR).join(WHITEBOARD_FILE), "unmarked → workspace root course");
        let scene: serde_json::Value = serde_json::from_str(&fs::read_to_string(&wb).unwrap()).unwrap();
        assert_eq!(scene["type"], "excalidraw");
        assert_eq!(scene["elements"], serde_json::json!([]));

        fs::write(&wb, "{\"edited\":true}").unwrap();
        assert_eq!(ensure_course_whiteboard(&f.ws, &f.root).unwrap(), wb);
        assert_eq!(fs::read_to_string(&wb).unwrap(), "{\"edited\":true}", "never overwritten");
    }

    #[test]
    fn whiteboard_belongs_to_the_marked_course() {
        let f = fixture();
        mark_course(&f.ws, &f.root.join("a")).unwrap();
        let wb = ensure_course_whiteboard(&f.ws, &f.root.join("a/b")).unwrap();
        assert_eq!(wb, f.root.join("a").join(MARKER_DIR).join(WHITEBOARD_FILE));
        assert!(!f.root.join(MARKER_DIR).exists(), "root not marked by a sub-course");
    }

    #[test]
    fn marker_symlinked_out_of_the_workspace_is_refused() {
        let f = fixture();
        symlink(&f.outside, f.root.join(MARKER_DIR)).unwrap();
        assert!(ensure_course_whiteboard(&f.ws, &f.root).is_err());
        assert!(!f.outside.join(WHITEBOARD_FILE).exists());
    }

    #[test]
    fn whiteboard_that_is_a_folder_is_an_error() {
        let f = fixture();
        fs::create_dir_all(f.root.join(MARKER_DIR).join(WHITEBOARD_FILE)).unwrap();
        assert!(ensure_course_whiteboard(&f.ws, &f.root).is_err());
    }

    #[test]
    fn course_status_reports_marker_and_whiteboard() {
        let f = fixture();
        let a = f.root.join("a");
        assert_eq!(course_status(&f.ws, &a).unwrap(), None);
        mark_course(&f.ws, &a).unwrap();
        assert_eq!(course_status(&f.ws, &a).unwrap(), Some(CourseMarks { has_whiteboard: false }));
        ensure_course_whiteboard(&f.ws, &a).unwrap();
        assert_eq!(course_status(&f.ws, &a).unwrap(), Some(CourseMarks { has_whiteboard: true }));
        assert_eq!(course_status(&f.ws, &f.root.join("a/b")).unwrap(), None, "only the marked folder itself");
        assert!(course_status(&f.ws, &f.outside).is_err());
    }

    #[test]
    fn no_workspace_is_an_error() {
        let tmp = TempDir::new().unwrap();
        let ws = WorkspaceState::new(tmp.path()).unwrap();
        assert!(resolve_course(&ws, tmp.path()).is_err());
        assert!(ensure_course_whiteboard(&ws, tmp.path()).is_err());
    }
}
