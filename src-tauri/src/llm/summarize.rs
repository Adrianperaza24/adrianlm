//! Transcript summary (roadmap L5): map-reduce over a transcript too long
//! for one request.
//!
//! 1. **Map**: the formatted transcript (`[mm:ss] text` lines) is split on
//!    line boundaries into parts of at most ~6k estimated tokens (less on a
//!    small context window), balanced so the last part is not a scrap. Each
//!    part becomes bullet notes with timestamps (≤ ~1k tokens out).
//! 2. **Reduce**: only if the notes together are still too long for the final
//!    request; consecutive notes are merged in groups, repeatedly.
//! 3. **Final**: one streamed request turns the notes (or, for a short
//!    transcript, the transcript itself) into the summary.
//!
//! Map and reduce answers are collected, not shown; progress is reported per
//! step. Thinking is switched off where the protocol allows (`think: false`):
//! small local models otherwise spend the output budget reasoning, or put the
//! reasoning into the answer.

use std::future::Future;
use std::pin::Pin;

use reqwest::Client;
use serde::Serialize;
use tokio_util::sync::CancellationToken;

use super::context::estimate_tokens;
use super::{stream_chat, Channel, ChatMessage, ChatOutcome, ChatRequest, LlmError, Provider, Role, Usage};

/// Transcript tokens per map step (roadmap: ~6k in, ~1k out).
pub const MAP_INPUT_TOKENS: usize = 6000;
pub const MAP_OUTPUT_TOKENS: u32 = 1024;
pub const FINAL_OUTPUT_TOKENS: u32 = 2048;
/// System prompt plus framing, per request.
const PROMPT_OVERHEAD: usize = 400;
/// Below this per-part budget the window is too small to be useful.
const MIN_PART_TOKENS: usize = 1000;
/// Reduce rounds before giving up (each round at least halves the notes).
const MAX_REDUCE_ROUNDS: usize = 4;

const MAP_SYSTEM: &str = "You are taking study notes on one part of a lecture transcript. \
Each transcript line starts with a [mm:ss] timestamp.\n\
Write concise Markdown bullet notes covering every key concept, definition, example, formula and result, \
and any announcement (deadlines, assignments, exams). Start each bullet with the timestamp where the point \
begins, e.g. \"- [12:30] ...\". Use only what the transcript says. No introduction and no closing remarks. \
Write in the language of the transcript.";

const REDUCE_SYSTEM: &str = "You merge study notes taken on consecutive parts of a lecture into one shorter \
set of notes. Keep the important points and their [timestamps], merge repeated points, drop filler. \
Markdown bullets only, no introduction. Write in the language of the notes.";

const FINAL_FORMAT: &str = "Write Markdown in this shape:\n\
## Summary\n\
A short overview paragraph (2-4 sentences) of what the lecture covers.\n\
### <one heading per main topic, in lecture order>\n\
- Key points as bullets, each ending with its [timestamp].\n\
### Key terms\n\
- **term**: one-line definition.\n\
Add a final \"### Announcements\" section only if deadlines, assignments or exams were mentioned.\n\
Use only the information given; do not invent facts. No text before the heading. \
Write in the language of the source.";

/// One transcript part.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Part {
    pub text: String,
    /// Timestamp of the first and last line, e.g. `12:30` (empty if none).
    pub start: String,
    pub end: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Budget {
    /// Transcript tokens per map request.
    pub part: usize,
    /// Notes tokens the final (and each reduce) request may take.
    pub notes: usize,
}

/// Per-request budgets for a context window.
pub fn budget(window: usize) -> Result<Budget, String> {
    let part = MAP_INPUT_TOKENS.min(window.saturating_sub(MAP_OUTPUT_TOKENS as usize + PROMPT_OVERHEAD));
    let notes = window.saturating_sub(FINAL_OUTPUT_TOKENS as usize + PROMPT_OVERHEAD);
    if part < MIN_PART_TOKENS || notes < MIN_PART_TOKENS {
        return Err(format!(
            "The {window}-token context window is too small to summarize; raise it in AI Providers (8192 or more)."
        ));
    }
    Ok(Budget { part, notes })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Stage {
    Map,
    Reduce,
    Final,
}

/// Reported before each step and once a stage completes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Progress {
    pub stage: Stage,
    /// Steps of this stage finished.
    pub done: usize,
    pub total: usize,
}

fn line_timestamp(line: &str) -> Option<&str> {
    let rest = line.strip_prefix('[')?;
    let end = rest.find(']')?;
    let ts = &rest[..end];
    ts.bytes().all(|b| b.is_ascii_digit() || b == b':').then_some(ts)
}

