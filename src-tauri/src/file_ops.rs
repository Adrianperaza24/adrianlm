//! Explorer file operations: New File / New Folder, Duplicate, templates.
//! Plain functions over `WorkspaceState`; the Tauri commands in `commands.rs`
//! are thin wrappers. None of them overwrites an existing entry.

use std::io::Write;
use std::path::{Path, PathBuf};

use crate::course::empty_scene_json;
use crate::workspace::{validate_name, PathMode, WorkspaceState};

fn display_name(p: &Path) -> String {
    p.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| p.to_string_lossy().into_owned())
}

fn already_exists(p: &Path) -> String {
    format!("\"{}\" already exists", display_name(p))
}

/// Creates `p` (and missing parent folders) with `content`. Refuses when
/// anything already exists at `p`: New File must never truncate a file.
/// `create_new` makes the check and the creation one atomic step.
pub fn create_new_file(p: &Path, content: &[u8]) -> Result<(), String> {
    if let Some(parent) = p.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("Cannot create parent folder of \"{}\": {}", display_name(p), e))?;
    }
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(p)
        .map_err(|e| match e.kind() {
            std::io::ErrorKind::AlreadyExists => already_exists(p),
            _ => format!("Cannot create \"{}\": {}", display_name(p), e),
        })?;
    file.write_all(content)
        .map_err(|e| format!("Cannot write \"{}\": {}", display_name(p), e))
}

/// Creates folder `p` (and missing parents). Refuses when anything already
/// exists at `p`, so the user learns the name is taken.
pub fn create_new_folder(p: &Path) -> Result<(), String> {
    if std::fs::symlink_metadata(p).is_ok() {
        return Err(already_exists(p));
    }
    std::fs::create_dir_all(p).map_err(|e| format!("Cannot create folder \"{}\": {}", display_name(p), e))
}

// ── Duplicate ───────────────────────────────────────────────────────────────

/// Copies a folder; symlinks inside are skipped.
fn copy_dir_all(src: &Path, dst: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dst)?;
    for entry in std::fs::read_dir(src)? {
        let entry = entry?;
        let ty = entry.file_type()?;
        if ty.is_symlink() {
            continue;
        }
        let dest_child = dst.join(entry.file_name());
        if ty.is_dir() {
            copy_dir_all(&entry.path(), &dest_child)?;
        } else {
            std::fs::copy(entry.path(), dest_child)?;
        }
    }
    Ok(())
}

/// First free sibling name: "notes copy.md", then "notes copy 2.md", …
fn duplicate_target(entry: &Path) -> Result<PathBuf, String> {
    let parent = entry.parent().ok_or_else(|| "Cannot get parent directory".to_string())?;
    let stem = entry.file_stem().unwrap_or_default().to_string_lossy();
    let ext = entry.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();

    let mut candidate = parent.join(format!("{} copy{}", stem, ext));
    let mut counter = 2;
    while std::fs::symlink_metadata(&candidate).is_ok() {
        candidate = parent.join(format!("{} copy {}{}", stem, counter, ext));
        counter += 1;
    }
    Ok(candidate)
}

/// Copies a file or folder next to itself and returns the copy's path.
pub fn duplicate_path(ws: &WorkspaceState, src_path: &Path) -> Result<PathBuf, String> {
    // `entry` locates the copy (next to the entry itself, even if it is a link);
    // `src` is the guarded content that gets copied.
    let entry = ws.resolve_in_root(src_path, PathMode::ExistingNoFollow)?;
    let src = ws.resolve_in_root(src_path, PathMode::Existing)?;
    let target = ws.resolve_in_root(duplicate_target(&entry)?, PathMode::New)?;

    if src.is_dir() {
        copy_dir_all(&src, &target).map_err(|e| format!("duplicate_path: failed to copy dir: {}", e))?;
    } else {
        std::fs::copy(&src, &target).map_err(|e| format!("duplicate_path: failed to copy file: {}", e))?;
    }
    Ok(target)
}

// ── Templates ───────────────────────────────────────────────────────────────

/// `<root>/.templates`, guarded (it may not be a symlink leading outside).
pub fn templates_dir(ws: &WorkspaceState) -> Result<PathBuf, String> {
    let root = ws.require_root()?;
    Ok(ws.resolve_in_root(root.join(".templates"), PathMode::New)?)
}

