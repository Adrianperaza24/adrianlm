//! Workspace file listing for filename search (roadmap M2).
//!
//! Walks the guarded workspace root and returns every file and folder except:
//! - the §4 sensitive-file deny-list (`workspace::is_denied_name`);
//! - `node_modules/` and any other dot-folder (`.cache/`, `.venv/`, …);
//! - symlinks, which may point outside the root.
//!
//! Skipped folders are not descended into. The listing stops at `cap`
//! entries and reports `truncated`. Fuzzy ranking happens in the frontend.

use serde::Serialize;
use std::path::Path;
use walkdir::WalkDir;

use crate::workspace::is_denied_name;

pub const MAX_ENTRIES: usize = 50_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum EntryKind {
    File,
    Dir,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct IndexEntry {
    /// Relative to the workspace root, `/`-separated.
    pub rel_path: String,
    pub name: String,
    pub kind: EntryKind,
}

#[derive(Debug, Serialize)]
pub struct FileList {
    pub entries: Vec<IndexEntry>,
    pub truncated: bool,
}

fn is_skipped_dir(name: &str) -> bool {
    name.starts_with('.') || name == "node_modules" || is_denied_name(name, true)
}

/// Lists `root` (canonical, guarded by the caller) up to `cap` entries,
/// in a stable order (sorted by name within each folder).
pub fn list_files(root: &Path, cap: usize) -> FileList {
    let mut entries = Vec::new();
    let mut truncated = false;

    let walker = WalkDir::new(root)
        .min_depth(1)
        .follow_links(false)
        .sort_by_file_name()
        .into_iter()
        .filter_entry(|e| {
            let name = e.file_name().to_string_lossy();
            if e.file_type().is_dir() {
                !is_skipped_dir(&name)
            } else {
                !e.file_type().is_symlink() && !is_denied_name(&name, false)
            }
        });

    for entry in walker {
        // Unreadable folders and races with deletion are skipped, not fatal.
        let Ok(entry) = entry else { continue };
        let Ok(rel) = entry.path().strip_prefix(root) else { continue };
        if entries.len() == cap {
            truncated = true;
            break;
        }
        let rel_path = rel
            .components()
            .map(|c| c.as_os_str().to_string_lossy())
            .collect::<Vec<_>>()
            .join("/");
        entries.push(IndexEntry {
            rel_path,
            name: entry.file_name().to_string_lossy().into_owned(),
            kind: if entry.file_type().is_dir() { EntryKind::Dir } else { EntryKind::File },
        });
    }

    FileList { entries, truncated }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::TempDir;

    fn touch(root: &Path, rel: &str) {
        let p = root.join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, "x").unwrap();
    }

    fn paths(list: &FileList) -> Vec<&str> {
        list.entries.iter().map(|e| e.rel_path.as_str()).collect()
    }

    #[test]
    fn deny_list_and_skipped_folders_excluded() {
        let tmp = TempDir::new().unwrap();
        let r = tmp.path();
        for f in [
            // listed
            "notes.md",
            "Café.md",
            ".gitignore",
            "env.md",
            "keys.md",
            "course/lecture 1.mp4",
            "course/sub/talk.m4a",
            // deny-list files, at any depth
            ".env",
            ".env.local",
            "course/.env",
            "cert.pem",
            "course/sub/SERVER.KEY",
            "id_rsa",
            "course/id_ed25519.pub",
            // deny-list folders
            ".ssh/config",
            ".git/HEAD",
            "course/.adrianlm/whiteboard.excalidraw",
            // other skipped folders
            "node_modules/pkg/index.js",
            "course/node_modules/x.md",
            ".venv/lib/a.py",
            ".obsidian/workspace.json",
        ] {
            touch(r, f);
        }

        let list = list_files(r, MAX_ENTRIES);

        assert!(!list.truncated);
        assert_eq!(
            paths(&list),
            [
                ".gitignore",
                "Café.md",
                "course",
                "course/lecture 1.mp4",
                "course/sub",
                "course/sub/talk.m4a",
                "env.md",
                "keys.md",
                "notes.md",
            ]
        );
        let dir = list.entries.iter().find(|e| e.rel_path == "course/sub").unwrap();
        assert_eq!((dir.name.as_str(), dir.kind), ("sub", EntryKind::Dir));
        let file = list.entries.iter().find(|e| e.rel_path == "course/lecture 1.mp4").unwrap();
        assert_eq!((file.name.as_str(), file.kind), ("lecture 1.mp4", EntryKind::File));
    }

    #[test]
    fn symlinks_skipped() {
        let tmp = TempDir::new().unwrap();
        let root = tmp.path().join("root");
        let outside = tmp.path().join("outside");
        touch(&root, "a.md");
        touch(&outside, "secret.md");
        std::os::unix::fs::symlink(&outside, root.join("linked_dir")).unwrap();
        std::os::unix::fs::symlink(outside.join("secret.md"), root.join("linked.md")).unwrap();

        assert_eq!(paths(&list_files(&root, MAX_ENTRIES)), ["a.md"]);
    }

    #[test]
    fn cap_sets_truncated() {
        let tmp = TempDir::new().unwrap();
        for i in 0..10 {
            touch(tmp.path(), &format!("f{i}.md"));
        }

        let capped = list_files(tmp.path(), 4);
        assert!(capped.truncated);
        assert_eq!(paths(&capped), ["f0.md", "f1.md", "f2.md", "f3.md"]);

        let exact = list_files(tmp.path(), 10);
        assert!(!exact.truncated);
        assert_eq!(exact.entries.len(), 10);

        let empty = TempDir::new().unwrap();
        let none = list_files(empty.path(), 4);
        assert!(!none.truncated && none.entries.is_empty());
    }

    #[test]
    fn serializes_kind_lowercase() {
        let e = IndexEntry { rel_path: "a/b.md".into(), name: "b.md".into(), kind: EntryKind::File };
        let v = serde_json::to_value(&e).unwrap();
        assert_eq!(v, serde_json::json!({ "rel_path": "a/b.md", "name": "b.md", "kind": "file" }));
    }
}
