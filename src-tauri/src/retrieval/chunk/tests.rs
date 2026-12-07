use serde_json::json;

use super::*;

const MAX_CHARS: usize = TARGET_TOKENS * CHARS_PER_TOKEN;

/// Shared with `src/lib/references.test.ts`.
const SLUG_FIXTURE: &str = include_str!("../../../../src/lib/__fixtures__/heading_slugs.json");

#[test]
fn slugs_match_the_l8_fixture() {
    let v: serde_json::Value = serde_json::from_str(SLUG_FIXTURE).unwrap();
    let cases = v["cases"].as_array().unwrap();
    assert!(cases.len() >= 15);
    for c in cases {
        let (md, text, slug) = (c["markdown"].as_str().unwrap(), c["text"].as_str().unwrap(), c["slug"].as_str().unwrap());
        assert_eq!(heading_text(md), text.trim(), "rendered text of {md:?}");
        assert_eq!(slugify(text), slug, "slugify({text:?})");
        // Through the chunker: the heading's slug is the anchor.
        let chunks = chunk_note(&format!("## {md}\n\nBody.\n"));
        assert_eq!(chunks[0].anchor().as_deref(), Some(slug), "{md:?}");
    }
    assert_eq!(slugify("???"), "");
}

const NOTE: &str = "---
title: Linear algebra
# not a heading: YAML comment
---
Intro before any heading.

# Week 3

## Matrix rank

The rank is the number of linearly independent columns.

```python
# not a heading either
np.linalg.matrix_rank(A)
```

### Example: rank of `A`

A 3×3 matrix with one zero row has rank ≤ 2.

## Empty heading

## Singular value decomposition ##

SVD factorises A = UΣVᵀ.

Determinantes
-------------

El determinante de una matriz singular es cero.

- list item
---

After the list.
";

#[test]
fn note_sections_paths_slugs_and_lines() {
    let chunks = chunk_note(NOTE);
    type Row<'a> = (Vec<&'a str>, Option<&'a str>, Option<(usize, usize)>);
    let summary: Vec<Row> = chunks
        .iter()
        .map(|c| (c.heading_path.iter().map(String::as_str).collect(), c.slug.as_deref(), c.lines))
        .collect();
    assert_eq!(
        summary,
        vec![
            (vec![], None, Some((5, 5))),
            (vec!["Week 3", "Matrix rank"], Some("matrix-rank"), Some((9, 16))),
            (vec!["Week 3", "Matrix rank", "Example: rank of A"], Some("example-rank-of-a"), Some((18, 20))),
            (vec!["Week 3", "Singular value decomposition"], Some("singular-value-decomposition"), Some((24, 26))),
            (vec!["Week 3", "Determinantes"], Some("determinantes"), Some((28, 36))),
        ]
    );
    assert!(chunks.iter().all(|c| c.kind == ChunkKind::Note && c.tokens == estimate_tokens(&c.text)));
    // Front matter is not indexed; fenced code stays in its section.
    assert!(!chunks.iter().any(|c| c.text.contains("title: Linear algebra")));
    assert!(chunks[1].text.starts_with("## Matrix rank") && chunks[1].text.contains("# not a heading either"));
    // `- list item` + `---` is a list and a rule, not a setext heading.
    assert!(chunks[4].text.contains("After the list."));
    // "Empty heading" has no body: no chunk, not on any path.
    assert!(!chunks.iter().any(|c| c.heading_path.iter().any(|h| h == "Empty heading")));
}

#[test]
fn note_crlf_bom_and_no_headings() {
    let chunks = chunk_note("\u{feff}# Título\r\n\r\nLínea uno.\r\nLínea dos.\r\n");
    assert_eq!(chunks.len(), 1);
    assert_eq!(chunks[0].text, "# Título\n\nLínea uno.\nLínea dos.");
    assert_eq!(chunks[0].slug.as_deref(), Some("título"));
    assert_eq!(chunks[0].lines, Some((1, 4)));

    let chunks = chunk_note("Just text.\n");
    assert_eq!((chunks.len(), chunks[0].slug.clone(), chunks[0].anchor()), (1, None, None));
    assert!(chunk_note("").is_empty());
    assert!(chunk_note("\n\n  \n").is_empty());
    assert!(chunk_note("# Only a heading\n").is_empty());
}

