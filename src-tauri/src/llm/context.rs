//! Context attach (L4).
//!
//! The frontend sends references, never file contents: a note path, a media
//! path for its transcript (optionally a time range), or an editor selection.
//! Rust reads the files through the workspace guard, applies the sensitive
//! deny-list (roadmap §4), formats everything into one system message and
//! fits it into the provider's context window.
//!
//! A selection is the one reference that carries text: it is what the user
//! highlighted in an open editor (possibly unsaved), not a file read. Its
//! path is only a label.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::{ChatMessage, LlmError};
use crate::transcript;
use crate::workspace::{is_denied_name, PathMode, WorkspaceState};

/// Files larger than this are refused (notes are small; this stops a stray
/// attach of a huge file from being read into memory).
const MAX_FILE_BYTES: u64 = 4 * 1024 * 1024;
/// Upper bound on a selection's text.
const MAX_SELECTION_CHARS: usize = 200_000;
/// Tokens kept free for the model's answer.
pub const RESERVED_OUTPUT_TOKENS: usize = 1024;
/// Tokens for the instructions and the tags around each source.
const FRAME_TOKENS: usize = 320;
const PER_SOURCE_TOKENS: usize = 40;
/// Context window assumed when a provider has none configured.
pub const DEFAULT_CONTEXT_WINDOW: usize = 16_384;

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum ContextRef {
    /// A text file (note) in the workspace.
    #[serde(rename_all = "camelCase")]
    File { path: String },
    /// The transcript of a media file, optionally limited to a time range.
    #[serde(rename_all = "camelCase")]
    Transcript {
        media_path: String,
        #[serde(default)]
        start_sec: Option<f64>,
        #[serde(default)]
        end_sec: Option<f64>,
    },
    /// Text the user selected in an editor. `path` is a label only.
    #[serde(rename_all = "camelCase")]
    Selection {
        #[serde(default)]
        path: Option<String>,
        text: String,
    },
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ContextItemReport {
    pub label: String,
    /// Estimated tokens of the full source.
    pub tokens: usize,
    /// Estimated tokens actually sent.
    pub used_tokens: usize,
    pub truncated: bool,
    /// Set when the source could not be used at all.
    pub error: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ContextReport {
    pub items: Vec<ContextItemReport>,
    pub context_window: usize,
    pub history_tokens: usize,
    /// Tokens left for context after history and the reserved answer.
    pub available_tokens: usize,
    pub used_tokens: usize,
    /// Something was cut or dropped, or the conversation itself is too long.
    pub over_budget: bool,
}

/// Rough token estimate: about 3 characters per token. Deliberately
/// pessimistic for English (≈4) so the window is not overrun.
pub fn estimate_tokens(text: &str) -> usize {
    text.chars().count().div_ceil(3)
}

fn history_tokens(messages: &[ChatMessage]) -> usize {
    messages.iter().map(|m| estimate_tokens(&m.content) + 4).sum()
}

/// `[mm:ss]`, or `[h:mm:ss]` from one hour.
pub fn format_timestamp(sec: f64) -> String {
    let s = sec.max(0.0).floor() as u64;
    let (h, m, s) = (s / 3600, (s % 3600) / 60, s % 60);
    if h > 0 { format!("[{h}:{m:02}:{s:02}]") } else { format!("[{m:02}:{s:02}]") }
}

/// "SPEAKER_01" → "Speaker 1"; other labels unchanged.
pub(crate) fn speaker_label(raw: &str) -> String {
    match raw.strip_prefix("SPEAKER_").and_then(|n| n.parse::<u32>().ok()) {
        Some(n) => format!("Speaker {}", n + 1),
        None => raw.to_string(),
    }
}

/// Transcript JSON (`{segments: [{start, end, text, speaker?}]}`) as
/// `[mm:ss] Speaker: text` lines, keeping segments that overlap the range.
pub fn format_transcript(data: &serde_json::Value, start: Option<f64>, end: Option<f64>) -> Result<String, String> {
    let segments = data
        .get("segments")
        .and_then(|s| s.as_array())
        .ok_or("transcript has no segments")?;
    let mut out = String::new();
    for seg in segments {
        let s = seg.get("start").and_then(|v| v.as_f64()).unwrap_or(0.0);
        let e = seg.get("end").and_then(|v| v.as_f64()).unwrap_or(s);
        if start.is_some_and(|a| e < a) || end.is_some_and(|b| s > b) {
            continue;
        }
        let text = seg.get("text").and_then(|v| v.as_str()).unwrap_or("").trim();
        if text.is_empty() {
            continue;
        }
        out.push_str(&format_timestamp(s));
        out.push(' ');
        if let Some(sp) = seg.get("speaker").and_then(|v| v.as_str()).filter(|s| !s.is_empty()) {
            out.push_str(&speaker_label(sp));
            out.push_str(": ");
        }
        out.push_str(text);
        out.push('\n');
    }
    if out.is_empty() {
        return Err("no transcript text in this range".into());
    }
    Ok(out)
}

/// Resolve `path` for reading into the model: must exist, lie inside the
/// workspace root (appDataDir is not allowed here), and no component of its
/// canonical path below the root may be on the deny-list.
pub fn resolve_for_context(ws: &WorkspaceState, path: &Path) -> Result<(PathBuf, String), String> {
    let resolved = ws.resolve_in_root(path, PathMode::Existing).map_err(|e| e.to_string())?;
    let root = ws.require_root().map_err(|e| e.to_string())?;
    let rel = resolved
        .strip_prefix(&root)
        .map_err(|_| "Only files in the open workspace can be attached".to_string())?;
    let comps: Vec<_> = rel.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect();
    for (i, name) in comps.iter().enumerate() {
        let is_last = i + 1 == comps.len();
        if is_denied_name(name, !is_last) || (is_last && resolved.is_dir()) {
            return Err(format!("{} cannot be attached", rel.display()));
        }
    }
    Ok((resolved.clone(), rel.display().to_string()))
}

/// A path cited in a reference link (L8), checked before it becomes clickable.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RefTarget {
    /// As cited.
    pub path: String,
    /// The file to open; None when the reference is not allowed or missing.
    pub abs: Option<String>,
}

/// Resolve a cited path: relative to the workspace root (absolute paths
/// inside it are accepted too), no `..`, an existing file, not on the
/// deny-list. Same rules as attaching a file.
pub fn check_ref(ws: &WorkspaceState, path: &str) -> Result<PathBuf, String> {
    if path.is_empty() || path.len() > 4096 || path.contains('\0') {
        return Err("invalid reference".into());
    }
    let p = Path::new(path);
    if p.components().any(|c| matches!(c, std::path::Component::ParentDir)) {
        return Err("invalid reference".into());
    }
    let root = ws.require_root().map_err(|e| e.to_string())?;
    let candidate = if p.is_absolute() { p.to_path_buf() } else { root.join(p) };
    let (abs, _) = resolve_for_context(ws, &candidate)?;
    if !abs.is_file() {
        return Err("not a file".into());
    }
    Ok(abs)
}

pub fn check_refs(ws: &WorkspaceState, paths: &[String]) -> Vec<RefTarget> {
    paths
        .iter()
        .map(|p| RefTarget { path: p.clone(), abs: check_ref(ws, p).ok().map(|a| a.display().to_string()) })
        .collect()
}

fn read_text(path: &Path) -> Result<String, String> {
    let meta = std::fs::metadata(path).map_err(|e| e.to_string())?;
    if meta.len() > MAX_FILE_BYTES {
        return Err(format!("file is larger than {} MB", MAX_FILE_BYTES / (1024 * 1024)));
    }
    let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
    String::from_utf8(bytes).map_err(|_| "not a text file".to_string())
}

fn file_name(p: &str) -> String {
    Path::new(p).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| p.to_string())
}

