//! Chunkers (R2): split notes and transcripts into passages of about
//! [`TARGET_TOKENS`] for embedding, each with an anchor for L8 links.
//!
//! **Notes** (Markdown): one section per heading (ATX `#` or setext), never
//! crossing a heading; a long section is cut at the best boundary inside the
//! window (blank line, line end, sentence end, space, in that order) with
//! about [`OVERLAP_TOKENS`] of overlap. Headings inside fenced code and
//! front matter are ignored. Each chunk keeps its heading path and the slug
//! the notebook finds the heading by: `slugify` of the heading's *rendered*
//! text, exactly as `src/lib/references.ts` (shared fixture
//! `src/lib/__fixtures__/heading_slugs.json`).
//!
//! **Transcripts**: consecutive segments as `[mm:ss] Speaker: text` lines
//! (the L4 format), grouped into windows of about [`TARGET_TOKENS`] and at
//! most [`MAX_WINDOW_SECS`], overlapping by one segment. Each chunk keeps
//! start/end seconds and its speakers; the anchor is `t=<floor(start)>`.
//!
//! **PDFs** (R7): the text of each page. Consecutive short pages are joined
//! up to [`TARGET_TOKENS`] (slides); a long page is cut like a note section.
//! A chunk never starts mid-page except inside one long page, so the anchor
//! `page=<first page>` opens the page where the passage starts.
//!
//! Tokens are estimated as in L4 (chars / 3, pessimistic).

use std::ops::Range;

use serde::{Deserialize, Serialize};

use crate::llm::context::{estimate_tokens, format_timestamp, speaker_label};

