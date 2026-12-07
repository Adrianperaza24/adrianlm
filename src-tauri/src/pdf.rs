//! PDF reader (N1): the frontend renders with pdf.js; Rust hands it the
//! file's bytes after the workspace check. The media server is not used:
//! it sends no CORS header (S2), so pdf.js could not fetch from it.
//!
//! Text per page for the course index (R7): `pdf-extract`. It can panic on
//! malformed files and the release build aborts on panic, so the app runs it
//! in a child process (its own binary with [`EXTRACT_ARG`]) with a time
//! limit; tests run it in process.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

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

// ---------------------------------------------------------------------------
// Text per page (R7)
// ---------------------------------------------------------------------------

/// PDFs larger than this are not indexed.
pub const MAX_INDEX_PDF_BYTES: u64 = 128 * 1024 * 1024;
/// Time limit for one PDF in the child process.
pub const EXTRACT_TIMEOUT: Duration = Duration::from_secs(180);
/// `adrian-lm <EXTRACT_ARG> <file>` prints the file's pages as a JSON array
/// of strings and exits (see `main.rs`).
pub const EXTRACT_ARG: &str = "--adrianlm-extract-pdf-text";

/// The text of each page, in page order. A page that cannot be read is
/// empty; a document that cannot be opened (damaged, password) is an error.
pub fn extract_pages(bytes: &[u8]) -> Result<Vec<String>, String> {
    use pdf_extract::{output_doc_page, Document, PlainTextOutput};
    let mut doc = Document::load_mem(bytes).map_err(|e| format!("cannot read the PDF: {e}"))?;
    if doc.is_encrypted() && doc.decrypt("").is_err() {
        return Err("the PDF is password-protected".into());
    }
    let numbers: Vec<u32> = doc.get_pages().keys().copied().collect();
    Ok(numbers
        .into_iter()
        .map(|n| {
            let mut s = String::new();
            let ok = {
                let mut out = PlainTextOutput::new(&mut s);
                output_doc_page(&doc, &mut out, n).is_ok()
            };
            if ok {
                s
            } else {
                String::new()
            }
        })
        .collect())
}

/// How the index job gets a PDF's pages.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PdfText {
    /// In this process (tests).
    InProcess,
    /// In a child process: this executable with [`EXTRACT_ARG`].
    Child(PathBuf),
}

impl PdfText {
    /// The app's choice: a child process when the executable is known.
    pub fn for_app() -> Self {
        std::env::current_exe().map_or(PdfText::InProcess, PdfText::Child)
    }

    /// Pages of the PDF at `abs` (already checked); `bytes` is its content.
    /// Blocking.
    pub fn pages(&self, abs: &Path, bytes: &[u8]) -> Result<Vec<String>, String> {
        match self {
            PdfText::InProcess => extract_pages(bytes),
            PdfText::Child(exe) => extract_in_child(exe, abs, EXTRACT_TIMEOUT),
        }
    }
}

/// Run the extractor in a child process; kill it after `timeout`.
pub fn extract_in_child(exe: &Path, abs: &Path, timeout: Duration) -> Result<Vec<String>, String> {
    let mut child = Command::new(exe)
        .arg(EXTRACT_ARG)
        .arg(abs)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("cannot start the PDF text reader: {e}"))?;
    let mut stdout = child.stdout.take().expect("piped");
    // Read while waiting: the output can be larger than the pipe buffer.
    let reader = std::thread::spawn(move || {
        let mut buf = Vec::new();
        stdout.read_to_end(&mut buf).map(|_| buf)
    });
    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(s)) => break s,
            Ok(None) if Instant::now() >= deadline => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("reading the PDF's text took longer than {} s", timeout.as_secs()));
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(50)),
            Err(e) => return Err(e.to_string()),
        }
    };
    let out = reader.join().map_err(|_| "the PDF text reader failed".to_string())?.map_err(|e| e.to_string())?;
    if !status.success() {
        let msg = String::from_utf8_lossy(&out).trim().to_string();
        return Err(if msg.is_empty() { "the PDF text reader crashed on this file".into() } else { msg });
    }
    serde_json::from_slice(&out).map_err(|e| format!("the PDF text reader returned bad output: {e}"))
}

/// Entry point of the child process: print the pages as JSON (exit 0), or
/// an error message (exit 1). Returns the exit code.
pub fn extract_main(path: &Path) -> i32 {
    use std::io::Write;
    let result = std::fs::metadata(path)
        .map_err(|e| e.to_string())
        .and_then(|m| {
            if m.len() > MAX_INDEX_PDF_BYTES {
                Err(format!("larger than {} MB", MAX_INDEX_PDF_BYTES / (1024 * 1024)))
            } else {
                std::fs::read(path).map_err(|e| e.to_string())
            }
        })
        .and_then(|b| extract_pages(&b));
    let mut stdout = std::io::stdout().lock();
    match result {
        Ok(pages) => {
            let ok = serde_json::to_writer(&mut stdout, &pages).is_ok() && stdout.flush().is_ok();
            if ok {
                0
            } else {
                1
            }
        }
        Err(e) => {
            let _ = write!(stdout, "{e}");
            1
        }
    }
}