/// A long Spanish section: many windows, each within the limit, cut at
/// sentence ends, overlapping, covering every sentence, same anchor.
#[test]
fn long_section_is_split_with_overlap() {
    let sentences: Vec<String> = (0..120)
        .map(|i| format!("La oración número {i} explica por qué la regularización reduce el sobreajuste en ñandúes."))
        .collect();
    let mut note = String::from("## Regularización\n\n");
    for (i, s) in sentences.iter().enumerate() {
        note.push_str(s);
        note.push(if i % 7 == 6 { '\n' } else { ' ' });
        if i % 21 == 20 {
            note.push('\n');
        }
    }
    let chunks = chunk_note(&note);
    assert!(chunks.len() >= 8, "{} chunks", chunks.len());
    for c in &chunks {
        assert!(c.text.chars().count() <= MAX_CHARS, "{} chars", c.text.chars().count());
        assert!(c.text.chars().count() >= MAX_CHARS / 2 || std::ptr::eq(c, chunks.last().unwrap()));
        assert!(c.text.ends_with('.'), "cut at a sentence end: {:?}", &c.text[c.text.len().saturating_sub(30)..]);
        assert_eq!(c.slug.as_deref(), Some("regularización"));
    }
    for w in chunks.windows(2) {
        // The next chunk starts with a whole sentence from the end of this one.
        let first = w[1].text.split_inclusive('.').next().unwrap().trim();
        assert!(first.starts_with("La oración"), "{first:?}");
        assert!(w[0].text.contains(first), "overlap: {first:?}");
        let overlap = w[0].text.len() - w[0].text.find(first).unwrap();
        assert!(overlap <= OVERLAP_TOKENS * CHARS_PER_TOKEN * 2, "overlap {overlap} bytes");
        // Line ranges move forward.
        assert!(w[1].lines.unwrap().0 >= w[0].lines.unwrap().0);
    }
    for s in &sentences {
        assert!(chunks.iter().any(|c| c.text.contains(s.as_str())), "lost {s:?}");
    }
}

#[test]
fn text_without_spaces_is_cut_on_char_boundaries() {
    let blob = "ñ€😀".repeat(1000); // 3000 chars, multi-byte
    let chunks = chunk_note(&format!("# Blob\n\n{blob}"));
    assert!(chunks.len() >= 3);
    let mut joined = String::new();
    for c in &chunks {
        assert!(c.text.chars().count() <= MAX_CHARS);
        joined.push_str(c.text.trim_start_matches("# Blob").trim());
    }
    assert_eq!(joined, blob, "no overlap without word boundaries, nothing lost");
}

#[test]
fn embed_text_and_serialisation() {
    let c = &chunk_note("# Week 3\n## Rank\nText.\n")[0];
    assert_eq!(c.embed_text("linear algebra.md"), "linear algebra.md › Week 3 › Rank\n\n## Rank\nText.");
    let v = serde_json::to_value(c).unwrap();
    assert_eq!(v["kind"], "note");
    assert_eq!(v["headingPath"], json!(["Week 3", "Rank"]));
    assert_eq!(v["lines"], json!([2, 3]));
    assert!(v.get("start").is_none() && v.get("speakers").is_none());
    assert_eq!(serde_json::from_value::<Chunk>(v).unwrap(), *c);
}

// --- transcripts -----------------------------------------------------------------

fn seg(start: f64, end: f64, text: &str, speaker: Option<&str>) -> serde_json::Value {
    json!({ "start": start, "end": end, "text": text, "speaker": speaker })
}

