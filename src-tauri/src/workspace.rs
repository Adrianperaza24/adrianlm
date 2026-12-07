//! Workspace path guard (roadmap S3).
//!
//! Every Tauri command that touches the file system resolves its path through
//! [`WorkspaceState::resolve_in_root`]. A path is allowed only if, after
//! canonicalization, it lies under the open workspace root or under
//! `appDataDir`. The root is set only by Rust (`pick_directory`,
//! `restore_workspace`), never from a frontend argument.
//!
//! Paths are compared component-wise (`Path::starts_with`), so `/a/root2`
//! never matches `/a/root`. Canonicalization resolves symlinks, so a symlink
//! inside the root that points outside it is rejected.

use std::collections::HashSet;
use std::fmt;
use std::io;
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex, RwLock};

/// Workspace root, shared by every clone of `WorkspaceState`.
pub type SharedRoot = Arc<RwLock<Option<PathBuf>>>;

/// Rust-owned persistence file in `appDataDir`.
const WORKSPACE_FILE: &str = "workspace.json";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PathMode {
    /// Path must exist. Fully canonicalized, symlinks resolved.
    Existing,
    /// Path must exist. The parent is canonicalized; the final component is
    /// kept as is and not followed if it is a symlink. Used where the command
    /// acts on the entry itself (delete, rename source). The workspace root and
    /// appDataDir themselves are rejected.
    ExistingNoFollow,
    /// Path may or may not exist. The deepest existing ancestor is
    /// canonicalized; every missing component must be a plain name. If the
    /// target exists it is canonicalized, so a symlink there is followed and
    /// checked.
    New,
    /// As `New`, but a target outside the allowed roots is accepted once if it
    /// matches a grant recorded via [`WorkspaceState::add_write_grant`].
    GrantedWrite,
}

#[derive(Debug)]
pub enum PathError {
    NotAbsolute(PathBuf),
    InvalidName(String),
    NotFound(PathBuf),
    NotADirectory(PathBuf),
    OutsideRoot(PathBuf),
    /// The workspace root or appDataDir itself, where the entry would be modified.
    IsRoot(PathBuf),
    NoWorkspace,
    Io { path: PathBuf, msg: String },
    StatePoisoned,
}

impl fmt::Display for PathError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PathError::NotAbsolute(p) => write!(f, "Path must be absolute: \"{}\"", p.display()),
            PathError::InvalidName(n) => write!(f, "Invalid file or folder name: \"{}\"", n),
            PathError::NotFound(p) => write!(f, "Path does not exist: \"{}\"", p.display()),
            PathError::NotADirectory(p) => write!(f, "Not a folder: \"{}\"", p.display()),
            PathError::OutsideRoot(p) => write!(
                f,
                "Access denied: \"{}\" is outside the open workspace",
                p.display()
            ),
            PathError::IsRoot(p) => write!(
                f,
                "Not allowed on the workspace or app data folder itself: \"{}\"",
                p.display()
            ),
            PathError::NoWorkspace => write!(f, "No workspace folder is open"),
            PathError::Io { path, msg } => write!(f, "Cannot access \"{}\": {}", path.display(), msg),
            PathError::StatePoisoned => write!(f, "Workspace state is unavailable"),
        }
    }
}

impl std::error::Error for PathError {}

impl From<PathError> for String {
    fn from(e: PathError) -> String {
        e.to_string()
    }
}

fn io_err(path: &Path, e: io::Error) -> PathError {
    if e.kind() == io::ErrorKind::NotFound {
        PathError::NotFound(path.to_path_buf())
    } else {
        PathError::Io { path: path.to_path_buf(), msg: e.to_string() }
    }
}

/// A single file or folder name: not empty, not `.` or `..`, no separator.
pub fn validate_name(name: &str) -> Result<(), PathError> {
    if name.is_empty()
        || name == "."
        || name == ".."
        || name.contains('/')
        || name.contains('\\')
        || name.contains('\0')
    {
        return Err(PathError::InvalidName(name.to_string()));
    }
    Ok(())
}

fn final_name(path: &Path) -> Result<&std::ffi::OsStr, PathError> {
    let name = path
        .file_name()
        .ok_or_else(|| PathError::InvalidName(path.display().to_string()))?;
    validate_name(&name.to_string_lossy())?;
    Ok(name)
}