/// A small PDF with one page per string (Helvetica; lines split on `\n`;
/// an empty string is a page without text). Tests only.
#[cfg(test)]
pub fn test_pdf(pages: &[&str]) -> Vec<u8> {
    let esc = |l: &str| l.replace('\\', "\\\\").replace('(', "\\(").replace(')', "\\)");
    let n = pages.len();
    let mut objs: Vec<String> = vec![
        "<< /Type /Catalog /Pages 2 0 R >>".into(),
        format!("<< /Type /Pages /Kids [{}] /Count {n} >>", (0..n).map(|i| format!("{} 0 R", 4 + 2 * i)).collect::<Vec<_>>().join(" ")),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>".into(),
    ];
    for (i, text) in pages.iter().enumerate() {
        objs.push(format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F1 3 0 R >> >> /Contents {} 0 R >>",
            5 + 2 * i
        ));
        let body = if text.is_empty() {
            String::new()
        } else {
            let lines: Vec<String> = text.split('\n').map(|l| format!("({}) Tj 0 -16 Td", esc(l))).collect();
            format!("BT /F1 12 Tf 72 720 Td {} ET", lines.join(" "))
        };
        objs.push(format!("<< /Length {} >>\nstream\n{body}\nendstream", body.len()));
    }
    let mut out = b"%PDF-1.4\n".to_vec();
    let mut offsets = Vec::new();
    for (k, o) in objs.iter().enumerate() {
        offsets.push(out.len());
        out.extend(format!("{} 0 obj\n{o}\nendobj\n", k + 1).as_bytes());
    }
    let xref = out.len();
    out.extend(format!("xref\n0 {}\n0000000000 65535 f \n", objs.len() + 1).as_bytes());
    for o in offsets {
        out.extend(format!("{o:010} 00000 n \n").as_bytes());
    }
    out.extend(format!("trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n", objs.len() + 1).as_bytes());
    out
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

    #[test]
    fn extracts_text_per_page() {
        let pdf = test_pdf(&["Bayes rule (posterior)\nsecond line", "", "Page three"]);
        let pages = extract_pages(&pdf).unwrap();
        assert_eq!(pages.len(), 3);
        assert!(pages[0].contains("Bayes rule (posterior)"), "{:?}", pages[0]);
        assert!(pages[0].contains("second line"));
        assert!(pages[1].trim().is_empty());
        assert!(pages[2].contains("Page three"));
        assert!(extract_pages(b"%PDF-1.4 garbage").is_err());
    }

    /// The child-process runner, with shell scripts standing in for the app.
    #[cfg(unix)]
    #[test]
    fn child_process_output_errors_crashes_and_timeouts() {
        use std::os::unix::fs::PermissionsExt;
        let tmp = tempfile::tempdir().unwrap();
        let script = |name: &str, body: &str| {
            let p = tmp.path().join(name);
            fs::write(&p, format!("#!/bin/sh\n{body}\n")).unwrap();
            fs::set_permissions(&p, fs::Permissions::from_mode(0o755)).unwrap();
            p
        };
        let file = tmp.path().join("a.pdf");
        let t = Duration::from_secs(5);

        let ok = script("ok", &format!("[ \"$1\" = \"{EXTRACT_ARG}\" ] && [ -n \"$2\" ] && printf '[\"one\",\"two\"]'"));
        assert_eq!(extract_in_child(&ok, &file, t).unwrap(), ["one", "two"]);
        let big = script("big", "printf '[\"'; head -c 300000 /dev/zero | tr '\\0' 'x'; printf '\"]'");
        assert_eq!(extract_in_child(&big, &file, t).unwrap()[0].len(), 300_000);
        let err = script("err", "printf 'the PDF is password-protected'; exit 1");
        assert_eq!(extract_in_child(&err, &file, t).unwrap_err(), "the PDF is password-protected");
        let crash = script("crash", "kill -ABRT $$");
        assert!(extract_in_child(&crash, &file, t).unwrap_err().contains("crashed"));
        let junk = script("junk", "printf 'not json'");
        assert!(extract_in_child(&junk, &file, t).unwrap_err().contains("bad output"));
        let slow = script("slow", "exec sleep 30");
        let start = Instant::now();
        assert!(extract_in_child(&slow, &file, Duration::from_millis(300)).unwrap_err().contains("longer than"));
        assert!(start.elapsed() < Duration::from_secs(5));
        assert!(extract_in_child(&tmp.path().join("missing"), &file, t).is_err());
    }
}