/// Bump when chunking changes: an index built by another version is stale
/// (scope §4.2).
pub const CHUNKER_VERSION: u32 = 1;
pub const TARGET_TOKENS: usize = 400;
pub const OVERLAP_TOKENS: usize = 50;
/// Upper bound on one transcript window (scope: about 2–3 minutes).
pub const MAX_WINDOW_SECS: f64 = 240.0;
/// Characters per estimated token (see `estimate_tokens`).
const CHARS_PER_TOKEN: usize = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ChunkKind {
    Note,
    Transcript,
    Pdf,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Chunk {
    pub kind: ChunkKind,
    /// The passage as stored and shown (notes: the original Markdown;
    /// transcripts: `[mm:ss] Speaker: text` lines).
    pub text: String,
    pub tokens: usize,
    /// Notes: rendered heading texts from the top level down (empty before
    /// the first heading).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub heading_path: Vec<String>,
    /// Notes: L8 anchor of the innermost heading (None before the first
    /// heading, or for a heading with no letters or digits).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub slug: Option<String>,
    /// Notes: 1-based line range of the chunk's own text (the overlap taken
    /// from the previous chunk is not counted).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lines: Option<(usize, usize)>,
    /// Transcripts: seconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end: Option<f64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub speakers: Vec<String>,
    /// PDFs: 1-based first and last page.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pages: Option<(u32, u32)>,
}

impl Chunk {
    /// URL fragment for an `adrianlm://open?path=…#…` link (L8): the heading
    /// slug, `t=<seconds>`, or `page=<n>`.
    pub fn anchor(&self) -> Option<String> {
        match self.kind {
            ChunkKind::Note => self.slug.clone(),
            ChunkKind::Transcript => self.start.map(|s| format!("t={}", s.max(0.0).floor() as u64)),
            ChunkKind::Pdf => self.pages.map(|(a, _)| format!("page={a}")),
        }
    }

    /// "p. 3" or "p. 3–5" (PDFs).
    pub fn page_label(&self) -> Option<String> {
        page_label(self.pages)
    }

    /// Text sent to the embedder: a short header (file name plus heading path
    /// or lecture time), then the passage (scope §4.1). Transcript lines lose
    /// their `[mm:ss] ` prefix here (the header has the range; with Whisper's
    /// short segments the times would be a large share of the text).
    pub fn embed_text(&self, file_name: &str) -> String {
        let body = match self.kind {
            ChunkKind::Note | ChunkKind::Pdf => self.text.clone(),
            ChunkKind::Transcript => self
                .text
                .lines()
                .map(|l| match l.strip_prefix('[').and_then(|r| r.split_once("] ")) {
                    Some((t, rest)) if t.bytes().all(|b| b.is_ascii_digit() || b == b':') => rest,
                    _ => l,
                })
                .collect::<Vec<_>>()
                .join("\n"),
        };
        let header = match self.kind {
            ChunkKind::Note if self.heading_path.is_empty() => file_name.to_string(),
            ChunkKind::Note => format!("{file_name} › {}", self.heading_path.join(" › ")),
            ChunkKind::Transcript => {
                let t = |s: Option<f64>| format_timestamp(s.unwrap_or(0.0)).trim_matches(['[', ']']).to_string();
                format!("{file_name} · {}–{}", t(self.start), t(self.end))
            }
            ChunkKind::Pdf => match self.page_label() {
                Some(p) => format!("{file_name} · {p}"),
                None => file_name.to_string(),
            },
        };
        format!("{header}\n\n{body}")
    }
}

// ---------------------------------------------------------------------------
// Slugs (must match `slugify` in src/lib/references.ts)
// ---------------------------------------------------------------------------

/// Heading text → anchor slug: lowercase, everything but letters, digits,
/// whitespace and hyphens removed, runs of whitespace/hyphens → one hyphen,
/// none at the ends. Mirrors the JS `[^\p{L}\p{N}\s-]` filter.
pub fn slugify(text: &str) -> String {
    let mut out = String::new();
    let mut sep = false;
    for c in text.trim().to_lowercase().chars() {
        if c.is_whitespace() || c == '\u{feff}' || c == '-' {
            sep = true;
        } else if c.is_alphabetic() || c.is_numeric() {
            if sep && !out.is_empty() {
                out.push('-');
            }
            sep = false;
            out.push(c);
        }
    }
    out
}

/// A heading's inline Markdown as the notebook renders it (its
/// `textContent`): emphasis and code markers dropped, links → their text,
/// images → nothing, autolinks → the URL, raw HTML tags dropped, escapes and
/// common entities resolved.
pub fn heading_text(md: &str) -> String {
    let mut out = String::new();
    inline_text(md, &mut out);
    out.trim().to_string()
}

fn inline_text(md: &str, out: &mut String) {
    let b = md.as_bytes();
    let mut i = 0;
    while i < md.len() {
        let rest = &md[i..];
        let c = rest.chars().next().expect("in bounds");
        match c {
            '\\' => {
                // Backslash escape of ASCII punctuation.
                match rest[1..].chars().next() {
                    Some(n) if n.is_ascii_punctuation() => {
                        out.push(n);
                        i += 2;
                    }
                    _ => {
                        out.push('\\');
                        i += 1;
                    }
                }
            }
            '`' => {
                let ticks = rest.bytes().take_while(|&x| x == b'`').count();
                let fence = &rest[..ticks];
                match rest[ticks..].find(fence) {
                    Some(end) => {
                        let code = &rest[ticks..ticks + end];
                        // CommonMark strips one space on each side if both are there.
                        let code = if code.len() >= 2 && code.starts_with(' ') && code.ends_with(' ') && !code.trim().is_empty() {
                            &code[1..code.len() - 1]
                        } else {
                            code
                        };
                        out.push_str(code);
                        i += ticks + end + ticks;
                    }
                    None => {
                        out.push_str(fence);
                        i += ticks;
                    }
                }
            }
            '!' if rest[1..].starts_with('[') => match link_at(&rest[1..]) {
                Some((_, len)) => i += 1 + len, // an image renders no text
                None => {
                    out.push('!');
                    i += 1;
                }
            },
            '[' => match link_at(rest) {
                Some((label, len)) => {
                    inline_text(label, out);
                    i += len;
                }
                None => {
                    out.push('[');
                    i += 1;
                }
            },
            '<' => match rest.find('>') {
                Some(end) if is_autolink(&rest[1..end]) => {
                    out.push_str(&rest[1..end]);
                    i += end + 1;
                }
                Some(end) if is_html_tag(&rest[1..end]) => i += end + 1,
                _ => {
                    out.push('<');
                    i += 1;
                }
            },
            '&' => match entity_at(rest) {
                Some((s, len)) => {
                    out.push_str(&s);
                    i += len;
                }
                None => {
                    out.push('&');
                    i += 1;
                }
            },
            // Emphasis / strikethrough markers: removed by `slugify` anyway,
            // and not part of the rendered text when they pair up.
            '*' | '~' => i += 1,
            '_' => {
                // Intraword `_` is literal (snake_case); at a word edge it is a marker.
                let prev = i.checked_sub(1).map(|p| b[p]);
                let next = b.get(i + 1).copied();
                let word = |x: Option<u8>| x.is_some_and(|x| x.is_ascii_alphanumeric());
                if word(prev) && word(next) {
                    out.push('_');
                }
                i += 1;
            }
            _ => {
                out.push(c);
                i += c.len_utf8();
            }
        }
    }
}

/// `[label](dest "title")` at the start of `s` → (label, byte length).
fn link_at(s: &str) -> Option<(&str, usize)> {
    let mut depth = 0usize;
    let mut close = None;
    let mut esc = false;
    for (k, ch) in s.char_indices() {
        if esc {
            esc = false;
            continue;
        }
        match ch {
            '\\' => esc = true,
            '[' => depth += 1,
            ']' => {
                depth -= 1;
                if depth == 0 {
                    close = Some(k);
                    break;
                }
            }
            _ => {}
        }
    }
    let close = close?;
    let after = &s[close + 1..];
    if !after.starts_with('(') {
        return None;
    }
    let mut depth = 0usize;
    for (k, ch) in after.char_indices() {
        match ch {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    return Some((&s[1..close], close + 1 + k + 1));
                }
            }
            _ => {}
        }
    }
    None
}