/// One loaded source, before budgeting.
struct Source {
    kind: &'static str,
    label: String,
    /// Workspace-relative path the model may cite (L8); None for selections.
    path: Option<String>,
    body: Result<String, String>,
}

/// Percent-encode a relative path for a reference link: unreserved
/// characters and `/` stay, everything else (spaces, accents, `#`, `?`) is
/// encoded, so the model can paste it into a Markdown link as is.
pub fn encode_ref_path(rel: &str) -> String {
    let mut out = String::with_capacity(rel.len());
    for b in rel.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~' | b'/') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn load(ws: &WorkspaceState, r: &ContextRef) -> Source {
    match r {
        ContextRef::File { path } => match resolve_for_context(ws, Path::new(path)) {
            Ok((abs, rel)) => Source { kind: "note", path: Some(rel.clone()), label: rel, body: read_text(&abs) },
            Err(e) => Source { kind: "note", label: file_name(path), path: None, body: Err(e) },
        },
        ContextRef::Transcript { media_path, start_sec, end_sec } => {
            let range = match (start_sec, end_sec) {
                (None, None) => String::new(),
                (a, b) => format!(
                    " {}–{}",
                    format_timestamp(a.unwrap_or(0.0)).trim_matches(['[', ']']),
                    b.map(|b| format_timestamp(b).trim_matches(['[', ']']).to_string()).unwrap_or_else(|| "end".into())
                ),
            };
            match resolve_for_context(ws, Path::new(media_path)) {
                Ok((abs, rel)) => Source {
                    kind: "transcript",
                    path: Some(rel.clone()),
                    label: format!("{rel} (transcript{range})"),
                    body: transcript::read_transcript(ws, &abs)
                        .map_err(|_| "no transcript yet; transcribe the file first".to_string())
                        .and_then(|data| format_transcript(&data, *start_sec, *end_sec)),
                },
                Err(e) => Source { kind: "transcript", label: file_name(media_path), path: None, body: Err(e) },
            }
        }
        ContextRef::Selection { path, text } => {
            let label = format!("Selection from {}", path.as_deref().map(file_name).unwrap_or_else(|| "editor".into()));
            let body = if text.trim().is_empty() {
                Err("empty selection".to_string())
            } else if text.chars().count() > MAX_SELECTION_CHARS {
                Err("selection is too long".to_string())
            } else {
                Ok(text.clone())
            };
            Source { kind: "selection", label, path: None, body }
        }
    }
}