/// Lines no longer than `max` tokens (a pathological long line is cut).
fn bounded_lines(text: &str, max: usize) -> Vec<String> {
    let max_chars = max * 3;
    let mut out = Vec::new();
    for line in text.lines().filter(|l| !l.trim().is_empty()) {
        if estimate_tokens(line) <= max {
            out.push(line.to_string());
            continue;
        }
        let chars: Vec<char> = line.chars().collect();
        out.extend(chars.chunks(max_chars).map(|c| c.iter().collect::<String>()));
    }
    out
}

/// Split on line boundaries into parts of at most `max` estimated tokens,
/// evened out so the parts are of similar size.
pub fn split_transcript(text: &str, max: usize) -> Vec<Part> {
    let lines = bounded_lines(text, max);
    let cost = |l: &String| estimate_tokens(l) + 1; // + newline
    let total: usize = lines.iter().map(cost).sum();
    if total == 0 {
        return Vec::new();
    }
    let n = total.div_ceil(max);
    let target = total.div_ceil(n);

    let mut parts: Vec<Vec<String>> = Vec::new();
    let mut cur: Vec<String> = Vec::new();
    let mut cur_tokens = 0;
    for line in lines {
        let t = cost(&line);
        let over_max = cur_tokens + t > max;
        let over_target = cur_tokens + t > target && parts.len() + 1 < n;
        if !cur.is_empty() && (over_max || over_target) {
            parts.push(std::mem::take(&mut cur));
            cur_tokens = 0;
        }
        cur_tokens += t;
        cur.push(line);
    }
    if !cur.is_empty() {
        parts.push(cur);
    }

    parts
        .into_iter()
        .map(|lines| {
            let start = lines.iter().find_map(|l| line_timestamp(l)).unwrap_or("").to_string();
            let end = lines.iter().rev().find_map(|l| line_timestamp(l)).unwrap_or("").to_string();
            let mut text = lines.join("\n");
            text.push('\n');
            Part { text, start, end }
        })
        .collect()
}

/// Drop `<think>…</think>` blocks some models put into the answer itself
/// (an unclosed block runs to the end).
pub fn strip_think(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(i) = rest.find("<think>") {
        out.push_str(&rest[..i]);
        match rest[i..].find("</think>") {
            Some(j) => rest = &rest[i + j + "</think>".len()..],
            None => {
                rest = "";
                break;
            }
        }
    }
    out.push_str(rest);
    out.trim().to_string()
}

fn range_label(start: &str, end: &str) -> String {
    match (start.is_empty(), end.is_empty()) {
        (true, _) => String::new(),
        (false, true) => format!(" ({start})"),
        (false, false) => format!(" ({start}–{end})"),
    }
}

fn sys(content: &str) -> ChatMessage {
    ChatMessage { role: Role::System, content: content.to_string() }
}

fn user(content: String) -> ChatMessage {
    ChatMessage { role: Role::User, content }
}

/// Map request for part `i` (0-based) of `n`.
pub fn map_request(model: &str, title: &str, part: &Part, i: usize, n: usize) -> ChatRequest {
    ChatRequest {
        model: model.to_string(),
        messages: vec![
            sys(MAP_SYSTEM),
            user(format!(
                "Lecture: {title}\nPart {} of {n}{}:\n\n{}",
                i + 1,
                range_label(&part.start, &part.end),
                part.text
            )),
        ],
        max_tokens: Some(MAP_OUTPUT_TOKENS),
        think: Some(false),
    }
}

fn reduce_request(model: &str, title: &str, notes: &[String]) -> ChatRequest {
    ChatRequest {
        model: model.to_string(),
        messages: vec![sys(REDUCE_SYSTEM), user(format!("Lecture: {title}\n\n{}", notes.join("\n\n")))],
        max_tokens: Some(MAP_OUTPUT_TOKENS),
        think: Some(false),
    }
}

/// Final request from notes, or from the transcript when it fit in one part.
pub fn final_request(model: &str, title: &str, source: &str, from_transcript: bool) -> ChatRequest {
    let what = if from_transcript {
        "You write the summary of a lecture from its transcript (lines start with [mm:ss] timestamps)."
    } else {
        "You write the summary of a lecture from study notes taken on its parts, in order."
    };
    ChatRequest {
        model: model.to_string(),
        messages: vec![sys(&format!("{what}\n{FINAL_FORMAT}")), user(format!("Lecture: {title}\n\n{source}"))],
        max_tokens: Some(FINAL_OUTPUT_TOKENS),
        think: Some(false),
    }
}