fn is_autolink(inner: &str) -> bool {
    let scheme_end = inner.find(':').unwrap_or(0);
    (scheme_end >= 2
        && inner[..scheme_end].chars().all(|c| c.is_ascii_alphanumeric() || "+.-".contains(c))
        && !inner.contains(char::is_whitespace))
        || (inner.contains('@') && !inner.contains(char::is_whitespace) && !inner.starts_with('@'))
}

fn is_html_tag(inner: &str) -> bool {
    let name = inner.strip_prefix('/').unwrap_or(inner);
    name.chars().next().is_some_and(|c| c.is_ascii_alphabetic())
        && name.chars().take_while(|c| !c.is_whitespace() && *c != '/').all(|c| c.is_ascii_alphanumeric() || c == '-')
}

/// `&amp;`, `&#233;`, `&#xE9;` and a few common names.
fn entity_at(s: &str) -> Option<(String, usize)> {
    let end = s.char_indices().take(12).find(|(_, c)| *c == ';')?.0;
    let body = &s[1..end];
    let ch = if let Some(num) = body.strip_prefix('#') {
        let n = match num.strip_prefix(['x', 'X']) {
            Some(hex) => u32::from_str_radix(hex, 16).ok()?,
            None => num.parse().ok()?,
        };
        char::from_u32(n)?
    } else {
        match body {
            "amp" => '&',
            "lt" => '<',
            "gt" => '>',
            "quot" => '"',
            "apos" => '\'',
            "nbsp" => '\u{a0}',
            "ndash" => '–',
            "mdash" => '—',
            _ => return None,
        }
    };
    Some((ch.to_string(), end + 1))
}

// ---------------------------------------------------------------------------
// Notes
// ---------------------------------------------------------------------------

struct Heading {
    /// First and last line (setext headings span two).
    first: usize,
    last: usize,
    level: usize,
    text: String,
}

/// `# Title` (up to 3 spaces of indent) → (level, inline text).
fn atx_heading(line: &str) -> Option<(usize, &str)> {
    let indent = line.len() - line.trim_start_matches(' ').len();
    if indent > 3 {
        return None;
    }
    let s = &line[indent..];
    let level = s.bytes().take_while(|&b| b == b'#').count();
    if !(1..=6).contains(&level) {
        return None;
    }
    let rest = &s[level..];
    if !rest.is_empty() && !rest.starts_with([' ', '\t']) {
        return None;
    }
    // Optional closing sequence: ` ##`.
    let mut text = rest.trim();
    let stripped = text.trim_end_matches('#');
    if stripped.len() != text.len() && (stripped.is_empty() || stripped.ends_with([' ', '\t'])) {
        text = stripped.trim_end();
    }
    Some((level, text))
}