/// Cut `text` to about `tokens` tokens on a line boundary when possible.
fn truncate_to_tokens(text: &str, tokens: usize) -> String {
    let max_chars = tokens * 3;
    let cut: String = text.chars().take(max_chars).collect();
    match cut.rfind('\n') {
        Some(i) if i > cut.len() / 2 => cut[..i + 1].to_string(),
        _ => cut,
    }
}

const PREAMBLE: &str = "The user attached the material below from their study workspace. \
Answer from it and name the source you used. If the material does not contain the answer, say that \
before answering from general knowledge. Transcript lines are \"[mm:ss] Speaker: text\".\n\
Cite the exact place you used as a Markdown link the user can click:\n\
- a note section: [Heading text](adrianlm://open?path=<path>#<slug>), where <slug> is the heading in \
lowercase with spaces as hyphens and punctuation removed (\"## Loss Functions!\" -> loss-functions);\n\
- a transcript moment: [12:30](adrianlm://open?path=<path>#t=750), with the time in seconds.\n\
Copy <path> exactly from the source's path attribute. Only link to the sources below.";

/// Load, budget and format the context. Returns the system message (None when
/// nothing usable was attached) and the report.
pub fn build(
    ws: &WorkspaceState,
    refs: &[ContextRef],
    history: &[ChatMessage],
    context_window: usize,
) -> (Option<String>, ContextReport) {
    let history_tokens = history_tokens(history);
    let reserved = RESERVED_OUTPUT_TOKENS + FRAME_TOKENS;
    let available = context_window.saturating_sub(history_tokens + reserved);
    let mut report = ContextReport {
        context_window,
        history_tokens,
        available_tokens: available,
        over_budget: history_tokens + RESERVED_OUTPUT_TOKENS > context_window,
        ..Default::default()
    };

    let mut remaining = available;
    let mut parts = Vec::new();
    for r in refs {
        let src = load(ws, r);
        let mut item = ContextItemReport { label: src.label.clone(), ..Default::default() };
        match src.body {
            Err(e) => item.error = Some(e),
            Ok(body) => {
                let full = estimate_tokens(&body);
                item.tokens = full;
                let room = remaining.saturating_sub(PER_SOURCE_TOKENS);
                if room == 0 {
                    item.truncated = true;
                    item.error = Some("left out: context window is full".into());
                    report.over_budget = true;
                } else {
                    let text = if full > room {
                        item.truncated = true;
                        report.over_budget = true;
                        let mut t = truncate_to_tokens(&body, room.saturating_sub(15));
                        t.push_str(&format!("\n[… truncated: about {} of {} tokens left out]\n", full - estimate_tokens(&t), full));
                        t
                    } else {
                        body
                    };
                    item.used_tokens = estimate_tokens(&text);
                    remaining = remaining.saturating_sub(item.used_tokens + PER_SOURCE_TOKENS);
                    report.used_tokens += item.used_tokens;
                    let attr = src.label.replace('"', "'");
                    let path_attr = src.path.as_deref().map(|p| format!(" path=\"{}\"", encode_ref_path(p))).unwrap_or_default();
                    parts.push(format!(
                        "<source kind=\"{}\" name=\"{}\"{path_attr}>\n{}\n</source>",
                        src.kind,
                        attr,
                        text.trim_end()
                    ));
                }
            }
        }
        report.items.push(item);
    }

    let message = (!parts.is_empty()).then(|| format!("{PREAMBLE}\n\n{}", parts.join("\n\n")));
    (message, report)
}