fn canonicalize_existing(path: &Path) -> Result<PathBuf, PathError> {
    std::fs::canonicalize(path).map_err(|e| io_err(path, e))
}

fn canonicalize_no_follow(path: &Path) -> Result<PathBuf, PathError> {
    let name = final_name(path)?;
    let parent = path.parent().ok_or_else(|| PathError::NotFound(path.to_path_buf()))?;
    let resolved = canonicalize_existing(parent)?.join(name);
    std::fs::symlink_metadata(&resolved).map_err(|e| io_err(&resolved, e))?;
    Ok(resolved)
}

fn canonicalize_new(path: &Path) -> Result<PathBuf, PathError> {
    final_name(path)?;
    if std::fs::symlink_metadata(path).is_ok() {
        // Existing entry (or symlink): resolve fully. A dangling link fails here.
        return canonicalize_existing(path);
    }
    for ancestor in path.ancestors().skip(1) {
        if std::fs::symlink_metadata(ancestor).is_err() {
            continue;
        }
        let mut out = canonicalize_existing(ancestor)?;
        let tail = path
            .strip_prefix(ancestor)
            .map_err(|_| PathError::InvalidName(path.display().to_string()))?;
        for c in tail.components() {
            match c {
                Component::Normal(n) => {
                    validate_name(&n.to_string_lossy())?;
                    out.push(n);
                }
                _ => return Err(PathError::InvalidName(path.display().to_string())),
            }
        }
        return Ok(out);
    }
    Err(PathError::NotFound(path.to_path_buf()))
}

/// Cloning is cheap and yields a handle to the same state: the root and the
/// write grants are shared, so the media server (S2) sees root changes made by
/// `pick_directory` / `restore_workspace`.
#[derive(Clone)]
pub struct WorkspaceState {
    root: SharedRoot,
    /// Canonical `appDataDir`.
    app_data_dir: PathBuf,
    /// Canonical paths chosen in the save dialog, each usable for one write.
    grants: Arc<Mutex<HashSet<PathBuf>>>,
}

impl WorkspaceState {
    /// `app_data_dir` must exist.
    pub fn new(app_data_dir: &Path) -> Result<Self, PathError> {
        Ok(Self {
            root: Arc::new(RwLock::new(None)),
            app_data_dir: canonicalize_existing(app_data_dir)?,
            grants: Arc::new(Mutex::new(HashSet::new())),
        })
    }

    pub fn root(&self) -> Result<Option<PathBuf>, PathError> {
        Ok(self.root.read().map_err(|_| PathError::StatePoisoned)?.clone())
    }

    pub fn require_root(&self) -> Result<PathBuf, PathError> {
        self.root()?.ok_or(PathError::NoWorkspace)
    }

    /// Canonicalizes `path`, requires a directory, and makes it the root.
    /// Only called from Rust-side folder selection or restore.
    pub fn set_root(&self, path: &Path) -> Result<PathBuf, PathError> {
        if !path.is_absolute() {
            return Err(PathError::NotAbsolute(path.to_path_buf()));
        }
        let canonical = canonicalize_existing(path)?;
        if !canonical.is_dir() {
            return Err(PathError::NotADirectory(canonical));
        }
        *self.root.write().map_err(|_| PathError::StatePoisoned)? = Some(canonical.clone());
        Ok(canonical)
    }

    /// Writes the current root to `appDataDir/workspace.json`.
    pub fn persist_root(&self) -> Result<(), PathError> {
        let root = self.require_root()?;
        let file = self.app_data_dir.join(WORKSPACE_FILE);
        let json = serde_json::json!({ "root": root.to_string_lossy() });
        let text = serde_json::to_string_pretty(&json)
            .map_err(|e| PathError::Io { path: file.clone(), msg: e.to_string() })?;
        std::fs::write(&file, text).map_err(|e| io_err(&file, e))
    }

    /// Reads `workspace.json` and sets the root if the folder still exists.
    pub fn restore_root(&self) -> Option<PathBuf> {
        let file = self.app_data_dir.join(WORKSPACE_FILE);
        let raw = std::fs::read_to_string(file).ok()?;
        let value: serde_json::Value = serde_json::from_str(&raw).ok()?;
        let root = value.get("root")?.as_str()?;
        self.set_root(Path::new(root)).ok()
    }