fn fence_open(line: &str) -> Option<(u8, usize)> {
    let t = line.trim_start_matches(' ');
    if line.len() - t.len() > 3 {
        return None;
    }
    let ch = *t.as_bytes().first()?;
    if ch != b'`' && ch != b'~' {
        return None;
    }
    let n = t.bytes().take_while(|&b| b == ch).count();
    (n >= 3 && !(ch == b'`' && t[n..].contains('`'))).then_some((ch, n))
}

fn fence_closes(line: &str, ch: u8, n: usize) -> bool {
    let t = line.trim_start_matches(' ');
    line.len() - t.len() <= 3 && t.bytes().take_while(|&b| b == ch).count() >= n && t.trim_start_matches(ch as char).trim().is_empty()
}

/// `===` / `---` under a paragraph line.
fn setext_level(line: &str) -> Option<usize> {
    let t = line.trim_start_matches(' ');
    if line.len() - t.len() > 3 {
        return None;
    }
    let t = t.trim_end();
    if !t.is_empty() && t.bytes().all(|b| b == b'=') {
        Some(1)
    } else if !t.is_empty() && t.bytes().all(|b| b == b'-') {
        Some(2)
    } else {
        None
    }
}

/// A line that can be a one-line setext heading's text (not a list item,
/// quote, table row or indented code).
fn plain_paragraph_line(line: &str) -> bool {
    let t = line.trim_start();
    !t.is_empty()
        && line.len() - line.trim_start_matches(' ').len() <= 3
        && !t.starts_with(['>', '|', '-', '+', '*'])
        && !t.split_once(['.', ')']).is_some_and(|(n, r)| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()) && (r.is_empty() || r.starts_with(' ')))
}

/// Number of front-matter lines at the start (`---` … `---`/`...`), else 0.
fn front_matter_len(lines: &[&str]) -> usize {
    if lines.first().map(|l| l.trim_end()) != Some("---") {
        return 0;
    }
    lines
        .iter()
        .enumerate()
        .skip(1)
        .find(|(_, l)| matches!(l.trim_end(), "---" | "..."))
        .map_or(0, |(k, _)| k + 1)
}

fn find_headings(lines: &[&str], from: usize) -> Vec<Heading> {
    let mut out = Vec::new();
    let mut fence: Option<(u8, usize)> = None;
    for k in from..lines.len() {
        let line = lines[k];
        if let Some((ch, n)) = fence {
            if fence_closes(line, ch, n) {
                fence = None;
            }
            continue;
        }
        if let Some(f) = fence_open(line) {
            fence = Some(f);
            continue;
        }
        if let Some((level, text)) = atx_heading(line) {
            out.push(Heading { first: k, last: k, level, text: heading_text(text) });
            continue;
        }
        if let Some(level) = setext_level(line) {
            let prev_ok = k > from
                && plain_paragraph_line(lines[k - 1])
                && out.last().is_none_or(|h| h.last != k - 1)
                && atx_heading(lines[k - 1]).is_none()
                && fence_open(lines[k - 1]).is_none()
                // One-line paragraph only (a longer one would need full block parsing).
                && (k - 1 == from || lines[k - 2].trim().is_empty() || out.last().is_some_and(|h| h.last == k - 2));
            if prev_ok {
                out.push(Heading { first: k - 1, last: k, level, text: heading_text(lines[k - 1].trim()) });
            }
        }
    }
    out
}

