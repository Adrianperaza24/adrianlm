/// Local HTTP media server for streaming large files to the WebView.
///
/// WKWebView (macOS) has known limitations with custom URL schemes (asset://)
/// for files above ~100 MB: it may buffer the entire response rather than
/// streaming, causing load failures. A proper localhost HTTP/1.1 server with
/// byte-range support is the standard workaround.
///
/// Requests are expected in the form:
///   GET /media?path=<url-encoded-absolute-path> HTTP/1.1
///   Range: bytes=START-END            ← optional, for seeking
///
/// The server binds to 127.0.0.1 on a random port chosen by the OS and
/// handles each connection in its own thread.
use std::fs::File;
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::net::TcpListener;

/// Start the media server. Returns the bound port.
pub fn start() -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").expect("Failed to bind media server");
    let port = listener.local_addr().expect("No local addr").port();

    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            std::thread::spawn(move || {
                if let Err(e) = handle(stream) {
                    eprintln!("[MediaServer] connection error: {}", e);
                }
            });
        }
    });

    port
}

fn handle(stream: std::net::TcpStream) -> std::io::Result<()> {
    let mut reader = BufReader::new(stream.try_clone()?);
    let mut writer = stream;

    let mut req_line = String::new();
    reader.read_line(&mut req_line)?;

    // Handle CORS preflight (browser may send OPTIONS before a range request)
    if req_line.starts_with("OPTIONS") {
        write!(
            writer,
            "HTTP/1.1 204 No Content\r\n\
             Access-Control-Allow-Origin: *\r\n\
             Access-Control-Allow-Headers: Range\r\n\
             Access-Control-Allow-Methods: GET, OPTIONS\r\n\r\n"
        )?;
        return Ok(());
    }

    let file_path = match parse_file_path(&req_line) {
        Some(p) => p,
        None => {
            write!(writer, "HTTP/1.1 400 Bad Request\r\nContent-Length: 0\r\n\r\n")?;
            return Ok(());
        }
    };

    let mut range_raw: Option<String> = None;
    loop {
        let mut line = String::new();
        reader.read_line(&mut line)?;
        if line.trim().is_empty() {
            break;
        }
        if line.to_lowercase().starts_with("range:") {
            range_raw = Some(line.trim().to_lowercase());
        }
    }

    let mut file = match File::open(&file_path) {
        Ok(f) => f,
        Err(_) => {
            write!(writer, "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n")?;
            return Ok(());
        }
    };
    let file_size = file.metadata()?.len();

    let (start, end, is_range) = if let Some(rh) = range_raw {
        // "range: bytes=START-END" or "range: bytes=START-"
        let val = rh.strip_prefix("range: bytes=").unwrap_or("");
        let mut parts = val.splitn(2, '-');
        let s: u64 = parts.next().and_then(|p| p.parse().ok()).unwrap_or(0);
        let e: u64 = parts
            .next()
            .and_then(|p| if p.is_empty() { None } else { p.parse().ok() })
            .unwrap_or(file_size.saturating_sub(1));
        (s, e.min(file_size.saturating_sub(1)), true)
    } else {
        (0, file_size.saturating_sub(1), false)
    };

    let content_length = end.saturating_sub(start) + 1;

    let ext = std::path::Path::new(&file_path)
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_lowercase();
    let content_type = match ext.as_str() {
        "mp4" => "video/mp4",
        "mp3" => "audio/mpeg",
        "wav" => "audio/wav",
        "webm" => "video/webm",
        _ => "application/octet-stream",
    };

    let status = if is_range { "206 Partial Content" } else { "200 OK" };
    write!(writer, "HTTP/1.1 {}\r\n", status)?;
    write!(writer, "Content-Type: {}\r\n", content_type)?;
    write!(writer, "Content-Length: {}\r\n", content_length)?;
    write!(writer, "Accept-Ranges: bytes\r\n")?;
    write!(writer, "Access-Control-Allow-Origin: *\r\n")?;
    if is_range {
        write!(
            writer,
            "Content-Range: bytes {}-{}/{}\r\n",
            start, end, file_size
        )?;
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

/// Extract the absolute file path from the request URL.
/// Expects: `GET /media?path=<url-encoded-path> HTTP/1.1`
fn parse_file_path(request_line: &str) -> Option<String> {
    let url = request_line.split_whitespace().nth(1)?;
    let query = url.split('?').nth(1)?;
    for kv in query.split('&') {
        if let Some(encoded) = kv.strip_prefix("path=") {
            return Some(url_decode(encoded));
        }
    }
    None
}

/// Minimal percent-decoding for file paths (%2F → /, %20 → space, etc.)
fn url_decode(s: &str) -> String {
    let mut result = String::with_capacity(s.len());
    let bytes = s.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Some(hex) = std::str::from_utf8(&bytes[i + 1..i + 3]).ok() {
                if let Ok(byte) = u8::from_str_radix(hex, 16) {
                    result.push(byte as char);
                    i += 3;
                    continue;
                }
            }
        } else if bytes[i] == b'+' {
            result.push(' ');
        } else {
            result.push(bytes[i] as char);
        }
        i += 1;
    }
    result
}
