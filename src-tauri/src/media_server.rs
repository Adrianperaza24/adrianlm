//! Local HTTP media server for streaming large files to the WebView.
//!
//! WKWebView (macOS) has known limitations with custom URL schemes (asset://)
//! for files above ~100 MB: it may buffer the entire response rather than
//! streaming, causing load failures. A proper localhost HTTP/1.1 server with
//! byte-range support is the standard workaround.
//!
//! Requests are expected in the form:
//!   GET /media?token=<token>&path=<url-encoded-absolute-path> HTTP/1.1
//!   Range: bytes=START-END            ← optional, for seeking
//!
//! Access control (roadmap S2):
//! - A 32-byte random token is generated per launch and handed to the
//!   frontend only through `get_media_server_info`. A missing or wrong token
//!   gets 403. The comparison is constant-time.
//! - The path is resolved through the S3 guard (`resolve_in_root`) and must
//!   lie under the open workspace root; anything else gets 403.
//! - No CORS headers are sent. `<video>`/`<audio>` elements without a
//!   `crossorigin` attribute load cross-origin media in no-cors mode, so the
//!   app does not need them, and other origins cannot read the response.
//!
//! The server binds to 127.0.0.1 on a random port chosen by the OS and
//! handles each connection in its own thread.
use std::fs::File;
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::Arc;

use crate::workspace::{PathError, PathMode, WorkspaceState};

/// Upper bound on the request line plus headers.
const MAX_HEAD_BYTES: u64 = 64 * 1024;
const TOKEN_BYTES: usize = 32;

/// What the frontend needs to build media URLs. Managed Tauri state.
#[derive(Clone, serde::Serialize)]
pub struct MediaServerInfo {
    pub port: u16,
    pub token: String,
}

struct Ctx {
    token: String,
    ws: WorkspaceState,
}

/// Start the media server. `ws` is a handle sharing the workspace root with
/// the managed `WorkspaceState`.
pub fn start(ws: WorkspaceState) -> MediaServerInfo {
    let listener = TcpListener::bind("127.0.0.1:0").expect("Failed to bind media server");
    let port = listener.local_addr().expect("No local addr").port();
    let token = generate_token();
    serve(listener, Arc::new(Ctx { token: token.clone(), ws }));
    MediaServerInfo { port, token }
}

fn serve(listener: TcpListener, ctx: Arc<Ctx>) {
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let ctx = Arc::clone(&ctx);
            std::thread::spawn(move || {
                if let Err(e) = handle(stream, &ctx) {
                    eprintln!("[MediaServer] connection error: {}", e);
                }
            });
        }
    });
}

/// 32 bytes from the OS CSPRNG, hex-encoded (64 chars, URL-safe).
fn generate_token() -> String {
    let mut bytes = [0u8; TOKEN_BYTES];
    getrandom::fill(&mut bytes).expect("OS random number generator unavailable");
    bytes.iter().map(|b| format!("{:02x}", b)).collect()
}

/// Constant-time equality. Returns early only on a length mismatch; the token
/// length is fixed and public.
fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

#[derive(Debug, PartialEq, Eq)]
enum Reject {
    BadRequest,
    Forbidden,
    NotFound,
    MethodNotAllowed,
}

impl Reject {
    fn status(&self) -> &'static str {
        match self {
            Reject::BadRequest => "400 Bad Request",
            Reject::Forbidden => "403 Forbidden",
            Reject::NotFound => "404 Not Found",
            Reject::MethodNotAllowed => "405 Method Not Allowed",
        }
    }
}

fn respond_empty(w: &mut impl Write, status: &str) -> std::io::Result<()> {
    write!(w, "HTTP/1.1 {}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n", status)
}

/// Checks the request line and returns the canonical file to serve.
/// Order: method, endpoint, token (403), path syntax (400), path guard (403/404).
fn authorize(request_line: &str, ctx: &Ctx) -> Result<PathBuf, Reject> {
    let mut parts = request_line.split_whitespace();
    let method = parts.next().ok_or(Reject::BadRequest)?;
    let target = parts.next().ok_or(Reject::BadRequest)?;
    if method != "GET" {
        return Err(Reject::MethodNotAllowed);
    }
    let (endpoint, query) = target.split_once('?').unwrap_or((target, ""));
    if endpoint != "/media" {
        return Err(Reject::NotFound);
    }
    let params: Vec<(&str, &str)> = query
        .split('&')
        .filter(|kv| !kv.is_empty())
        .map(|kv| kv.split_once('=').unwrap_or((kv, "")))
        .collect();

    let tokens: Vec<&str> = params.iter().filter(|(k, _)| *k == "token").map(|(_, v)| *v).collect();
    let token_ok = match tokens.as_slice() {
        [raw] => url_decode(raw).is_ok_and(|t| ct_eq(t.as_bytes(), ctx.token.as_bytes())),
        _ => false,
    };
    if !token_ok {
        return Err(Reject::Forbidden);
    }

    let path = parse_file_path(&params).ok_or(Reject::BadRequest)?;
    resolve_media_path(&ctx.ws, &path)
}