/// Split a note into chunks. CRLF and a BOM are accepted.
pub fn chunk_note(source: &str) -> Vec<Chunk> {
    let source = source.strip_prefix('\u{feff}').unwrap_or(source).replace("\r\n", "\n");
    let lines: Vec<&str> = source.split('\n').collect();
    let start = front_matter_len(&lines);
    let headings = find_headings(&lines, start);

    // Sections: [start, h0), then each heading up to the next.
    let mut sections: Vec<(Range<usize>, usize, Option<usize>)> = Vec::new(); // lines, body start, heading index
    let first = headings.first().map_or(lines.len(), |h| h.first);
    sections.push((start..first, start, None));
    for (n, h) in headings.iter().enumerate() {
        let end = headings.get(n + 1).map_or(lines.len(), |x| x.first);
        sections.push((h.first..end, h.last + 1, Some(n)));
    }

    let mut out = Vec::new();
    let mut stack: Vec<(usize, String)> = Vec::new(); // (level, text)
    for (range, body_start, h) in sections {
        if let Some(n) = h {
            let h = &headings[n];
            while stack.last().is_some_and(|(l, _)| *l >= h.level) {
                stack.pop();
            }
            stack.push((h.level, h.text.clone()));
        }
        // A heading with no text under it adds only to its children's path.
        if lines[body_start.min(range.end)..range.end].iter().all(|l| l.trim().is_empty()) {
            continue;
        }
        let text = lines[range.clone()].join("\n");
        let path: Vec<String> = stack.iter().map(|(_, t)| t.clone()).filter(|t| !t.is_empty()).collect();
        let slug = h.map(|n| slugify(&headings[n].text)).filter(|s| !s.is_empty());
        for w in windows(&text, TARGET_TOKENS * CHARS_PER_TOKEN, OVERLAP_TOKENS * CHARS_PER_TOKEN) {
            let piece = &text[w.range.clone()];
            let line_of = |byte: usize| range.start + 1 + text[..byte].matches('\n').count();
            out.push(Chunk {
                kind: ChunkKind::Note,
                text: piece.to_string(),
                tokens: estimate_tokens(piece),
                heading_path: path.clone(),
                slug: slug.clone(),
                lines: Some((line_of(w.own_start), line_of(w.range.end))),
                start: None,
                end: None,
                speakers: Vec::new(),
                pages: None,
            });
        }
    }
    out
}

// ---------------------------------------------------------------------------
// PDFs
// ---------------------------------------------------------------------------

/// "p. 3" or "p. 3–5".
pub fn page_label(pages: Option<(u32, u32)>) -> Option<String> {
    pages.map(|(a, b)| if a == b { format!("p. {a}") } else { format!("p. {a}–{b}") })
}

/// A page's extracted text, tidied: ligatures spelled out, control
/// characters dropped, line ends trimmed, at most one blank line in a row.
pub fn clean_page(text: &str) -> String {
    let mut s = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            'ﬀ' => s.push_str("ff"),
            'ﬁ' => s.push_str("fi"),
            'ﬂ' => s.push_str("fl"),
            'ﬃ' => s.push_str("ffi"),
            'ﬄ' => s.push_str("ffl"),
            'ﬅ' | 'ﬆ' => s.push_str("st"),
            '\r' => s.push('\n'),
            '\u{a0}' => s.push(' '),
            c if c.is_control() && c != '\n' && c != '\t' => {}
            c => s.push(c),
        }
    }
    let mut out = String::with_capacity(s.len());
    let mut blank = 0;
    for line in s.split('\n') {
        let line = line.trim_end();
        if line.trim().is_empty() {
            blank += 1;
            continue;
        }
        if !out.is_empty() {
            out.push_str(if blank > 0 { "\n\n" } else { "\n" });
        }
        blank = 0;
        out.push_str(line);
    }
    out
}

fn pdf_chunk(text: &str, first: u32, last: u32) -> Chunk {
    Chunk {
        kind: ChunkKind::Pdf,
        text: text.to_string(),
        tokens: estimate_tokens(text),
        heading_path: Vec::new(),
        slug: None,
        lines: None,
        start: None,
        end: None,
        speakers: Vec::new(),
        pages: Some((first, last)),
    }
}

