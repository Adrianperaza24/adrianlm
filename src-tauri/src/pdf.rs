//! PDF reader (N1): the frontend renders with pdf.js; Rust hands it the
//! file's bytes after the workspace check. The media server is not used:
//! it sends no CORS header (S2), so pdf.js could not fetch from it.

use std::path::{Path, PathBuf};

use crate::workspace::{PathMode, WorkspaceState};

/// Larger files are refused (the whole file is read into memory).
pub const MAX_PDF_BYTES: u64 = 512 * 1024 * 1024;

/// The PDF at `path`: inside the workspace, a regular `.pdf` file that
/// starts like one, not larger than [`MAX_PDF_BYTES`].
pub fn check_pdf(ws: &WorkspaceState, path: &Path) -> Result<PathBuf, String> {
    let resolved = ws.resolve_in_root(path, PathMode::Existing).map_err(|e| e.to_string())?;
    let is_pdf = resolved.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("pdf"));
    if !is_pdf {
        return Err("Not a PDF file".into());
    }
    let meta = std::fs::metadata(&resolved).map_err(|e| e.to_string())?;
    if !meta.is_file() {
        return Err("Not a PDF file".into());
    }
    if meta.len() > MAX_PDF_BYTES {
        return Err(format!("The PDF is larger than {} MB", MAX_PDF_BYTES / (1024 * 1024)));
    }
    Ok(resolved)
}

/// Read a PDF for the viewer. `%PDF` may follow some junk bytes (the PDF
/// spec allows up to 1024), so only the first KB is searched.
pub fn read_pdf(ws: &WorkspaceState, path: &Path) -> Result<Vec<u8>, String> {
    let resolved = check_pdf(ws, path)?;
    let bytes = std::fs::read(&resolved).map_err(|e| e.to_string())?;
    let head = &bytes[..bytes.len().min(1024)];
    if !head.windows(4).any(|w| w == b"%PDF") {
        return Err("The file is not a valid PDF".into());
    }
    Ok(bytes)
}

/// The PDF's bytes as a raw IPC response (an ArrayBuffer in JS, not JSON).
#[tauri::command]
pub async fn pdf_read(ws: tauri::State<'_, WorkspaceState>, path: String) -> Result<tauri::ipc::Response, String> {
    let ws = ws.inner().clone();
    let bytes = tauri::async_runtime::spawn_blocking(move || read_pdf(&ws, Path::new(&path)))
        .await
        .map_err(|e| e.to_string())??;
    Ok(tauri::ipc::Response::new(bytes))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workspace::test_workspace;
    use std::fs;

    #[test]
    fn reads_pdfs_inside_the_workspace_only() {
        let (tmp, root, ws) = test_workspace();
        fs::write(root.join("a.pdf"), b"%PDF-1.7\n...").unwrap();
        fs::write(root.join("junk.pdf"), [b"xx".as_slice(), b"%PDF-1.4"].concat()).unwrap();
        fs::write(root.join("fake.pdf"), b"hello").unwrap();
        fs::write(root.join("a.txt"), b"%PDF-1.7").unwrap();
        fs::create_dir(root.join("dir.pdf")).unwrap();
        let outside = tmp.path().join("outside.pdf");
        fs::write(&outside, b"%PDF-1.7").unwrap();

        assert_eq!(read_pdf(&ws, &root.join("a.pdf")).unwrap(), b"%PDF-1.7\n...");
        assert!(read_pdf(&ws, &root.join("junk.pdf")).is_ok());
        assert!(read_pdf(&ws, &root.join("fake.pdf")).unwrap_err().contains("not a valid PDF"));
        assert!(read_pdf(&ws, &root.join("a.txt")).is_err());
        assert!(read_pdf(&ws, &root.join("dir.pdf")).is_err());
        assert!(read_pdf(&ws, &root.join("missing.pdf")).is_err());
        assert!(read_pdf(&ws, &outside).is_err());
        assert!(read_pdf(&ws, &root.join("../outside.pdf")).is_err());
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&outside, root.join("link.pdf")).unwrap();
            assert!(read_pdf(&ws, &root.join("link.pdf")).is_err());
        }
    }
}