    /// Records a save-dialog path as a one-shot write grant.
    pub fn add_write_grant(&self, path: &Path) -> Result<PathBuf, PathError> {
        check_raw(path, false)?;
        let resolved = canonicalize_new(path)?;
        self.grants
            .lock()
            .map_err(|_| PathError::StatePoisoned)?
            .insert(resolved.clone());
        Ok(resolved)
    }

    fn take_grant(&self, resolved: &Path) -> Result<bool, PathError> {
        Ok(self
            .grants
            .lock()
            .map_err(|_| PathError::StatePoisoned)?
            .remove(resolved))
    }

    /// Allowed roots: workspace root (if open) and `appDataDir`.
    fn is_allowed(&self, resolved: &Path) -> Result<bool, PathError> {
        if resolved.starts_with(&self.app_data_dir) {
            return Ok(true);
        }
        Ok(self.root()?.is_some_and(|r| resolved.starts_with(r)))
    }

    fn is_allowed_root(&self, resolved: &Path) -> Result<bool, PathError> {
        Ok(resolved == self.app_data_dir || self.root()?.is_some_and(|r| resolved == r))
    }

    /// Resolves `path` per `mode` and checks it against the allowed roots.
    /// Returns the canonical path the command must use.
    pub fn resolve_in_root(&self, path: impl AsRef<Path>, mode: PathMode) -> Result<PathBuf, PathError> {
        let path = path.as_ref();
        check_raw(path, mode == PathMode::Existing)?;

        let resolved = match mode {
            PathMode::Existing => canonicalize_existing(path)?,
            PathMode::ExistingNoFollow => canonicalize_no_follow(path)?,
            PathMode::New | PathMode::GrantedWrite => canonicalize_new(path)?,
        };

        if mode == PathMode::ExistingNoFollow && self.is_allowed_root(&resolved)? {
            return Err(PathError::IsRoot(resolved));
        }

        // Extension point: further policy checks on `resolved` (e.g. the L4
        // LLM deny-list) belong here, keyed by an additional purpose argument.

        if self.is_allowed(&resolved)? {
            if mode == PathMode::GrantedWrite {
                self.take_grant(&resolved)?;
            }
            return Ok(resolved);
        }
        if mode == PathMode::GrantedWrite && self.take_grant(&resolved)? {
            return Ok(resolved);
        }
        Err(PathError::OutsideRoot(resolved))
    }
}

/// Sensitive-file deny-list (roadmap §4): entries never offered to search
/// (M2), LLM context attach (L4), model-cited links (L8) or `@`-mentions (L9).
///
/// Matched on a single path component, case-insensitively:
/// files `.env*`, `*.pem`, `*.key`, `id_*`; folders `.ssh/`, `.git/`,
/// `.adrianlm/`. A denied folder hides everything below it.
pub fn is_denied_name(name: &str, is_dir: bool) -> bool {
    let n = name.to_lowercase();
    if is_dir {
        matches!(n.as_str(), ".ssh" | ".git" | ".adrianlm")
    } else {
        n.starts_with(".env") || n.ends_with(".pem") || n.ends_with(".key") || n.starts_with("id_")
    }
}

/// Rejects relative paths, and `..` components unless the mode resolves them
/// by full canonicalization.
fn check_raw(path: &Path, allow_parent_dir: bool) -> Result<(), PathError> {
    if !path.is_absolute() {
        return Err(PathError::NotAbsolute(path.to_path_buf()));
    }
    if !allow_parent_dir && path.components().any(|c| matches!(c, Component::ParentDir)) {
        return Err(PathError::InvalidName(path.display().to_string()));
    }
    Ok(())
}