/// Writes the starter templates that are missing; returns the names created.
pub fn seed_default_templates(ws: &WorkspaceState) -> Result<Vec<String>, String> {
    let dir = templates_dir(ws)?;
    std::fs::create_dir_all(&dir).map_err(|e| format!("Failed to create .templates dir: {}", e))?;

    let mut created = Vec::new();
    let mut seed_file = |name: &str, content: &str| -> Result<(), String> {
        let p = dir.join(name);
        if !p.exists() {
            std::fs::write(&p, content).map_err(|e| e.to_string())?;
            created.push(name.to_string());
        }
        Ok(())
    };
    seed_file(
        "Daily Note.md",
        "# {{TITLE}}\n\nDate: {{DATE}}\n\n## Goals for Today\n- [ ] \n\n## Notes\n\n",
    )?;
    seed_file("Blank Note.md", "# {{TITLE}}\n\nCreated: {{DATE}}\n\n")?;
    seed_file("Excalidraw Canvas.excalidraw", &empty_scene_json())?;

    let default_folder = dir.join("Default Folder");
    if !default_folder.exists() {
        std::fs::create_dir_all(&default_folder).map_err(|e| e.to_string())?;
        std::fs::write(default_folder.join("README.md"), "# {{TITLE}}\n\nFolder initialized on {{DATE}}.\n")
            .map_err(|e| e.to_string())?;
        created.push("Default Folder".to_string());
    }

    let course_module = dir.join("Course Module");
    if !course_module.exists() {
        std::fs::create_dir_all(course_module.join("assets")).map_err(|e| e.to_string())?;
        std::fs::write(
            course_module.join("{{TITLE}}.md"),
            "# Module: {{TITLE}}\n\nDate: {{DATE}}\n\n## Overview\n\n## Lectures & Notes\n\n",
        )
        .map_err(|e| e.to_string())?;
        created.push("Course Module".to_string());
    }

    Ok(created)
}

fn substitute(s: &str, provided_name: &str, date_str: &str) -> String {
    s.replace("{{TITLE}}", provided_name).replace("{{DATE}}", date_str)
}

/// Instantiates a template from `<root>/.templates` inside `target_dir` and
/// returns the created path. `{{TITLE}}` / `{{DATE}}` are substituted in
/// names and text contents. Refuses when the file or folder already exists.
pub fn apply_template(
    ws: &WorkspaceState,
    template_path: &Path,
    target_dir: &Path,
    provided_name: &str,
    date_str: &str,
    is_dir: bool,
) -> Result<PathBuf, String> {
    // Both strings are substituted into file names below.
    validate_name(provided_name)?;
    validate_name(date_str)?;

    let templates = templates_dir(ws)?;
    let src = ws.resolve_in_root(template_path, PathMode::Existing)?;
    if !src.starts_with(&templates) {
        return Err(format!(
            "Template is not in the workspace .templates folder: {}",
            template_path.display()
        ));
    }
    let target = ws.resolve_in_root(target_dir, PathMode::New)?;
    std::fs::create_dir_all(&target).map_err(|e| e.to_string())?;

    if is_dir {
        let new_dir = ws.resolve_in_root(target.join(provided_name), PathMode::New)?;
        if std::fs::symlink_metadata(&new_dir).is_ok() {
            return Err(already_exists(&new_dir));
        }
        copy_template_recursive(&src, &new_dir, provided_name, date_str)?;
        Ok(new_dir)
    } else {
        let mut final_name = provided_name.to_string();
        if let Some(ext) = src.extension().map(|e| format!(".{}", e.to_string_lossy())) {
            if !final_name.ends_with(&ext) {
                final_name.push_str(&ext);
            }
        }
        let new_file = ws.resolve_in_root(target.join(&final_name), PathMode::New)?;
        copy_template_file(&src, &new_file, provided_name, date_str)?;
        Ok(new_file)
    }
}

/// `provided_name` and `date_str` are validated single names, so the
/// substituted child names cannot contain separators. Dot-entries and
/// symlinks are skipped.
fn copy_template_recursive(src_dir: &Path, dest_dir: &Path, provided_name: &str, date_str: &str) -> Result<(), String> {
    std::fs::create_dir_all(dest_dir).map_err(|e| e.to_string())?;

    for entry in std::fs::read_dir(src_dir).map_err(|e| e.to_string())?.filter_map(|e| e.ok()) {
        let file_name = entry.file_name().to_string_lossy().to_string();
        if file_name.starts_with('.') {
            continue;
        }
        let Ok(file_type) = entry.file_type() else { continue };
        if file_type.is_symlink() {
            continue;
        }
        let dest_child = dest_dir.join(substitute(&file_name, provided_name, date_str));
        if file_type.is_dir() {
            copy_template_recursive(&entry.path(), &dest_child, provided_name, date_str)?;
        } else {
            copy_template_file(&entry.path(), &dest_child, provided_name, date_str)?;
        }
    }
    Ok(())
}