/// Pages (in order, page 1 first) → chunks. Pages without text are skipped.
pub fn chunk_pdf(pages: &[String]) -> Vec<Chunk> {
    let max_chars = TARGET_TOKENS * CHARS_PER_TOKEN;
    let mut out = Vec::new();
    // Short pages waiting to be joined: (page, text).
    let mut group: Vec<(u32, String)> = Vec::new();
    let mut group_chars = 0;
    let flush = |group: &mut Vec<(u32, String)>, group_chars: &mut usize, out: &mut Vec<Chunk>| {
        if let (Some((first, _)), Some((last, _))) = (group.first(), group.last()) {
            let text = group.iter().map(|(_, t)| t.as_str()).collect::<Vec<_>>().join("\n\n");
            out.push(pdf_chunk(&text, *first, *last));
        }
        group.clear();
        *group_chars = 0;
    };
    for (i, raw) in pages.iter().enumerate() {
        let n = i as u32 + 1;
        let text = clean_page(raw);
        if text.is_empty() {
            continue;
        }
        let chars = text.chars().count();
        if chars > max_chars {
            flush(&mut group, &mut group_chars, &mut out);
            for w in windows(&text, max_chars, OVERLAP_TOKENS * CHARS_PER_TOKEN) {
                out.push(pdf_chunk(&text[w.range], n, n));
            }
            continue;
        }
        if group_chars + chars + 2 > max_chars {
            flush(&mut group, &mut group_chars, &mut out);
        }
        group_chars += chars + 2;
        group.push((n, text));
    }
    flush(&mut group, &mut group_chars, &mut out);
    out
}

// ---------------------------------------------------------------------------
// Windows over text
// ---------------------------------------------------------------------------

struct Window {
    /// Byte range of the chunk, overlap included.
    range: Range<usize>,
    /// Where the chunk's own text starts (after the overlap).
    own_start: usize,
}

/// Byte index `n` chars after `from` (or the end).
fn advance(s: &str, from: usize, n: usize) -> usize {
    s[from..].char_indices().nth(n).map_or(s.len(), |(k, _)| from + k)
}

fn skip_ws(s: &str, from: usize) -> usize {
    from + (s[from..].len() - s[from..].trim_start().len())
}

fn trim_end_at(s: &str, start: usize, end: usize) -> usize {
    start + s[start..end].trim_end().len()
}

/// Positions in `s[lo..hi]` just after a sentence end (`.?!…` followed by
/// whitespace), in order.
fn sentence_ends(s: &str, lo: usize, hi: usize) -> Vec<usize> {
    let w = &s[lo..hi];
    let mut out = Vec::new();
    let mut it = w.char_indices().peekable();
    while let Some((k, c)) = it.next() {
        if matches!(c, '.' | '?' | '!' | '…' | '。') && it.peek().is_some_and(|(_, n)| n.is_whitespace()) {
            out.push(lo + k + c.len_utf8());
        }
    }
    out
}

/// Cut positions in `s[lo..hi]` for one boundary level, in order.
fn cuts(s: &str, lo: usize, hi: usize, level: usize) -> Vec<usize> {
    let w = &s[lo..hi];
    match level {
        0 => w.match_indices("\n\n").map(|(k, _)| lo + k).collect(),
        1 => w.match_indices('\n').map(|(k, _)| lo + k).collect(),
        2 => sentence_ends(s, lo, hi),
        _ => w.char_indices().filter(|(_, c)| c.is_whitespace()).map(|(k, _)| lo + k).collect(),
    }
}

/// Split `s` into windows of at most `max_chars` (trimmed), each cut at the
/// best boundary in its second half, the next starting up to `overlap_chars`
/// earlier at a sentence or word start.
fn windows(s: &str, max_chars: usize, overlap_chars: usize) -> Vec<Window> {
    let mut out = Vec::new();
    let mut start = skip_ws(s, 0);
    let mut own_start = start;
    while start < s.len() {
        let hard = advance(s, start, max_chars);
        if hard >= s.len() {
            let end = trim_end_at(s, start, s.len());
            if end > start {
                out.push(Window { range: start..end, own_start });
            }
            break;
        }
        let half = advance(s, start, max_chars / 2);
        let cut = (0..4)
            .find_map(|level| cuts(s, half, hard, level).into_iter().rev().find(|&p| p > start))
            // No boundary in the second half (one huge word): cut mid-word
            // rather than leave a tiny chunk.
            .unwrap_or(hard);
        let end = trim_end_at(s, start, cut);
        out.push(Window { range: start..end, own_start });

        // Overlap: earliest sentence start, else word start, in the last
        // `overlap_chars` before the cut.
        let mut zone = cut;
        for _ in 0..overlap_chars {
            match s[..zone].char_indices().next_back() {
                Some((k, _)) if k > start => zone = k,
                _ => break,
            }
        }
        let next = sentence_ends(s, zone, cut)
            .first()
            .copied()
            .or_else(|| cuts(s, zone, cut, 3).first().copied())
            .unwrap_or(cut);
        own_start = skip_ws(s, cut);
        start = skip_ws(s, next); // next > start: the zone never reaches `start`
        if start >= own_start {
            start = own_start;
        }
    }
    out
}