/// A passage found by searching the course (R5), already checked with the
/// attach guard by the search.
#[derive(Debug, Clone, PartialEq)]
pub struct Passage {
    /// `note` or `transcript`.
    pub kind: &'static str,
    /// "week3/notes.md › Week 3 › Rank" or "week6/lecture.mp4 · 10:00–14:00".
    pub label: String,
    /// Workspace-relative path (the media file for transcripts).
    pub path: String,
    /// L8 fragment: heading slug or `t=<seconds>`.
    pub anchor: Option<String>,
    pub text: String,
}

/// Tokens for the passages' instructions; budget passages with this taken off.
pub const PASSAGES_FRAME_TOKENS: usize = 340;
/// Tokens for the tags around one passage.
pub const PER_PASSAGE_TOKENS: usize = PER_SOURCE_TOKENS + 20;

/// Tokens left for passages after the history, the answer reserve and the
/// attachments in `report`.
pub fn room_for_passages(report: &ContextReport) -> usize {
    let attached = report.items.iter().filter(|i| i.used_tokens > 0).count();
    report
        .available_tokens
        .saturating_sub(report.used_tokens + attached * PER_SOURCE_TOKENS + PASSAGES_FRAME_TOKENS)
}

/// The L8 link for a passage.
pub fn passage_link(path: &str, anchor: Option<&str>) -> String {
    match anchor {
        Some(a) => format!("adrianlm://open?path={}#{}", encode_ref_path(path), a),
        None => format!("adrianlm://open?path={}", encode_ref_path(path)),
    }
}

const PASSAGES_PREAMBLE: &str = "The passages below were found by searching the user's course \"{course}\" for their latest \
question. Use the ones that answer it and ignore the rest. If none of them answers it, say that the course material \
does not seem to cover it before answering from general knowledge.\n\
Cite every passage you use with a Markdown link the user can click: the link text in square brackets, then its \
cite attribute in parentheses, for example [Matrix rank](adrianlm://open?path=week3/notes.md#matrix-rank). Transcript lines are \
\"[mm:ss] Speaker: text\"; to point at one moment, write the time as a link with the seconds after #t=, for example \
[12:30](adrianlm://open?path=<path>#t=750) with <path> copied from the passage, never a bare [12:30]. \
A PDF passage's cite link opens its first page; for another page of that PDF, change the number after #page=. \
Only link to passages and sources given here.";

/// The passages as a block of the system message. With no passages it tells
/// the model the search found nothing.
pub fn format_passages(course: &str, passages: &[Passage]) -> String {
    let course = course.replace('"', "'");
    if passages.is_empty() {
        return format!(
            "Searching the user's course \"{course}\" for their latest question found no passages. Say that the course \
material does not seem to cover it before answering from general knowledge."
        );
    }
    let mut out = PASSAGES_PREAMBLE.replace("{course}", &course);
    for (i, p) in passages.iter().enumerate() {
        out.push_str(&format!(
            "\n\n<passage n=\"{}\" kind=\"{}\" name=\"{}\" path=\"{}\" cite=\"{}\">\n{}\n</passage>",
            i + 1,
            p.kind,
            p.label.replace('"', "'"),
            encode_ref_path(&p.path),
            passage_link(&p.path, p.anchor.as_deref()),
            p.text.trim_end()
        ));
    }
    out
}