/// Test workspace for other modules: `base/{root, appdata}` with `root` set
/// as the workspace. Returns (guard, canonical root, state).
#[cfg(test)]
pub(crate) fn test_workspace() -> (tempfile::TempDir, PathBuf, WorkspaceState) {
    let tmp = tempfile::TempDir::new().unwrap();
    let base = std::fs::canonicalize(tmp.path()).unwrap();
    let (root, app_data) = (base.join("root"), base.join("appdata"));
    std::fs::create_dir_all(&root).unwrap();
    std::fs::create_dir_all(&app_data).unwrap();
    let ws = WorkspaceState::new(&app_data).unwrap();
    ws.set_root(&root).unwrap();
    (tmp, root, ws)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::os::unix::fs::symlink;
    use tempfile::TempDir;

    struct Fixture {
        _tmp: TempDir,
        base: PathBuf,
        root: PathBuf,
        outside: PathBuf,
        app_data: PathBuf,
        ws: WorkspaceState,
    }

    /// base/{root, root2, outside, appdata}; root is set as the workspace.
    fn fixture(set_root: bool) -> Fixture {
        let tmp = TempDir::new().unwrap();
        let base = tmp.path().to_path_buf();
        let root = base.join("root");
        let outside = base.join("outside");
        let app_data = base.join("appdata");
        for d in [&root, &outside, &app_data, &base.join("root2")] {
            fs::create_dir_all(d).unwrap();
        }
        fs::write(root.join("note.md"), "x").unwrap();
        fs::write(outside.join("secret.txt"), "s").unwrap();
        fs::write(base.join("root2").join("file.md"), "x").unwrap();
        fs::write(app_data.join("settings.json"), "{}").unwrap();
        let ws = WorkspaceState::new(&app_data).unwrap();
        if set_root {
            ws.set_root(&root).unwrap();
        }
        Fixture { _tmp: tmp, base, root, outside, app_data, ws }
    }

    fn is_outside(r: Result<PathBuf, PathError>) -> bool {
        matches!(r, Err(PathError::OutsideRoot(_)))
    }

    #[test]
    fn existing_inside_root_accepted() {
        let f = fixture(true);
        let p = f.ws.resolve_in_root(f.root.join("note.md"), PathMode::Existing).unwrap();
        assert!(p.ends_with("root/note.md"));
    }

    #[test]
    fn parent_dir_traversal_rejected() {
        let f = fixture(true);
        let p = f.root.join("../outside/secret.txt");
        assert!(is_outside(f.ws.resolve_in_root(&p, PathMode::Existing)));
        assert!(f.ws.resolve_in_root(&p, PathMode::New).is_err());
        assert!(f.ws.resolve_in_root(&p, PathMode::ExistingNoFollow).is_err());
        assert!(f.ws.resolve_in_root(f.root.join("../outside/new.md"), PathMode::GrantedWrite).is_err());
    }

    #[test]
    fn relative_path_rejected() {
        let f = fixture(true);
        let r = f.ws.resolve_in_root("note.md", PathMode::Existing);
        assert!(matches!(r, Err(PathError::NotAbsolute(_))));
    }

    #[test]
    fn symlink_escaping_root_rejected() {
        let f = fixture(true);
        symlink(&f.outside, f.root.join("link_dir")).unwrap();
        symlink(f.outside.join("secret.txt"), f.root.join("link_file")).unwrap();

        assert!(is_outside(f.ws.resolve_in_root(f.root.join("link_dir/secret.txt"), PathMode::Existing)));
        assert!(is_outside(f.ws.resolve_in_root(f.root.join("link_file"), PathMode::Existing)));
        // Writing through the link (new file or existing link target) is rejected too.
        assert!(is_outside(f.ws.resolve_in_root(f.root.join("link_dir/new.md"), PathMode::New)));
        assert!(is_outside(f.ws.resolve_in_root(f.root.join("link_file"), PathMode::New)));
    }

    #[test]
    fn no_follow_acts_on_link_itself() {
        let f = fixture(true);
        let link = f.root.join("link_dir");
        symlink(&f.outside, &link).unwrap();
        let p = f.ws.resolve_in_root(&link, PathMode::ExistingNoFollow).unwrap();
        assert!(p.ends_with("root/link_dir"));
        assert!(fs::symlink_metadata(&p).unwrap().file_type().is_symlink());
    }

    #[test]
    fn no_follow_rejects_root_itself() {
        let f = fixture(true);
        let is_root = |r| matches!(r, Err(PathError::IsRoot(_)));
        assert!(is_root(f.ws.resolve_in_root(&f.root, PathMode::ExistingNoFollow)));
        assert!(is_root(f.ws.resolve_in_root(&f.app_data, PathMode::ExistingNoFollow)));
        // Entries inside stay allowed.
        assert!(f.ws.resolve_in_root(f.root.join("note.md"), PathMode::ExistingNoFollow).is_ok());
    }

    #[test]
    fn sibling_prefix_rejected() {
        let f = fixture(true);
        let p = f.base.join("root2/file.md");
        assert!(is_outside(f.ws.resolve_in_root(&p, PathMode::Existing)));
        assert!(is_outside(f.ws.resolve_in_root(f.base.join("root2/new.md"), PathMode::New)));
    }

    #[test]
    fn new_file_in_valid_parent_accepted() {
        let f = fixture(true);
        let p = f.ws.resolve_in_root(f.root.join("new.md"), PathMode::New).unwrap();
        assert!(p.ends_with("root/new.md"));
        // Missing intermediate folders are allowed if every part is a plain name.
        let p = f.ws.resolve_in_root(f.root.join("a/b/new.md"), PathMode::New).unwrap();
        assert!(p.ends_with("root/a/b/new.md"));
    }

    #[test]
    fn invalid_new_names_rejected() {
        let f = fixture(true);
        for bad in ["", ".", "..", "a/b", "a\\b"] {
            assert!(matches!(validate_name(bad), Err(PathError::InvalidName(_))), "{bad:?}");
        }
        assert!(validate_name("ok name.md").is_ok());
        assert!(f.ws.resolve_in_root(f.root.join(".."), PathMode::New).is_err());
        assert!(f.ws.resolve_in_root(f.root.join("sub/../x.md"), PathMode::New).is_err());
    }

    #[test]
    fn app_data_dir_accepted() {
        let f = fixture(true);
        assert!(f.ws.resolve_in_root(f.app_data.join("settings.json"), PathMode::Existing).is_ok());
        assert!(f.ws.resolve_in_root(f.app_data.join("layout.json"), PathMode::New).is_ok());
    }

    #[test]
    fn one_shot_grant_used_once() {
        let f = fixture(true);
        let target = f.outside.join("export.md");
        assert!(is_outside(f.ws.resolve_in_root(&target, PathMode::GrantedWrite)));

        f.ws.add_write_grant(&target).unwrap();
        // A grant does not widen non-write modes.
        assert!(is_outside(f.ws.resolve_in_root(&target, PathMode::New)));
        assert!(f.ws.resolve_in_root(&target, PathMode::GrantedWrite).is_ok());
        assert!(is_outside(f.ws.resolve_in_root(&target, PathMode::GrantedWrite)));
    }

    #[test]
    fn no_root_rejects_everything_but_app_data() {
        let f = fixture(false);
        assert!(f.ws.root().unwrap().is_none());
        assert!(is_outside(f.ws.resolve_in_root(f.root.join("note.md"), PathMode::Existing)));
        assert!(is_outside(f.ws.resolve_in_root(f.root.join("new.md"), PathMode::New)));
        assert!(f.ws.resolve_in_root(f.app_data.join("settings.json"), PathMode::Existing).is_ok());
        assert!(matches!(f.ws.require_root(), Err(PathError::NoWorkspace)));
    }

    #[test]
    fn set_root_rejects_file_and_relative() {
        let f = fixture(false);
        assert!(matches!(f.ws.set_root(&f.root.join("note.md")), Err(PathError::NotADirectory(_))));
        assert!(matches!(f.ws.set_root(Path::new("root")), Err(PathError::NotAbsolute(_))));
    }

    #[test]
    fn deny_list_table() {
        let denied_files = [
            ".env", ".env.local", ".ENV.production", "cert.pem", "CERT.PEM", "server.key",
            "id_rsa", "id_ed25519.pub", "ID_RSA",
        ];
        for n in denied_files {
            assert!(is_denied_name(n, false), "{n}");
        }
        let allowed_files = [
            "notes.md", "env.md", "my.env.md", "keys.md", "key", "pem", "lecture.mp4",
            "video_id_1.mp4", ".gitignore", "Café.md",
        ];
        for n in allowed_files {
            assert!(!is_denied_name(n, false), "{n}");
        }
        for n in [".ssh", ".git", ".adrianlm", ".GIT"] {
            assert!(is_denied_name(n, true), "{n}");
        }
        for n in ["git", "ssh", "adrianlm", "node_modules", ".github", "src"] {
            assert!(!is_denied_name(n, true), "{n}");
        }
    }

    #[test]
    fn persist_and_restore_round_trip() {
        let f = fixture(true);
        f.ws.persist_root().unwrap();

        let fresh = WorkspaceState::new(&f.app_data).unwrap();
        let restored = fresh.restore_root().unwrap();
        assert_eq!(restored, f.ws.require_root().unwrap());

        fs::remove_dir_all(&f.root).unwrap();
        let gone = WorkspaceState::new(&f.app_data).unwrap();
        assert!(gone.restore_root().is_none());
        assert!(gone.root().unwrap().is_none());
    }
}