/// Consecutive groups of at most `max` estimated tokens (a single note larger
/// than `max` is a group on its own).
fn group_notes(notes: &[String], max: usize) -> Vec<Vec<String>> {
    let mut groups: Vec<Vec<String>> = Vec::new();
    let mut cur: Vec<String> = Vec::new();
    let mut cur_tokens = 0;
    for n in notes {
        let t = estimate_tokens(n) + 2;
        if !cur.is_empty() && cur_tokens + t > max {
            groups.push(std::mem::take(&mut cur));
            cur_tokens = 0;
        }
        cur_tokens += t;
        cur.push(n.clone());
    }
    if !cur.is_empty() {
        groups.push(cur);
    }
    groups
}

fn notes_tokens(notes: &[String]) -> usize {
    notes.iter().map(|n| estimate_tokens(n) + 2).sum()
}

fn add_usage(total: &mut Usage, u: &Option<Usage>) {
    if let Some(u) = u {
        if let Some(i) = u.input_tokens {
            *total.input_tokens.get_or_insert(0) += i;
        }
        if let Some(o) = u.output_tokens {
            *total.output_tokens.get_or_insert(0) += o;
        }
    }
}

pub type DeltaFn<'a> = dyn FnMut(Channel, &str) + Send + 'a;
pub type CompleteFuture<'a> = Pin<Box<dyn Future<Output = Result<ChatOutcome, LlmError>> + Send + 'a>>;

/// One chat request. Implemented over HTTP by [`HttpCompleter`]; tests use a
/// scripted one.
pub trait Complete: Send {
    fn complete<'a>(&'a mut self, req: ChatRequest, on_delta: &'a mut DeltaFn<'_>) -> CompleteFuture<'a>;
}

/// [`stream_chat`] with a fallback for servers that reject the `think` flag.
pub struct HttpCompleter<'p> {
    pub client: Client,
    pub provider: &'p dyn Provider,
    pub cancel: CancellationToken,
    /// Set once the server refused `think`; later requests leave it out.
    pub no_think: bool,
}

impl Complete for HttpCompleter<'_> {
    fn complete<'a>(&'a mut self, mut req: ChatRequest, on_delta: &'a mut DeltaFn<'_>) -> CompleteFuture<'a> {
        Box::pin(async move {
            if self.no_think {
                req.think = None;
            }
            let first = stream_chat(&self.client, self.provider, &req, &self.cancel, &mut *on_delta).await;
            match first {
                Err(LlmError::Api { message, .. })
                    if req.think.is_some() && message.to_ascii_lowercase().contains("think") =>
                {
                    self.no_think = true;
                    req.think = None;
                    stream_chat(&self.client, self.provider, &req, &self.cancel, &mut *on_delta).await
                }
                other => other,
            }
        })
    }
}

/// Collect one non-shown answer. `None` if cancelled.
async fn collect<C: Complete>(c: &mut C, req: ChatRequest, usage: &mut Usage) -> Result<Option<String>, LlmError> {
    let mut text = String::new();
    let mut on = |ch: Channel, d: &str| {
        if ch == Channel::Content {
            text.push_str(d);
        }
    };
    let out = c.complete(req, &mut on).await?;
    add_usage(usage, &out.usage);
    if out.cancelled {
        return Ok(None);
    }
    Ok(Some(strip_think(&text)))
}

fn cancelled(usage: Usage) -> ChatOutcome {
    ChatOutcome { finish_reason: None, usage: Some(usage), cancelled: true }
}