// ---------------------------------------------------------------------------
// Transcripts
// ---------------------------------------------------------------------------

struct Line {
    start: f64,
    end: f64,
    speaker: Option<String>,
    text: String,
    tokens: usize,
}

/// Transcript JSON (`{segments: [{start, end, text, speaker?}]}`) → chunks.
/// Segments without text are skipped; a segment longer than one window is
/// split, with times interpolated by position in its text.
pub fn chunk_transcript(data: &serde_json::Value) -> Result<Vec<Chunk>, String> {
    let segments = data.get("segments").and_then(|s| s.as_array()).ok_or("transcript has no segments")?;
    let max_chars = TARGET_TOKENS * CHARS_PER_TOKEN;
    let mut lines: Vec<Line> = Vec::new();
    for seg in segments {
        let text = seg.get("text").and_then(|v| v.as_str()).unwrap_or("").trim();
        if text.is_empty() {
            continue;
        }
        let s = seg.get("start").and_then(|v| v.as_f64()).unwrap_or(0.0).max(0.0);
        let e = seg.get("end").and_then(|v| v.as_f64()).unwrap_or(s).max(s);
        let speaker = seg.get("speaker").and_then(|v| v.as_str()).filter(|x| !x.is_empty()).map(speaker_label);
        let total = text.chars().count().max(1) as f64;
        // Room for the `[h:mm:ss] Speaker: ` prefix within one window.
        let prefix = 11 + speaker.as_ref().map_or(0, |sp| sp.chars().count() + 2);
        for w in windows(text, max_chars.saturating_sub(prefix).max(max_chars / 2), 0) {
            let at = |byte: usize| s + (e - s) * (text[..byte].chars().count() as f64 / total);
            let mut line = format_timestamp(at(w.range.start));
            line.push(' ');
            if let Some(sp) = &speaker {
                line.push_str(sp);
                line.push_str(": ");
            }
            line.push_str(&text[w.range.clone()]);
            lines.push(Line {
                start: at(w.range.start),
                end: at(w.range.end),
                speaker: speaker.clone(),
                tokens: estimate_tokens(&line) + 1,
                text: line,
            });
        }
    }

    let mut out = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        let mut j = i + 1;
        let mut tokens = lines[i].tokens;
        while j < lines.len() && tokens + lines[j].tokens <= TARGET_TOKENS && lines[j].end - lines[i].start <= MAX_WINDOW_SECS {
            tokens += lines[j].tokens;
            j += 1;
        }
        let window = &lines[i..j];
        let mut speakers: Vec<String> = Vec::new();
        for l in window {
            if let Some(sp) = &l.speaker {
                if !speakers.contains(sp) {
                    speakers.push(sp.clone());
                }
            }
        }
        let text = window.iter().map(|l| l.text.as_str()).collect::<Vec<_>>().join("\n");
        out.push(Chunk {
            kind: ChunkKind::Transcript,
            tokens: estimate_tokens(&text),
            text,
            heading_path: Vec::new(),
            slug: None,
            lines: None,
            start: Some(window[0].start),
            end: Some(window.iter().map(|l| l.end).fold(window[0].end, f64::max)),
            speakers,
            pages: None,
        });
        if j >= lines.len() {
            break;
        }
        // One segment of overlap, as long as the window holds more than one.
        i = if j - 1 > i { j - 1 } else { j };
    }
    Ok(out)
}

#[cfg(test)]
mod tests;