/// Text files get placeholders substituted; other files are copied as is.
fn copy_template_file(src: &Path, dest: &Path, provided_name: &str, date_str: &str) -> Result<(), String> {
    let bytes = std::fs::read(src).map_err(|e| e.to_string())?;
    match String::from_utf8(bytes) {
        Ok(text) => create_new_file(dest, substitute(&text, provided_name, date_str).as_bytes()),
        Err(e) => create_new_file(dest, e.as_bytes()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workspace::test_workspace;
    use std::fs;
    use std::os::unix::fs::symlink;
    use tempfile::TempDir;

    // ── create_new_file / create_new_folder ─────────────────────────────────

    #[test]
    fn new_file_written_with_missing_parents() {
        let tmp = TempDir::new().unwrap();
        let p = tmp.path().join("Week 1/notes.md");
        create_new_file(&p, b"# Notes").unwrap();
        assert_eq!(fs::read_to_string(&p).unwrap(), "# Notes");
    }

    #[test]
    fn existing_file_is_never_overwritten() {
        let tmp = TempDir::new().unwrap();
        let p = tmp.path().join("notes.md");
        fs::write(&p, "precious").unwrap();

        let err = create_new_file(&p, b"").unwrap_err();
        assert_eq!(err, "\"notes.md\" already exists");
        assert_eq!(fs::read_to_string(&p).unwrap(), "precious");
    }

    #[test]
    fn existing_folder_or_link_blocks_new_file() {
        let tmp = TempDir::new().unwrap();
        fs::create_dir(tmp.path().join("dir.md")).unwrap();
        assert!(create_new_file(&tmp.path().join("dir.md"), b"").is_err());

        let target = tmp.path().join("target.md");
        fs::write(&target, "keep").unwrap();
        symlink(&target, tmp.path().join("link.md")).unwrap();
        assert!(create_new_file(&tmp.path().join("link.md"), b"x").is_err());
        assert_eq!(fs::read_to_string(&target).unwrap(), "keep");
    }

    #[test]
    fn new_folder_refuses_existing_names() {
        let tmp = TempDir::new().unwrap();
        let p = tmp.path().join("Week 1");
        create_new_folder(&p).unwrap();
        assert!(p.is_dir());
        assert_eq!(create_new_folder(&p).unwrap_err(), "\"Week 1\" already exists");
        fs::write(tmp.path().join("file"), "").unwrap();
        assert!(create_new_folder(&tmp.path().join("file")).is_err());
    }

    // ── duplicate_path ──────────────────────────────────────────────────────

    #[test]
    fn duplicate_picks_the_next_free_name() {
        let (_tmp, root, ws) = test_workspace();
        let src = root.join("notes.md");
        fs::write(&src, "body").unwrap();

        let first = duplicate_path(&ws, &src).unwrap();
        let second = duplicate_path(&ws, &src).unwrap();
        let third = duplicate_path(&ws, &src).unwrap();
        assert_eq!(first, root.join("notes copy.md"));
        assert_eq!(second, root.join("notes copy 2.md"));
        assert_eq!(third, root.join("notes copy 3.md"));
        assert_eq!(fs::read_to_string(&third).unwrap(), "body");
        assert_eq!(fs::read_to_string(&src).unwrap(), "body", "source untouched");
    }

    #[test]
    fn duplicate_skips_names_taken_by_folders_and_handles_no_extension() {
        let (_tmp, root, ws) = test_workspace();
        fs::write(root.join("Makefile"), "all:").unwrap();
        fs::create_dir(root.join("Makefile copy")).unwrap();
        assert_eq!(duplicate_path(&ws, &root.join("Makefile")).unwrap(), root.join("Makefile copy 2"));
    }

    #[test]
    fn duplicate_copies_folders_recursively() {
        let (_tmp, root, ws) = test_workspace();
        fs::create_dir_all(root.join("Week 1/assets")).unwrap();
        fs::write(root.join("Week 1/assets/a.png"), [0u8, 1, 2]).unwrap();
        let copy = duplicate_path(&ws, &root.join("Week 1")).unwrap();
        assert_eq!(copy, root.join("Week 1 copy"));
        assert_eq!(fs::read(copy.join("assets/a.png")).unwrap(), vec![0u8, 1, 2]);
    }

    #[test]
    fn duplicate_refuses_paths_outside_the_workspace() {
        let (tmp, _root, ws) = test_workspace();
        let outside = tmp.path().join("secret.md");
        fs::write(&outside, "s").unwrap();
        assert!(duplicate_path(&ws, &outside).is_err());
        assert!(!tmp.path().join("secret copy.md").exists());
    }

    // ── templates ───────────────────────────────────────────────────────────

    fn seeded() -> (TempDir, PathBuf, WorkspaceState, PathBuf) {
        let (tmp, root, ws) = test_workspace();
        seed_default_templates(&ws).unwrap();
        let t = root.join(".templates");
        (tmp, root, ws, t)
    }

    #[test]
    fn seed_creates_missing_templates_only() {
        let (_tmp, root, ws) = test_workspace();
        fs::create_dir_all(root.join(".templates")).unwrap();
        fs::write(root.join(".templates/Blank Note.md"), "mine").unwrap();
        let created = seed_default_templates(&ws).unwrap();
        assert_eq!(
            created,
            ["Daily Note.md", "Excalidraw Canvas.excalidraw", "Default Folder", "Course Module"]
        );
        assert_eq!(fs::read_to_string(root.join(".templates/Blank Note.md")).unwrap(), "mine");
        assert!(seed_default_templates(&ws).unwrap().is_empty());
    }

    #[test]
    fn file_template_substitutes_and_adds_the_extension() {
        let (_tmp, root, ws, t) = seeded();
        let out = apply_template(&ws, &t.join("Blank Note.md"), &root.join("Week 1"), "Intro", "2026-12-07", false)
            .unwrap();
        assert_eq!(out, root.join("Week 1/Intro.md"));
        assert_eq!(fs::read_to_string(&out).unwrap(), "# Intro\n\nCreated: 2026-12-07\n\n");
    }

    #[test]
    fn file_template_refuses_to_overwrite() {
        let (_tmp, root, ws, t) = seeded();
        fs::write(root.join("Intro.md"), "precious").unwrap();
        let err = apply_template(&ws, &t.join("Blank Note.md"), &root, "Intro", "2026-12-07", false).unwrap_err();
        assert_eq!(err, "\"Intro.md\" already exists");
        assert_eq!(fs::read_to_string(root.join("Intro.md")).unwrap(), "precious");
    }

    #[test]
    fn folder_template_substitutes_names_and_refuses_to_overwrite() {
        let (_tmp, root, ws, t) = seeded();
        let out = apply_template(&ws, &t.join("Course Module"), &root, "Unit 1", "2026-12-07", true).unwrap();
        assert_eq!(out, root.join("Unit 1"));
        assert!(out.join("assets").is_dir());
        assert!(fs::read_to_string(out.join("Unit 1.md")).unwrap().starts_with("# Module: Unit 1\n"));

        fs::write(out.join("Unit 1.md"), "my notes").unwrap();
        let err = apply_template(&ws, &t.join("Course Module"), &root, "Unit 1", "2026-12-07", true).unwrap_err();
        assert_eq!(err, "\"Unit 1\" already exists");
        assert_eq!(fs::read_to_string(out.join("Unit 1.md")).unwrap(), "my notes");
    }

    #[test]
    fn template_must_come_from_the_templates_folder() {
        let (_tmp, root, ws, _t) = seeded();
        fs::write(root.join("not-a-template.md"), "x").unwrap();
        assert!(apply_template(&ws, &root.join("not-a-template.md"), &root, "N", "2026-12-07", false).is_err());
        assert!(!root.join("N.md").exists());
    }

    #[test]
    fn template_names_with_separators_are_rejected() {
        let (_tmp, root, ws, t) = seeded();
        assert!(apply_template(&ws, &t.join("Blank Note.md"), &root, "../evil", "2026-12-07", false).is_err());
        assert!(apply_template(&ws, &t.join("Blank Note.md"), &root, "ok", "2026/12/07", false).is_err());
    }
}