/// Exactly one non-empty, validly encoded `path=` parameter.
fn parse_file_path(params: &[(&str, &str)]) -> Option<String> {
    let mut paths = params.iter().filter(|(k, _)| *k == "path");
    let (_, raw) = paths.next()?;
    if paths.next().is_some() {
        return None;
    }
    url_decode(raw).ok().filter(|p| !p.is_empty())
}

/// S3 guard, then restricted to the workspace root: the media server never
/// serves `appDataDir` (also an allowed root for `resolve_in_root`).
fn resolve_media_path(ws: &WorkspaceState, path: &str) -> Result<PathBuf, Reject> {
    let resolved = ws.resolve_in_root(path, PathMode::Existing).map_err(|e| match e {
        PathError::NotFound(_) => Reject::NotFound,
        _ => Reject::Forbidden,
    })?;
    let root = ws.require_root().map_err(|_| Reject::Forbidden)?;
    if !resolved.starts_with(&root) {
        return Err(Reject::Forbidden);
    }
    if !resolved.is_file() {
        return Err(Reject::NotFound);
    }
    Ok(resolved)
}

/// Parses `bytes=START-END` / `bytes=START-` against `file_size`.
/// `None` means unsatisfiable (416).
fn parse_range(value: &str, file_size: u64) -> Option<(u64, u64)> {
    let spec = value.trim().strip_prefix("bytes=")?;
    let (s, e) = spec.split_once('-')?;
    let start: u64 = s.trim().parse().ok()?;
    let last = file_size.checked_sub(1)?;
    let end: u64 = match e.trim() {
        "" => last,
        e => e.parse().ok()?,
    }
    .min(last);
    (start <= end).then_some((start, end))
}

fn handle(stream: TcpStream, ctx: &Ctx) -> std::io::Result<()> {
    let mut reader = BufReader::new(stream.try_clone()?.take(MAX_HEAD_BYTES));
    let mut writer = stream;

    let mut req_line = String::new();
    reader.read_line(&mut req_line)?;

    // Read the whole head before answering, so the client always gets the
    // response instead of a reset.
    let mut range_raw: Option<String> = None;
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line)? == 0 || line.trim().is_empty() {
            break;
        }
        if let Some((name, value)) = line.split_once(':') {
            if name.trim().eq_ignore_ascii_case("range") {
                range_raw = Some(value.trim().to_ascii_lowercase());
            }
        }
    }

    let file_path = match authorize(&req_line, ctx) {
        Ok(p) => p,
        Err(r) => return respond_empty(&mut writer, r.status()),
    };

    let mut file = match File::open(&file_path) {
        Ok(f) => f,
        Err(_) => return respond_empty(&mut writer, Reject::NotFound.status()),
    };
    let file_size = file.metadata()?.len();

    let (start, end, is_range) = match range_raw {
        Some(rh) => match parse_range(&rh, file_size) {
            Some((s, e)) => (s, e, true),
            None => {
                return write!(
                    writer,
                    "HTTP/1.1 416 Range Not Satisfiable\r\nContent-Range: bytes */{}\r\n\
                     Content-Length: 0\r\nConnection: close\r\n\r\n",
                    file_size
                );
            }
        },
        None => (0, file_size.saturating_sub(1), false),
    };

    let content_length = if file_size == 0 { 0 } else { end - start + 1 };

    let ext = file_path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_lowercase();
    let content_type = match ext.as_str() {
        "mp4" => "video/mp4",
        "mp3" => "audio/mpeg",
        "wav" => "audio/wav",
        "m4a" => "audio/mp4",
        "flac" => "audio/flac",
        "ogg" => "audio/ogg",
        "webm" => "video/webm",
        _ => "application/octet-stream",
    };

    let status = if is_range { "206 Partial Content" } else { "200 OK" };
    write!(writer, "HTTP/1.1 {}\r\n", status)?;
    write!(writer, "Content-Type: {}\r\n", content_type)?;
    write!(writer, "Content-Length: {}\r\n", content_length)?;
    write!(writer, "Accept-Ranges: bytes\r\n")?;
    write!(writer, "Connection: close\r\n")?;
    if is_range {
        write!(writer, "Content-Range: bytes {}-{}/{}\r\n", start, end, file_size)?;
    }
    write!(writer, "\r\n")?;

    file.seek(SeekFrom::Start(start))?;
    let mut remaining = content_length;
    let mut buf = [0u8; 65536];

    while remaining > 0 {
        let to_read = remaining.min(buf.len() as u64) as usize;
        let n = file.read(&mut buf[..to_read])?;
        if n == 0 {
            break;
        }
        writer.write_all(&buf[..n])?;
        remaining -= n as u64;
    }

    Ok(())
}