/// Validates refs before any work (counts, sizes).
pub fn validate_refs(refs: &[ContextRef]) -> Result<(), LlmError> {
    if refs.len() > 32 {
        return Err(LlmError::Invalid("Too many attachments (max 32)".into()));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::llm::Role;
    use crate::workspace::test_workspace;
    use serde_json::json;
    use std::fs;

    fn file(p: &Path) -> ContextRef {
        ContextRef::File { path: p.display().to_string() }
    }

    #[test]
    fn timestamps_and_transcript_lines() {
        assert_eq!(format_timestamp(0.0), "[00:00]");
        assert_eq!(format_timestamp(75.9), "[01:15]");
        assert_eq!(format_timestamp(3725.0), "[1:02:05]");

        let t = json!({ "segments": [
            { "start": 0.0, "end": 4.0, "text": " Welcome. ", "speaker": "SPEAKER_00" },
            { "start": 65.0, "end": 70.0, "text": "Gradients.", "speaker": null },
            { "start": 130.0, "end": 140.0, "text": "Questions?", "speaker": "Ana" },
            { "start": 140.0, "end": 141.0, "text": "  " }
        ]});
        assert_eq!(
            format_transcript(&t, None, None).unwrap(),
            "[00:00] Speaker 1: Welcome.\n[01:05] Gradients.\n[02:10] Ana: Questions?\n"
        );
        // Range keeps overlapping segments only.
        assert_eq!(format_transcript(&t, Some(60.0), Some(100.0)).unwrap(), "[01:05] Gradients.\n");
        assert!(format_transcript(&t, Some(500.0), None).is_err());
        assert!(format_transcript(&json!({}), None, None).is_err());
    }

    #[test]
    fn deny_list_outside_root_and_app_data_are_refused() {
        let (tmp, root, ws) = test_workspace();
        fs::create_dir_all(root.join("notes")).unwrap();
        fs::create_dir_all(root.join(".git")).unwrap();
        fs::create_dir_all(root.join("sub/.adrianlm")).unwrap();
        for f in ["notes/a.md", ".env", ".env.local", "server.pem", "id_rsa", ".git/config", "sub/.adrianlm/chat.json"] {
            fs::write(root.join(f), "x").unwrap();
        }
        assert_eq!(resolve_for_context(&ws, &root.join("notes/a.md")).unwrap().1, "notes/a.md");
        for f in [".env", ".env.local", "server.pem", "id_rsa", ".git/config", "sub/.adrianlm/chat.json"] {
            assert!(resolve_for_context(&ws, &root.join(f)).is_err(), "{f} must be refused");
        }
        // A symlink with an innocent name pointing at a denied file.
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(root.join(".env"), root.join("notes/innocent.md")).unwrap();
            assert!(resolve_for_context(&ws, &root.join("notes/innocent.md")).is_err());
        }
        // Folders, appDataDir, outside the root.
        assert!(resolve_for_context(&ws, &root.join("notes")).is_err());
        let app_data = tmp.path().canonicalize().unwrap().join("appdata");
        fs::write(app_data.join("llm_providers.json"), "{}").unwrap();
        assert!(resolve_for_context(&ws, &app_data.join("llm_providers.json")).is_err());
        let outside = tmp.path().join("outside.md");
        fs::write(&outside, "x").unwrap();
        assert!(resolve_for_context(&ws, &outside).is_err());
    }

    #[test]
    fn builds_one_system_message_with_all_sources() {
        let (_tmp, root, ws) = test_workspace();
        fs::write(root.join("week1.md"), "# Week 1\nLoss functions.").unwrap();
        fs::write(root.join("lecture.mp4"), "").unwrap();
        fs::write(
            root.join("lecture.transcription.json"),
            json!({ "segments": [{ "start": 5.0, "end": 9.0, "text": "Hi", "speaker": "SPEAKER_01" }] }).to_string(),
        )
        .unwrap();
        fs::write(root.join(".env"), "SECRET=1").unwrap();

        let refs = vec![
            file(&root.join("week1.md")),
            ContextRef::Transcript { media_path: root.join("lecture.mp4").display().to_string(), start_sec: None, end_sec: None },
            ContextRef::Selection { path: Some(root.join("week1.md").display().to_string()), text: "Loss functions.".into() },
            file(&root.join(".env")),
            file(&root.join("missing.md")),
        ];
        let (msg, report) = build(&ws, &refs, &[], 16_384);
        let msg = msg.unwrap();
        assert!(msg.contains("<source kind=\"note\" name=\"week1.md\" path=\"week1.md\">\n# Week 1\nLoss functions.\n</source>"));
        assert!(msg.contains("<source kind=\"transcript\" name=\"lecture.mp4 (transcript)\" path=\"lecture.mp4\">\n[00:05] Speaker 2: Hi\n</source>"));
        assert!(msg.contains("adrianlm://open?path=<path>#t=750"));
        assert!(msg.contains("<source kind=\"selection\" name=\"Selection from week1.md\">"));
        assert!(!msg.contains("SECRET"));
        assert_eq!(report.items.len(), 5);
        assert!(report.items[3].error.is_some() && report.items[4].error.is_some());
        assert!(!report.over_budget);
        assert_eq!(report.used_tokens, report.items.iter().map(|i| i.used_tokens).sum::<usize>());

        // Transcript of a media file that was never transcribed.
        fs::write(root.join("other.mp3"), "").unwrap();
        let (_, r) = build(
            &ws,
            &[ContextRef::Transcript { media_path: root.join("other.mp3").display().to_string(), start_sec: None, end_sec: None }],
            &[],
            16_384,
        );
        assert!(r.items[0].error.as_deref().unwrap().contains("transcribe"));
    }

    #[test]
    fn over_budget_truncates_then_drops_and_warns() {
        let (_tmp, root, ws) = test_workspace();
        let long: String = (0..3000).map(|i| format!("line {i} of a long lecture note\n")).collect();
        fs::write(root.join("long.md"), &long).unwrap();
        fs::write(root.join("short.md"), "short").unwrap();
        let window = 4096;
        let (msg, report) = build(&ws, &[file(&root.join("long.md")), file(&root.join("short.md"))], &[], window);
        let msg = msg.unwrap();
        assert!(report.over_budget);
        assert!(report.items[0].truncated && report.items[0].used_tokens < report.items[0].tokens);
        assert!(msg.contains("[… truncated: about"));
        assert!(report.items[1].error.as_deref().unwrap().contains("context window is full"));
        // Everything sent fits the window with the answer reserve.
        assert!(estimate_tokens(&msg) + RESERVED_OUTPUT_TOKENS <= window, "{}", estimate_tokens(&msg));

        // A conversation longer than the window is flagged even without attachments.
        let history = vec![ChatMessage { role: Role::User, content: "x".repeat(20_000) }];
        let (msg, report) = build(&ws, &[], &history, window);
        assert!(msg.is_none() && report.over_budget && report.available_tokens == 0);
    }

    #[test]
    fn frame_reserve_covers_the_preamble() {
        assert!(estimate_tokens(PREAMBLE) + 40 <= FRAME_TOKENS, "{}", estimate_tokens(PREAMBLE));
    }

    /// L9: @-mention offers the M2 index. Every file it lists must pass the
    /// attach guard, and nothing on the deny-list may be listed.
    #[test]
    fn mention_index_agrees_with_the_attach_guard() {
        let (_tmp, root, ws) = test_workspace();
        for f in [
            "notes.md", "week 1/lecture 1.mp4", "week 1/Café.md", ".env", ".env.local", "week 1/.env",
            "cert.pem", "server.key", "id_rsa", "id_ed25519.pub", ".ssh/config", ".git/HEAD",
            "week 1/.adrianlm/chats/a.json", "node_modules/x.md",
        ] {
            let p = root.join(f);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, "x").unwrap();
        }
        let canon = ws.require_root().unwrap();
        let list = crate::file_index::list_files(&canon, crate::file_index::MAX_ENTRIES);
        let files: Vec<&str> = list
            .entries
            .iter()
            .filter(|e| e.kind == crate::file_index::EntryKind::File)
            .map(|e| e.rel_path.as_str())
            .collect();
        assert_eq!(files, ["notes.md", "week 1/Café.md", "week 1/lecture 1.mp4"]);
        for rel in files {
            let (_, r) = resolve_for_context(&ws, &canon.join(rel)).unwrap_or_else(|e| panic!("{rel}: {e}"));
            assert_eq!(r, rel);
        }
    }

    #[test]
    fn cited_paths_are_checked_like_attachments() {
        let (_tmp, root, ws) = test_workspace();
        fs::create_dir_all(root.join("Week 1/.git")).unwrap();
        fs::write(root.join("Week 1/notes é.md"), "x").unwrap();
        fs::write(root.join("Week 1/.git/config"), "x").unwrap();
        fs::write(root.join(".env"), "x").unwrap();
        let outside = root.parent().unwrap().join("outside.md");
        fs::write(&outside, "x").unwrap();
        std::os::unix::fs::symlink(&outside, root.join("link.md")).unwrap();

        let ok = check_ref(&ws, "Week 1/notes é.md").unwrap();
        assert_eq!(ok, root.join("Week 1/notes é.md"));
        assert_eq!(check_ref(&ws, &root.join("Week 1/notes é.md").display().to_string()).unwrap(), ok);
        for bad in ["", ".env", "Week 1/.git/config", "Week 1", "missing.md", "../outside.md", "Week 1/../.env", "link.md"] {
            assert!(check_ref(&ws, bad).is_err(), "{bad:?}");
        }
        assert!(check_ref(&ws, &outside.display().to_string()).is_err());

        let r = check_refs(&ws, &["Week 1/notes é.md".into(), ".env".into()]);
        assert!(r[0].abs.is_some() && r[1].abs.is_none());
        assert_eq!(encode_ref_path("Week 1/notes é.md"), "Week%201/notes%20%C3%A9.md");
    }

    #[test]
    fn ref_wire_format() {
        let r: Vec<ContextRef> = serde_json::from_str(
            r#"[{"kind":"file","path":"/w/a.md"},
                {"kind":"transcript","mediaPath":"/w/l.mp4","startSec":60,"endSec":null},
                {"kind":"selection","path":null,"text":"x"}]"#,
        )
        .unwrap();
        assert_eq!(r[1], ContextRef::Transcript { media_path: "/w/l.mp4".into(), start_sec: Some(60.0), end_sec: None });
        assert!(serde_json::from_str::<ContextRef>(r#"{"kind":"shell","cmd":"rm"}"#).is_err());
    }

    #[test]
    fn passages_block_and_room() {
        let p = Passage {
            kind: "note",
            label: "Álgebra/week 3/notas.md › Rango \"r\"".into(),
            path: "Álgebra/week 3/notas.md".into(),
            anchor: Some("rango-r".into()),
            text: "El rango es…\n\n".into(),
        };
        let b = format_passages("Ál\"gebra", std::slice::from_ref(&p));
        assert!(b.starts_with("The passages below were found by searching the user's course \"Ál'gebra\""));
        assert!(b.contains(
            "<passage n=\"1\" kind=\"note\" name=\"Álgebra/week 3/notas.md › Rango 'r'\" path=\"%C3%81lgebra/week%203/notas.md\" \
cite=\"adrianlm://open?path=%C3%81lgebra/week%203/notas.md#rango-r\">\nEl rango es…\n</passage>"
        ));
        assert_eq!(passage_link("a.mp4", None), "adrianlm://open?path=a.mp4");
        assert!(format_passages("LA", &[]).contains("found no passages"));
        assert!(estimate_tokens(PASSAGES_PREAMBLE) + 10 < PASSAGES_FRAME_TOKENS);

        // Room: what attachments leave, minus their tags and the passages' frame.
        let report = ContextReport {
            available_tokens: 5000,
            used_tokens: 1000,
            items: vec![ContextItemReport { used_tokens: 1000, ..Default::default() }, ContextItemReport::default()],
            ..Default::default()
        };
        assert_eq!(room_for_passages(&report), 5000 - 1000 - PER_SOURCE_TOKENS - PASSAGES_FRAME_TOKENS);
        assert_eq!(room_for_passages(&ContextReport::default()), 0);
    }
}