#[test]
fn transcript_windows_overlap_by_one_segment() {
    let segments: Vec<_> = (0..90)
        .map(|i| {
            let sp = if i % 10 < 7 { "SPEAKER_00" } else { "SPEAKER_01" };
            seg(i as f64 * 8.5, i as f64 * 8.5 + 8.0, &format!("Segmento {i}: la descomposición en valores singulares, también llamada SVD."), Some(sp))
        })
        .collect();
    let chunks = chunk_transcript(&json!({ "segments": segments })).unwrap();
    assert!(chunks.len() >= 5, "{} chunks", chunks.len());
    for c in &chunks {
        assert_eq!(c.kind, ChunkKind::Transcript);
        assert!(c.tokens <= TARGET_TOKENS + 5, "{} tokens", c.tokens);
        assert!(c.end.unwrap() - c.start.unwrap() <= MAX_WINDOW_SECS);
        let first = c.text.lines().next().unwrap();
        assert!(first.starts_with(&format_timestamp(c.start.unwrap())), "{first}");
        assert_eq!(c.anchor(), Some(format!("t={}", c.start.unwrap().floor() as u64)));
        assert!(c.speakers.iter().all(|s| s == "Speaker 1" || s == "Speaker 2"));
    }
    for w in chunks.windows(2) {
        assert_eq!(w[0].text.lines().last(), w[1].text.lines().next(), "one segment of overlap");
    }
    // Every segment is in some chunk; the last chunk ends at the last segment.
    for i in 0..90 {
        assert!(chunks.iter().any(|c| c.text.contains(&format!("Segmento {i}:"))));
    }
    assert_eq!(chunks.last().unwrap().end, Some(89.0 * 8.5 + 8.0));
    assert_eq!(chunks[0].start, Some(0.0));
    assert_eq!(chunks[0].speakers, vec!["Speaker 1", "Speaker 2"]);
}

#[test]
fn transcript_time_cap_long_segment_and_skips() {
    // Short segments far apart: the time cap, not the token budget, closes windows.
    let segments: Vec<_> = (0..10).map(|i| seg(i as f64 * 100.0, i as f64 * 100.0 + 5.0, "Hola.", None)).collect();
    let chunks = chunk_transcript(&json!({ "segments": segments })).unwrap();
    assert!(chunks.iter().all(|c| c.end.unwrap() - c.start.unwrap() <= MAX_WINDOW_SECS));
    assert!(chunks.len() >= 4);
    assert!(chunks.iter().all(|c| c.speakers.is_empty()));

    // One 10-minute segment of 4000 chars: split, times interpolated.
    let long = "palabra ".repeat(500);
    let chunks = chunk_transcript(&json!({ "segments": [
        seg(60.0, 660.0, &long, Some("Ana")),
        seg(660.0, 661.0, "   ", None),
        seg(661.0, 665.0, "Fin.", Some("SPEAKER_02")),
    ]}))
    .unwrap();
    assert!(chunks.len() >= 3);
    assert_eq!(chunks[0].start, Some(60.0));
    for w in chunks.windows(2) {
        assert!(w[1].start.unwrap() > w[0].start.unwrap());
    }
    let last = chunks.last().unwrap();
    assert_eq!((last.end, last.speakers.last().map(String::as_str)), (Some(665.0), Some("Speaker 3")));
    assert!(last.text.ends_with("[11:01] Speaker 3: Fin."), "{}", last.text);
    assert!(chunks.iter().all(|c| c.tokens <= TARGET_TOKENS + 5));

    assert!(chunk_transcript(&json!({ "segments": [] })).unwrap().is_empty());
    assert!(chunk_transcript(&json!({})).is_err());
}

#[test]
fn transcript_embed_text() {
    let chunks = chunk_transcript(&json!({ "segments": [seg(750.4, 755.0, "Bellman.", None), seg(760.0, 765.0, "Fin.", Some("SPEAKER_00"))] })).unwrap();
    assert_eq!(chunks.len(), 1);
    assert_eq!(chunks[0].embed_text("lecture 05.mp4"), "lecture 05.mp4 · 12:30–12:45\n\nBellman.\nSpeaker 1: Fin.");
    assert_eq!(chunks[0].anchor().as_deref(), Some("t=750"));
    let v = serde_json::to_value(&chunks[0]).unwrap();
    assert!(v.get("slug").is_none() && v.get("headingPath").is_none() && v.get("lines").is_none());
    assert_eq!(v["speakers"], json!(["Speaker 1"]));
}