/// Run the whole summary. The final answer streams through `on_final`; the
/// returned outcome carries the usage of all steps together.
pub async fn summarize<C: Complete>(
    c: &mut C,
    model: &str,
    title: &str,
    parts: &[Part],
    budget: Budget,
    progress: &mut (dyn FnMut(Progress) + Send),
    on_final: &mut DeltaFn<'_>,
) -> Result<ChatOutcome, LlmError> {
    let mut usage = Usage::default();
    let final_req = match parts {
        [] => return Err(LlmError::Invalid("The transcript is empty".into())),
        [only] => final_request(model, title, &only.text, true),
        _ => {
            let n = parts.len();
            let mut notes = Vec::with_capacity(n);
            for (i, part) in parts.iter().enumerate() {
                progress(Progress { stage: Stage::Map, done: i, total: n });
                let Some(text) = collect(c, map_request(model, title, part, i, n), &mut usage).await? else {
                    return Ok(cancelled(usage));
                };
                let body = if text.is_empty() { "(nothing noted)".to_string() } else { text };
                notes.push(format!("#### Part {} of {n}{}\n{body}", i + 1, range_label(&part.start, &part.end)));
            }
            progress(Progress { stage: Stage::Map, done: n, total: n });

            let mut round = 0;
            while notes.len() > 1 && notes_tokens(&notes) > budget.notes {
                round += 1;
                let groups = group_notes(&notes, budget.notes);
                if round > MAX_REDUCE_ROUNDS || groups.len() == notes.len() {
                    return Err(LlmError::Invalid(
                        "The notes are too long for this model's context window; raise it in AI Providers.".into(),
                    ));
                }
                let total = groups.len();
                let mut merged = Vec::with_capacity(total);
                for (i, g) in groups.iter().enumerate() {
                    progress(Progress { stage: Stage::Reduce, done: i, total });
                    let Some(text) = collect(c, reduce_request(model, title, g), &mut usage).await? else {
                        return Ok(cancelled(usage));
                    };
                    merged.push(text);
                }
                progress(Progress { stage: Stage::Reduce, done: total, total });
                notes = merged;
            }
            if notes_tokens(&notes) > budget.notes {
                return Err(LlmError::Invalid(
                    "The notes are too long for this model's context window; raise it in AI Providers.".into(),
                ));
            }
            final_request(model, title, &notes.join("\n\n"), false)
        }
    };

    progress(Progress { stage: Stage::Final, done: 0, total: 1 });
    let mut out = c.complete(final_req, on_final).await?;
    add_usage(&mut usage, &out.usage);
    out.usage = Some(usage);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;

    fn transcript(lines: usize, words: usize) -> String {
        (0..lines)
            .map(|i| format!("[{:02}:{:02}] {}\n", i / 60, i % 60, vec!["word"; words].join(" ")))
            .collect()
    }

    #[test]
    fn budgets_follow_the_window() {
        assert_eq!(budget(16_384).unwrap(), Budget { part: 6000, notes: 16_384 - 2048 - 400 });
        assert_eq!(budget(4096).unwrap().part, 4096 - 1024 - 400);
        assert!(budget(2048).is_err());
    }

    #[test]
    fn parts_are_balanced_and_keep_line_boundaries() {
        // ~25 tokens per line, 1000 lines ≈ 25k tokens → 5 parts of ~5k.
        let text = transcript(1000, 14);
        let parts = split_transcript(&text, 6000);
        assert_eq!(parts.len(), 5);
        let sizes: Vec<usize> = parts.iter().map(|p| estimate_tokens(&p.text)).collect();
        assert!(sizes.iter().all(|&s| s <= 6000), "{sizes:?}");
        let (min, max) = (sizes.iter().min().unwrap(), sizes.iter().max().unwrap());
        assert!(max - min < 200, "unbalanced: {sizes:?}");
        // Nothing lost, nothing duplicated, every part starts on a line.
        assert_eq!(parts.iter().map(|p| p.text.as_str()).collect::<String>(), text);
        assert!(parts.iter().all(|p| p.text.starts_with('[')));
        assert_eq!((parts[0].start.as_str(), parts[4].end.as_str()), ("00:00", "16:39"));
    }

    #[test]
    fn short_transcript_is_one_part_and_long_lines_are_cut() {
        assert_eq!(split_transcript(&transcript(10, 5), 6000).len(), 1);
        assert!(split_transcript("  \n\n", 6000).is_empty());
        let long = format!("[00:01] {}\n", "x".repeat(10_000));
        let parts = split_transcript(&long, 1000);
        assert!(parts.len() >= 4 && parts.iter().all(|p| estimate_tokens(&p.text) <= 1001));
    }

    #[test]
    fn think_blocks_are_removed() {
        assert_eq!(strip_think("<think>hmm</think>\n- [00:10] a"), "- [00:10] a");
        assert_eq!(strip_think("a <think>x</think>b<think>y</think> c"), "a b c");
        assert_eq!(strip_think("- a\n<think>cut off"), "- a");
    }

    #[test]
    fn requests_disable_thinking_and_cap_output() {
        let p = Part { text: "[01:00] hi\n".into(), start: "01:00".into(), end: "02:00".into() };
        let r = map_request("m", "Lecture 3", &p, 1, 4);
        assert_eq!((r.max_tokens, r.think), (Some(MAP_OUTPUT_TOKENS), Some(false)));
        assert!(r.messages[1].content.starts_with("Lecture: Lecture 3\nPart 2 of 4 (01:00–02:00):"));
        let f = final_request("m", "t", "notes", false);
        assert_eq!(f.max_tokens, Some(FINAL_OUTPUT_TOKENS));
        assert!(f.messages[0].content.contains("## Summary"));
    }

    /// Answers from a script; records each request's messages.
    struct Scripted {
        answers: VecDeque<&'static str>,
        seen: Vec<ChatRequest>,
        cancel_at: Option<usize>,
    }

    impl Complete for Scripted {
        fn complete<'a>(&'a mut self, req: ChatRequest, on_delta: &'a mut DeltaFn<'_>) -> CompleteFuture<'a> {
            Box::pin(async move {
                self.seen.push(req);
                if self.cancel_at == Some(self.seen.len()) {
                    return Ok(ChatOutcome { cancelled: true, ..Default::default() });
                }
                let a = self.answers.pop_front().unwrap_or("- note");
                on_delta(Channel::Content, a);
                Ok(ChatOutcome {
                    finish_reason: Some("stop".into()),
                    usage: Some(Usage { input_tokens: Some(100), output_tokens: Some(10) }),
                    cancelled: false,
                })
            })
        }
    }

    fn scripted(answers: &[&'static str]) -> Scripted {
        Scripted { answers: answers.iter().copied().collect(), seen: vec![], cancel_at: None }
    }

    #[tokio::test]
    async fn map_then_final_streams_and_sums_usage() {
        let parts = split_transcript(&transcript(1000, 14), 6000);
        let mut c = scripted(&["<think>x</think>- [00:01] alpha", "- b", "- c", "- d", "- e", "## Summary\nAll."]);
        let mut events = vec![];
        let mut shown = String::new();
        let out = summarize(
            &mut c,
            "m",
            "L1",
            &parts,
            budget(16_384).unwrap(),
            &mut |p| events.push(p),
            &mut |_, d| shown.push_str(d),
        )
        .await
        .unwrap();

        assert_eq!(shown, "## Summary\nAll.");
        assert_eq!(c.seen.len(), 6);
        let final_input = &c.seen[5].messages[1].content;
        assert!(final_input.contains("#### Part 1 of 5 (00:00–") && final_input.contains("- [00:01] alpha"));
        assert!(!final_input.contains("<think>"));
        assert_eq!(out.usage, Some(Usage { input_tokens: Some(600), output_tokens: Some(60) }));
        assert_eq!(events.first(), Some(&Progress { stage: Stage::Map, done: 0, total: 5 }));
        assert!(events.contains(&Progress { stage: Stage::Map, done: 5, total: 5 }));
        assert_eq!(events.last(), Some(&Progress { stage: Stage::Final, done: 0, total: 1 }));
        assert!(!events.iter().any(|e| e.stage == Stage::Reduce));
    }

    #[tokio::test]
    async fn short_transcript_goes_straight_to_final() {
        let parts = split_transcript(&transcript(20, 5), 6000);
        let mut c = scripted(&["## Summary"]);
        summarize(&mut c, "m", "t", &parts, budget(16_384).unwrap(), &mut |_| {}, &mut |_, _| {}).await.unwrap();
        assert_eq!(c.seen.len(), 1);
        assert!(c.seen[0].messages[0].content.contains("from its transcript"));
    }

    #[tokio::test]
    async fn long_notes_are_reduced_before_the_final() {
        // Small window: 4 parts whose notes together exceed the notes budget.
        let b = Budget { part: 1500, notes: 1200 };
        let parts = split_transcript(&transcript(200, 20), b.part);
        let n = parts.len();
        let big: &'static str = Box::leak("- [00:01] long note ".repeat(60).into_boxed_str()); // ~400 tokens
        let mut answers = vec![big; n];
        answers.extend(["- merged a", "- merged b", "- merged c", "- merged d", "## Summary"]);
        let mut c = scripted(&answers);
        let mut stages = vec![];
        summarize(&mut c, "m", "t", &parts, b, &mut |p| stages.push(p.stage), &mut |_, _| {}).await.unwrap();
        assert!(stages.contains(&Stage::Reduce));
        let last = c.seen.last().unwrap();
        assert!(last.messages[1].content.contains("- merged a") && !last.messages[1].content.contains("long note"));
    }

    #[tokio::test]
    async fn cancel_during_map_stops_without_final() {
        let parts = split_transcript(&transcript(1000, 14), 6000);
        let mut c = scripted(&[]);
        c.cancel_at = Some(2);
        let out = summarize(&mut c, "m", "t", &parts, budget(16_384).unwrap(), &mut |_| {}, &mut |_, _| {})
            .await
            .unwrap();
        assert!(out.cancelled);
        assert_eq!(c.seen.len(), 2);
    }
}