#[derive(Debug, PartialEq, Eq)]
enum DecodeError {
    /// `%` not followed by two hex digits.
    MalformedEscape,
    /// Decoded bytes are not UTF-8.
    InvalidUtf8,
}

/// Percent-decoding (RFC 3986) to bytes, then UTF-8. The frontend encodes
/// with `encodeURIComponent`, so `+` is a literal plus, not a space.
fn url_decode(s: &str) -> Result<String, DecodeError> {
    fn hex(b: u8) -> Option<u8> {
        (b as char).to_digit(16).map(|d| d as u8)
    }
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let hi = bytes.get(i + 1).copied().and_then(hex);
            let lo = bytes.get(i + 2).copied().and_then(hex);
            match (hi, lo) {
                (Some(h), Some(l)) => out.push(h << 4 | l),
                _ => return Err(DecodeError::MalformedEscape),
            }
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).map_err(|_| DecodeError::InvalidUtf8)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::Path;
    use tempfile::TempDir;

    // ── url_decode ────────────────────────────────────────────────────────

    #[test]
    fn decode_table() {
        let ok: &[(&str, &str)] = &[
            ("lecture.mp4", "lecture.mp4"),
            ("%2FUsers%2Fme%2Flecture.mp4", "/Users/me/lecture.mp4"),
            ("My%20Lecture%201.mp4", "My Lecture 1.mp4"),
            ("Caf%C3%A9.mp4", "Café.mp4"),
            ("%2FCourses%2FCaf%C3%A9%20%E2%80%94%20Week%201%2Fa.mp4", "/Courses/Café — Week 1/a.mp4"),
            ("caf%c3%a9", "café"),  // lowercase hex
            ("a+b.mp4", "a+b.mp4"), // no + → space
            ("a%2Bb.mp4", "a+b.mp4"),
            ("", ""),
        ];
        for (input, want) in ok {
            assert_eq!(url_decode(input).as_deref(), Ok(*want), "{input:?}");
        }
        let malformed = ["%", "%2", "abc%", "abc%4", "%zz", "%G1", "%%41"];
        for input in malformed {
            assert_eq!(url_decode(input), Err(DecodeError::MalformedEscape), "{input:?}");
        }
        let invalid_utf8 = ["%FF", "%C3", "%C3%28", "Caf%E9.mp4"];
        for input in invalid_utf8 {
            assert_eq!(url_decode(input), Err(DecodeError::InvalidUtf8), "{input:?}");
        }
    }

    #[test]
    fn path_param_table() {
        let cases: &[(&[(&str, &str)], Option<&str>)] = &[
            (&[("path", "%2Fa%2Fb.mp4")], Some("/a/b.mp4")),
            (&[("token", "x"), ("path", "%2FCaf%C3%A9.mp4")], Some("/Café.mp4")),
            (&[], None),                                   // missing
            (&[("token", "x")], None),                     // missing
            (&[("path", "")], None),                       // empty
            (&[("path", "%2Fa%")], None),                  // malformed
            (&[("path", "%FF")], None),                    // not UTF-8
            (&[("path", "%2Fa"), ("path", "%2Fb")], None), // duplicated
        ];
        for (params, want) in cases {
            assert_eq!(parse_file_path(params).as_deref(), *want, "{params:?}");
        }
    }

    #[test]
    fn range_table() {
        assert_eq!(parse_range("bytes=0-", 100), Some((0, 99)));
        assert_eq!(parse_range("bytes=10-19", 100), Some((10, 19)));
        assert_eq!(parse_range("bytes=90-500", 100), Some((90, 99)));
        assert_eq!(parse_range("bytes=100-", 100), None);
        assert_eq!(parse_range("bytes=20-10", 100), None);
        assert_eq!(parse_range("bytes=0-", 0), None);
        assert_eq!(parse_range("items=0-1", 100), None);
    }

    #[test]
    fn token_is_64_hex_chars_and_unique() {
        let a = generate_token();
        let b = generate_token();
        assert_eq!(a.len(), 64);
        assert!(a.bytes().all(|c| c.is_ascii_hexdigit()));
        assert_ne!(a, b);
    }

    #[test]
    fn ct_eq_table() {
        assert!(ct_eq(b"abc", b"abc"));
        assert!(!ct_eq(b"abc", b"abd"));
        assert!(!ct_eq(b"abc", b"ab"));
        assert!(!ct_eq(b"", b"a"));
        assert!(ct_eq(b"", b""));
    }

    // ── authorize ─────────────────────────────────────────────────────────

    struct Fixture {
        _tmp: TempDir,
        root: PathBuf,
        outside: PathBuf,
        app_data: PathBuf,
        ctx: Ctx,
    }

    const TOKEN: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

    fn fixture(set_root: bool) -> Fixture {
        let tmp = TempDir::new().unwrap();
        let base = tmp.path();
        let (root, outside, app_data) = (base.join("root"), base.join("outside"), base.join("appdata"));
        for d in [&root, &outside, &app_data] {
            fs::create_dir_all(d).unwrap();
        }
        fs::write(root.join("Café.mp4"), b"0123456789").unwrap();
        fs::write(root.join("a+b.mp4"), b"plus").unwrap();
        fs::write(outside.join("secret.mp4"), b"secret").unwrap();
        fs::write(app_data.join("settings.json"), b"{}").unwrap();
        let ws = WorkspaceState::new(&app_data).unwrap();
        if set_root {
            ws.set_root(&root).unwrap();
        }
        Fixture {
            root: root.canonicalize().unwrap(),
            outside,
            app_data,
            _tmp: tmp,
            ctx: Ctx { token: TOKEN.to_string(), ws },
        }
    }

    /// Mirrors `encodeURIComponent` for the characters used in these tests.
    fn enc(p: &Path) -> String {
        let mut s = String::new();
        for b in p.to_str().unwrap().bytes() {
            match b {
                b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => s.push(b as char),
                _ => s.push_str(&format!("%{:02X}", b)),
            }
        }
        s
    }

    fn req(token: Option<&str>, path: &Path) -> String {
        match token {
            Some(t) => format!("GET /media?token={t}&path={} HTTP/1.1\r\n", enc(path)),
            None => format!("GET /media?path={} HTTP/1.1\r\n", enc(path)),
        }
    }

    #[test]
    fn token_accepted() {
        let f = fixture(true);
        let p = authorize(&req(Some(TOKEN), &f.root.join("Café.mp4")), &f.ctx).unwrap();
        assert_eq!(p, f.root.join("Café.mp4"));
        // Parameter order does not matter.
        let line = format!("GET /media?path={}&token={TOKEN} HTTP/1.1", enc(&f.root.join("a+b.mp4")));
        assert_eq!(authorize(&line, &f.ctx).unwrap(), f.root.join("a+b.mp4"));
    }

    #[test]
    fn token_missing_or_wrong_rejected() {
        let f = fixture(true);
        let file = f.root.join("Café.mp4");
        let wrong = TOKEN.replace('0', "1");
        let cases = [
            req(None, &file),
            req(Some(""), &file),
            req(Some(&wrong), &file),
            req(Some(&TOKEN[..63]), &file),
            req(Some(&format!("{TOKEN}0")), &file),
            req(Some(&TOKEN.to_uppercase()), &file),
            format!("GET /media?token={TOKEN}&token={TOKEN}&path={} HTTP/1.1", enc(&file)),
        ];
        for line in &cases {
            assert_eq!(authorize(line, &f.ctx), Err(Reject::Forbidden), "{line}");
        }
        // Token is checked before the path: a bad path without a token is 403, not 400.
        assert_eq!(authorize("GET /media?path=%zz HTTP/1.1", &f.ctx), Err(Reject::Forbidden));
    }

    #[test]
    fn malformed_requests() {
        let f = fixture(true);
        let bad = |q: &str| authorize(&format!("GET /media?token={TOKEN}{q} HTTP/1.1"), &f.ctx);
        assert_eq!(bad(""), Err(Reject::BadRequest));
        assert_eq!(bad("&path=%2Fa%"), Err(Reject::BadRequest));
        assert_eq!(bad("&path=%FF"), Err(Reject::BadRequest));
        assert_eq!(authorize("", &f.ctx), Err(Reject::BadRequest));
        assert_eq!(authorize(&format!("GET /other?token={TOKEN} HTTP/1.1"), &f.ctx), Err(Reject::NotFound));
        assert_eq!(
            authorize(&format!("OPTIONS /media?token={TOKEN} HTTP/1.1"), &f.ctx),
            Err(Reject::MethodNotAllowed)
        );
    }

    #[test]
    fn path_outside_root_rejected() {
        let f = fixture(true);
        let forbidden = [
            f.outside.join("secret.mp4"),
            f.root.join("../outside/secret.mp4"),
            // appDataDir passes resolve_in_root but is not served.
            f.app_data.join("settings.json"),
        ];
        for p in &forbidden {
            assert_eq!(authorize(&req(Some(TOKEN), p), &f.ctx), Err(Reject::Forbidden), "{}", p.display());
        }
        // Relative path.
        let rel = format!("GET /media?token={TOKEN}&path=Caf%C3%A9.mp4 HTTP/1.1");
        assert_eq!(authorize(&rel, &f.ctx), Err(Reject::Forbidden));
    }

    #[test]
    fn symlink_escape_rejected() {
        let f = fixture(true);
        std::os::unix::fs::symlink(f.outside.join("secret.mp4"), f.root.join("link.mp4")).unwrap();
        assert_eq!(authorize(&req(Some(TOKEN), &f.root.join("link.mp4")), &f.ctx), Err(Reject::Forbidden));
    }

    #[test]
    fn missing_file_or_directory_is_404() {
        let f = fixture(true);
        assert_eq!(authorize(&req(Some(TOKEN), &f.root.join("nope.mp4")), &f.ctx), Err(Reject::NotFound));
        assert_eq!(authorize(&req(Some(TOKEN), &f.root), &f.ctx), Err(Reject::NotFound));
    }

    #[test]
    fn no_workspace_rejects_everything() {
        let f = fixture(false);
        assert_eq!(authorize(&req(Some(TOKEN), &f.root.join("Café.mp4")), &f.ctx), Err(Reject::Forbidden));
        assert_eq!(authorize(&req(Some(TOKEN), &f.app_data.join("settings.json")), &f.ctx), Err(Reject::Forbidden));
    }

    #[test]
    fn root_change_is_seen_through_shared_handle() {
        let f = fixture(false);
        let managed = f.ctx.ws.clone(); // what Tauri manages; the server holds f.ctx.ws
        managed.set_root(&f.root).unwrap();
        assert!(authorize(&req(Some(TOKEN), &f.root.join("Café.mp4")), &f.ctx).is_ok());
    }

    // ── end to end over TCP ───────────────────────────────────────────────

    fn get(port: u16, target: &str, extra: &str) -> (String, Vec<u8>) {
        let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
        write!(s, "GET {target} HTTP/1.1\r\nHost: localhost\r\n{extra}\r\n").unwrap();
        let mut buf = Vec::new();
        s.read_to_end(&mut buf).unwrap();
        let split = buf.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
        (String::from_utf8(buf[..split].to_vec()).unwrap(), buf[split + 4..].to_vec())
    }

    #[test]
    fn serves_utf8_path_with_token_over_http() {
        let f = fixture(true);
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let file = f.root.join("Café.mp4");
        serve(listener, Arc::new(Ctx { token: TOKEN.to_string(), ws: f.ctx.ws.clone() }));

        let ok = format!("/media?token={TOKEN}&path={}", enc(&file));
        let (head, body) = get(port, &ok, "");
        assert!(head.starts_with("HTTP/1.1 200 OK"), "{head}");
        assert!(head.contains("Content-Type: video/mp4"));
        assert!(!head.to_ascii_lowercase().contains("access-control-allow-origin"), "{head}");
        assert_eq!(body, b"0123456789");

        let (head, body) = get(port, &ok, "Range: bytes=2-5\r\n");
        assert!(head.starts_with("HTTP/1.1 206 Partial Content"), "{head}");
        assert!(head.contains("Content-Range: bytes 2-5/10"));
        assert_eq!(body, b"2345");

        let (head, _) = get(port, &ok, "Range: bytes=50-\r\n");
        assert!(head.starts_with("HTTP/1.1 416"), "{head}");

        let (head, body) = get(port, &format!("/media?path={}", enc(&file)), "");
        assert!(head.starts_with("HTTP/1.1 403"), "{head}");
        assert!(body.is_empty());

        let outside = format!("/media?token={TOKEN}&path={}", enc(&f.outside.join("secret.mp4")));
        let (head, body) = get(port, &outside, "");
        assert!(head.starts_with("HTTP/1.1 403"), "{head}");
        assert!(body.is_empty());
    }
}