/// Manual check on a real file: `CHUNK_FILE=<note.md | transcript .json>
/// cargo test --lib live_chunk_file -- --ignored --nocapture` prints each
/// chunk's anchor, size and heading path or times.
#[test]
#[ignore]
fn live_chunk_file() {
    let path = std::env::var("CHUNK_FILE").expect("set CHUNK_FILE");
    let text = std::fs::read_to_string(&path).unwrap();
    let chunks = if path.ends_with(".json") {
        chunk_transcript(&serde_json::from_str(&text).unwrap()).unwrap()
    } else {
        chunk_note(&text)
    };
    for c in &chunks {
        println!(
            "{:>4} tok  #{:<40} {}",
            c.tokens,
            c.anchor().unwrap_or_default(),
            if c.kind == ChunkKind::Note { c.heading_path.join(" › ") } else { c.speakers.join(", ") }
        );
    }
    let max = chunks.iter().map(|c| c.tokens).max().unwrap_or(0);
    println!("{} chunks, max {max} tokens", chunks.len());
    assert!(max <= TARGET_TOKENS + 5);
}

// --- PDFs (R7) ---------------------------------------------------------------

#[test]
fn pdf_pages_are_cleaned() {
    assert_eq!(clean_page("  \r\nThe e\u{fb00}ect of \u{fb01}nite\u{a0}sets  \n\n\n\nnext\u{0}\n\n"), "The effect of finite sets\n\nnext");
    assert_eq!(clean_page(" \n\t\n"), "");
}

#[test]
fn short_pdf_pages_are_joined_and_long_ones_cut() {
    let slide = |n: usize| format!("Slide {n}: posterior predictive checks.");
    let long = "The posterior distribution combines the prior and the likelihood. ".repeat(60);
    let pages = vec![slide(1), String::new(), slide(3), "  ".into(), long.clone(), slide(6), slide(7)];
    let chunks = chunk_pdf(&pages);

    // Pages 1 and 3 (2 and 4 have no text) join; page 5 is cut; 6–7 join.
    assert_eq!(chunks[0].pages, Some((1, 3)));
    assert_eq!(chunks[0].text, format!("{}\n\n{}", slide(1), slide(3)));
    let five: Vec<&Chunk> = chunks.iter().filter(|c| c.pages == Some((5, 5))).collect();
    assert!(five.len() >= 3, "{}", five.len());
    assert!(five.iter().all(|c| c.text.chars().count() <= MAX_CHARS));
    assert_eq!(chunks.last().unwrap().pages, Some((6, 7)));
    assert_eq!(chunks.len(), five.len() + 2);
    for c in &chunks {
        assert_eq!(c.kind, ChunkKind::Pdf);
        assert_eq!(c.tokens, estimate_tokens(&c.text));
        assert!(c.slug.is_none() && c.lines.is_none() && c.start.is_none());
    }

    // Anchor, label and embedded text.
    assert_eq!(chunks[0].anchor().as_deref(), Some("page=1"));
    assert_eq!(chunks[0].page_label().as_deref(), Some("p. 1–3"));
    assert_eq!(five[0].page_label().as_deref(), Some("p. 5"));
    assert!(five[0].embed_text("bda3.pdf").starts_with("bda3.pdf · p. 5\n\nThe posterior"));

    // A group never grows past the target.
    let many: Vec<String> = (1..=40).map(slide).collect();
    let chunks = chunk_pdf(&many);
    assert!(chunks.len() > 1);
    assert!(chunks.iter().all(|c| c.text.chars().count() <= MAX_CHARS));
    let covered: u32 = chunks.iter().map(|c| c.pages.unwrap().1 - c.pages.unwrap().0 + 1).sum();
    assert_eq!(covered, 40);
    assert!(chunk_pdf(&[String::new(), " ".into()]).is_empty());
}

#[test]
fn pdf_chunks_roundtrip_and_old_chunks_have_no_pages() {
    let c = chunk_pdf(&["One page.".to_string()]).remove(0);
    let json = serde_json::to_value(&c).unwrap();
    assert_eq!(json["kind"], "pdf");
    assert_eq!(json["pages"], json!([1, 1]));
    assert_eq!(serde_json::from_value::<Chunk>(json).unwrap(), c);
    let note: Chunk = serde_json::from_value(json!({ "kind": "note", "text": "x", "tokens": 1 })).unwrap();
    assert_eq!(note.pages, None);
}
