use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::oneshot;
use tokio_util::sync::CancellationToken;

use super::anthropic::{Anthropic, AnthropicDecoder};
use super::commands::{is_local, validate_request_id};
use super::config::{self, ProviderConfig, ProviderKind};
use super::lines::LineBuffer;
use super::ollama::{NdjsonDecoder, OllamaNative};
use super::openai::{OpenAiCompatible, SseDecoder};
use super::*;

fn feed_all(dec: &mut dyn StreamDecoder, chunks: &[&[u8]]) -> Result<Vec<StreamEvent>, LlmError> {
    let mut out = Vec::new();
    for c in chunks {
        out.extend(dec.feed(c)?);
    }
    out.extend(dec.finish()?);
    Ok(out)
}

fn reasoning_of(events: &[StreamEvent]) -> String {
    events
        .iter()
        .filter_map(|e| match e {
            StreamEvent::Reasoning(s) => Some(s.as_str()),
            _ => None,
        })
        .collect()
}

fn text_of(events: &[StreamEvent]) -> String {
    events
        .iter()
        .filter_map(|e| match e {
            StreamEvent::Delta(s) => Some(s.as_str()),
            _ => None,
        })
        .collect()
}

fn req(model: &str) -> ChatRequest {
    ChatRequest {
        model: model.into(),
        messages: vec![ChatMessage { role: Role::User, content: "hi".into() }],
        ..Default::default()
    }
}

// --- line splitting --------------------------------------------------------

#[test]
fn lines_across_chunks_crlf_and_split_utf8() {
    let mut lb = LineBuffer::default();
    let text = "ä line\r\nsecond\nthi".as_bytes();
    // Split inside the two-byte 'ä'.
    assert!(lb.push(&text[..1]).unwrap().is_empty());
    assert_eq!(lb.push(&text[1..]).unwrap(), vec!["ä line", "second"]);
    assert_eq!(lb.push(b"rd\n").unwrap(), vec!["third"]);
    assert_eq!(lb.take_rest().unwrap(), None);
    lb.push(b"tail").unwrap();
    assert_eq!(lb.take_rest().unwrap(), Some("tail".into()));
}

// --- Ollama NDJSON ---------------------------------------------------------

const OLLAMA_STREAM: &str = concat!(
    r#"{"model":"m","message":{"role":"assistant","content":"Hel"},"done":false}"#, "\n",
    r#"{"model":"m","message":{"role":"assistant","content":"lo"},"done":false}"#, "\n",
    r#"{"model":"m","message":{"role":"assistant","content":""},"done":true,"done_reason":"stop","prompt_eval_count":12,"eval_count":2}"#, "\n",
);

#[test]
fn ndjson_byte_by_byte() {
    let bytes = OLLAMA_STREAM.as_bytes();
    let chunks: Vec<&[u8]> = bytes.chunks(1).collect();
    let ev = feed_all(&mut NdjsonDecoder::default(), &chunks).unwrap();
    assert_eq!(text_of(&ev), "Hello");
    assert_eq!(
        ev.last().unwrap(),
        &StreamEvent::Done {
            finish_reason: Some("stop".into()),
            usage: Some(Usage { input_tokens: Some(12), output_tokens: Some(2) }),
        }
    );
}

#[test]
fn reasoning_is_a_separate_channel() {
    let ndjson = concat!(
        r#"{"message":{"role":"assistant","content":"","thinking":"Let me "},"done":false}"#, "\n",
        r#"{"message":{"role":"assistant","content":"","thinking":"think."},"done":false}"#, "\n",
        r#"{"message":{"role":"assistant","content":"Answer"},"done":false}"#, "\n",
        r#"{"message":{"content":""},"done":true,"done_reason":"stop"}"#, "\n",
    );
    let ev = feed_all(&mut NdjsonDecoder::default(), &[ndjson.as_bytes()]).unwrap();
    assert_eq!(reasoning_of(&ev), "Let me think.");
    assert_eq!(text_of(&ev), "Answer");

    let sse = concat!(
        "data: {\"choices\":[{\"delta\":{\"reasoning_content\":\"Hmm\"}}]}\n\n",
        "data: {\"choices\":[{\"delta\":{\"reasoning\":\", ok\"}}]}\n\n",
        "data: {\"choices\":[{\"delta\":{\"content\":\"Yes\"}}]}\n\n",
        "data: [DONE]\n\n",
    );
    let ev = feed_all(&mut SseDecoder::default(), &[sse.as_bytes()]).unwrap();
    assert_eq!(reasoning_of(&ev), "Hmm, ok");
    assert_eq!(text_of(&ev), "Yes");
}

#[test]
fn ndjson_error_line_and_cut_off() {
    let err = feed_all(&mut NdjsonDecoder::default(), &[b"{\"error\":\"model 'x' not found\"}\n"]);
    assert_eq!(err, Err(LlmError::Api { status: None, message: "model 'x' not found".into() }));

    // No done line: decoder yields no Done, the driver reports the cut-off.
    let ev = feed_all(
        &mut NdjsonDecoder::default(),
        &[br#"{"message":{"content":"a"},"done":false}"#],
    )
    .unwrap();
    assert!(!ev.iter().any(|e| matches!(e, StreamEvent::Done { .. })));

    assert!(matches!(
        feed_all(&mut NdjsonDecoder::default(), &[b"not json\n"]),
        Err(LlmError::Protocol(_))
    ));
}

#[test]
fn ollama_body_sets_num_ctx() {
    let p = OllamaNative::new("http://h", Some(16_384));
    let b = p.chat_body(&req("llama3.1:8b"));
    assert_eq!(b["options"]["num_ctx"], 16_384);
    assert_eq!(b["stream"], true);
    assert_eq!(b["messages"][0]["role"], "user");
    assert!(OllamaNative::new("http://h", None).chat_body(&req("m")).get("options").is_none());
    assert!(b.get("think").is_none());

    // Output cap and thinking switch (L5 summaries).
    let capped = ChatRequest { max_tokens: Some(512), think: Some(false), ..req("m") };
    let b = OllamaNative::new("http://h", None).chat_body(&capped);
    assert_eq!((b["options"]["num_predict"].clone(), b["think"].clone()), (512.into(), false.into()));
    assert!(b["options"].get("num_ctx").is_none());

    let models = p
        .parse_models(br#"{"models":[{"name":"qwen2.5:14b"},{"name":"llama3.1:8b"}]}"#)
        .unwrap();
    assert_eq!(models, vec!["qwen2.5:14b", "llama3.1:8b"]);
}

// --- OpenAI-compatible SSE -------------------------------------------------

const SSE_STREAM: &str = concat!(
    ": keep-alive\n\n",
    "data: {\"choices\":[{\"delta\":{\"role\":\"assistant\",\"content\":\"\"}}]}\n\n",
    "data: {\"choices\":[{\"delta\":{\"content\":\"Hi \"}}]}\r\n\r\n",
    "data:{\"choices\":[{\"delta\":{\"content\":\"there\"},\"finish_reason\":null}]}\n\n",
    "data: {\"choices\":[{\"delta\":{},\"finish_reason\":\"stop\"}],\"usage\":{\"prompt_tokens\":5,\"completion_tokens\":2}}\n\n",
    "data: [DONE]\n\n",
);

#[test]
fn sse_byte_by_byte() {
    let bytes = SSE_STREAM.as_bytes();
    let chunks: Vec<&[u8]> = bytes.chunks(1).collect();
    let ev = feed_all(&mut SseDecoder::default(), &chunks).unwrap();
    assert_eq!(text_of(&ev), "Hi there");
    assert_eq!(
        ev.last().unwrap(),
        &StreamEvent::Done {
            finish_reason: Some("stop".into()),
            usage: Some(Usage { input_tokens: Some(5), output_tokens: Some(2) }),
        }
    );
}

#[test]
fn sse_without_done_marker() {
    // finish_reason seen, connection closed without [DONE]: normal end.
    let ev = feed_all(
        &mut SseDecoder::default(),
        &[b"data: {\"choices\":[{\"delta\":{\"content\":\"x\"},\"finish_reason\":\"length\"}]}"],
    )
    .unwrap();
    assert_eq!(
        ev.last().unwrap(),
        &StreamEvent::Done { finish_reason: Some("length".into()), usage: None }
    );
    // Neither: no Done.
    let ev = feed_all(&mut SseDecoder::default(), &[b"data: {\"choices\":[{\"delta\":{\"content\":\"x\"}}]}\n\n"]).unwrap();
    assert!(!ev.iter().any(|e| matches!(e, StreamEvent::Done { .. })));
}

#[test]
fn sse_error_object() {
    let r = feed_all(&mut SseDecoder::default(), &[b"data: {\"error\":{\"message\":\"rate limited\"}}\n\n"]);
    assert_eq!(r, Err(LlmError::Api { status: None, message: "rate limited".into() }));
}

#[test]
fn openai_models_and_body() {
    let p = OpenAiCompatible::new("http://h/v1", None);
    assert_eq!(
        p.parse_models(br#"{"object":"list","data":[{"id":"a"},{"id":"b"}]}"#).unwrap(),
        vec!["a", "b"]
    );
    assert!(p.chat_body(&req("m")).get("options").is_none());
    assert!(p.chat_body(&req("m")).get("max_tokens").is_none());
    let b = p.chat_body(&ChatRequest { max_tokens: Some(512), think: Some(false), ..req("m") });
    assert_eq!(b["max_tokens"], 512);
    assert!(b.get("think").is_none(), "think is Ollama-only");
}

// --- Anthropic Messages (L6) ------------------------------------------------

const ANTHROPIC_STREAM: &str = concat!(
    "event: message_start\n",
    "data: {\"type\":\"message_start\",\"message\":{\"id\":\"msg_1\",\"type\":\"message\",\"role\":\"assistant\",\"content\":[],\"usage\":{\"input_tokens\":12,\"output_tokens\":1}}}\n\n",
    "event: content_block_start\n",
    "data: {\"type\":\"content_block_start\",\"index\":0,\"content_block\":{\"type\":\"thinking\",\"thinking\":\"\"}}\n\n",
    "event: content_block_delta\n",
    "data: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"thinking_delta\",\"thinking\":\"hm\"}}\n\n",
    "event: content_block_delta\n",
    "data: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"signature_delta\",\"signature\":\"abc\"}}\n\n",
    "event: content_block_stop\n",
    "data: {\"type\":\"content_block_stop\",\"index\":0}\n\n",
    "event: ping\n",
    "data: {\"type\":\"ping\"}\r\n\r\n",
    "event: content_block_delta\n",
    "data: {\"type\":\"content_block_delta\",\"index\":1,\"delta\":{\"type\":\"text_delta\",\"text\":\"Hi \"}}\n\n",
    "event: content_block_delta\n",
    "data:{\"type\":\"content_block_delta\",\"index\":1,\"delta\":{\"type\":\"text_delta\",\"text\":\"thére\"}}\n\n",
    "event: message_delta\n",
    "data: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"end_turn\",\"stop_sequence\":null},\"usage\":{\"output_tokens\":7}}\n\n",
    "event: message_stop\n",
    "data: {\"type\":\"message_stop\"}\n\n",
);

#[test]
fn anthropic_byte_by_byte() {
    let bytes = ANTHROPIC_STREAM.as_bytes();
    let chunks: Vec<&[u8]> = bytes.chunks(1).collect();
    let ev = feed_all(&mut AnthropicDecoder::default(), &chunks).unwrap();
    assert_eq!(text_of(&ev), "Hi thére");
    assert_eq!(reasoning_of(&ev), "hm");
    assert_eq!(
        ev.last().unwrap(),
        &StreamEvent::Done {
            finish_reason: Some("end_turn".into()),
            usage: Some(Usage { input_tokens: Some(12), output_tokens: Some(7) }),
        }
    );
}

#[test]
fn anthropic_error_event_and_cut_off() {
    let r = feed_all(
        &mut AnthropicDecoder::default(),
        &[b"event: error\ndata: {\"type\":\"error\",\"error\":{\"type\":\"overloaded_error\",\"message\":\"Overloaded\"}}\n\n"],
    );
    assert_eq!(r, Err(LlmError::Api { status: None, message: "Overloaded".into() }));
    // No message_stop: no Done (stream_chat reports it as cut off).
    let ev = feed_all(
        &mut AnthropicDecoder::default(),
        &[b"data: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\"x\"}}\n\n"],
    )
    .unwrap();
    assert!(!ev.iter().any(|e| matches!(e, StreamEvent::Done { .. })));
}

#[test]
fn anthropic_body_hoists_system_and_merges_turns() {
    let p = Anthropic::new("https://api.anthropic.com/v1", None);
    let msg = |role, c: &str| ChatMessage { role, content: c.into() };
    let r = ChatRequest {
        model: "claude-x".into(),
        messages: vec![
            msg(Role::System, "Context A"),
            msg(Role::User, "q1"),
            msg(Role::Assistant, " "),
            msg(Role::User, "q2"),
            msg(Role::System, "Context B"),
            msg(Role::Assistant, "a"),
        ],
        ..Default::default()
    };
    let b = p.chat_body(&r);
    assert_eq!(b["system"], "Context A\n\nContext B");
    assert_eq!(
        b["messages"],
        serde_json::json!([{"role":"user","content":"q1\n\nq2"},{"role":"assistant","content":"a"}])
    );
    assert_eq!(b["max_tokens"], super::anthropic::DEFAULT_MAX_TOKENS);
    assert_eq!(b["stream"], true);
    assert!(p.chat_body(&req("m")).get("system").is_none());
    let capped = p.chat_body(&ChatRequest { max_tokens: Some(512), think: Some(false), ..req("m") });
    assert_eq!(capped["max_tokens"], 512);
    assert!(capped.get("think").is_none() && capped.get("thinking").is_none());

    assert_eq!(
        p.parse_models(br#"{"data":[{"type":"model","id":"claude-b"},{"type":"model","id":"claude-a"}],"has_more":false}"#).unwrap(),
        vec!["claude-b", "claude-a"]
    );

    // Config wire name, and the adapter the registry builds for it.
    assert_eq!(serde_json::to_value(ProviderKind::Anthropic).unwrap(), "anthropic");
    let mut c = cfg("https://api.anthropic.com/v1");
    c.kind = serde_json::from_value(serde_json::json!("anthropic")).unwrap();
    config::validate(&c).unwrap();
    let built = provider_for(&c, Some("k".into()));
    let rq = built.chat_request(&build_client(), &req("m")).build().unwrap();
    assert_eq!(rq.url().as_str(), "https://api.anthropic.com/v1/messages");
    assert_eq!(rq.headers()["x-api-key"], "k");
}

#[test]
fn error_body_messages() {
    assert_eq!(error_message_from_body(br#"{"error":"nope"}"#), "nope");
    assert_eq!(error_message_from_body(br#"{"error":{"message":"bad key"}}"#), "bad key");
    assert_eq!(error_message_from_body(b"  plain  "), "plain");
    assert_eq!(error_message_from_body(b""), "(empty response body)");
}

// --- config ---------------------------------------------------------------

fn cfg(base_url: &str) -> ProviderConfig {
    ProviderConfig {
        id: "p".into(),
        kind: ProviderKind::OpenAiCompatible,
        label: "P".into(),
        base_url: base_url.into(),
        default_model: None,
        num_ctx: None,
        has_api_key: false,
    }
}

#[test]
fn config_validation() {
    for p in config::default_providers() {
        config::validate(&p).unwrap();
    }
    assert!(config::validate(&cfg("https://api.openai.com/v1")).is_ok());
    assert!(config::validate(&cfg("file:///etc")).is_err());
    assert!(config::validate(&cfg("http://user:pw@host/v1")).is_err());
    assert!(config::validate(&cfg("http://host/v1?x=1")).is_err());
    assert!(config::validate(&cfg("not a url")).is_err());
    let mut bad_id = cfg("http://h");
    bad_id.id = "../x".into();
    assert!(config::validate(&bad_id).is_err());
    let mut bad_ctx = cfg("http://h");
    bad_ctx.num_ctx = Some(10);
    assert!(config::validate(&bad_ctx).is_err());
}

#[test]
fn config_parse_roundtrip_and_rejects() {
    let list = config::default_providers();
    assert_eq!(config::parse(&config::serialize(&list)).unwrap(), list);

    let dup = config::serialize(&[cfg("http://a"), cfg("http://b")]);
    assert!(config::parse(&dup).unwrap_err().contains("duplicate"));
    assert!(config::parse(r#"{"version":2,"providers":[]}"#).is_err());
    let ok = r#"{"version":1,"providers":[{"id":"x","kind":"openai_compatible","label":"x","baseUrl":"http://h"}]}"#;
    assert_eq!(config::parse(ok).unwrap()[0].kind, ProviderKind::OpenAiCompatible);
    // An API key field is not part of the schema (keys live in the keychain).
    assert!(config::parse(
        r#"{"version":1,"providers":[{"id":"x","kind":"openai_compatible","label":"x","baseUrl":"http://h","apiKey":"sk"}]}"#
    )
    .is_err());
}

#[test]
fn config_load_seeds_and_preserves_invalid() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(config::FILE_NAME);

    assert_eq!(config::load(dir.path()), config::default_providers());
    assert!(path.exists(), "default seeded on first load");

    std::fs::write(&path, "{ broken").unwrap();
    assert_eq!(config::load(dir.path()), config::default_providers());
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "{ broken", "hand edit kept");
}

#[test]
fn request_ids_and_locality() {
    assert!(validate_request_id("req-1_A").is_ok());
    assert!(validate_request_id("").is_err());
    assert!(validate_request_id("a b").is_err());
    assert!(validate_request_id(&"x".repeat(129)).is_err());

    assert!(is_local(&cfg("http://127.0.0.1:11434")));
    assert!(is_local(&cfg("http://localhost:1234/v1")));
    assert!(is_local(&cfg("http://[::1]:8080/v1")));
    assert!(!is_local(&cfg("https://api.openai.com/v1")));
    assert!(!is_local(&cfg("http://192.168.1.5:11434")));
}

// --- transport against a mock HTTP server -----------------------------------

/// Serves one connection: captures the request, writes `head`, then each body
/// part with `gap` between them. Reports the request text and whether the
/// client hung up before all parts were written.
async fn mock_server(
    head: &'static str,
    parts: Vec<String>,
    gap: Duration,
) -> (String, oneshot::Receiver<(String, bool)>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let (tx, rx) = oneshot::channel();
    tokio::spawn(async move {
        let (mut sock, _) = listener.accept().await.unwrap();
        let request = read_request(&mut sock).await;
        sock.write_all(head.as_bytes()).await.unwrap();
        let mut hung_up = false;
        for p in parts {
            if sock.write_all(p.as_bytes()).await.is_err() || sock.flush().await.is_err() {
                hung_up = true;
                break;
            }
            tokio::time::sleep(gap).await;
        }
        let _ = tx.send((request, hung_up));
    });
    (base, rx)
}

async fn read_request(sock: &mut tokio::net::TcpStream) -> String {
    let mut buf = Vec::new();
    let mut tmp = [0u8; 4096];
    loop {
        let n = sock.read(&mut tmp).await.unwrap();
        buf.extend_from_slice(&tmp[..n]);
        let text = String::from_utf8_lossy(&buf);
        if let Some(h) = text.find("\r\n\r\n") {
            let len = text[..h]
                .lines()
                .find_map(|l| l.to_ascii_lowercase().strip_prefix("content-length:").map(|v| v.trim().parse::<usize>().unwrap()))
                .unwrap_or(0);
            if buf.len() >= h + 4 + len {
                return text.into_owned();
            }
        }
        if n == 0 {
            return String::from_utf8_lossy(&buf).into_owned();
        }
    }
}

const OK_NDJSON: &str = "HTTP/1.1 200 OK\r\nContent-Type: application/x-ndjson\r\nConnection: close\r\n\r\n";
const OK_SSE: &str = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n";

#[tokio::test]
async fn ollama_stream_end_to_end() {
    let parts = OLLAMA_STREAM.lines().map(|l| format!("{l}\n")).collect();
    let (base, rx) = mock_server(OK_NDJSON, parts, Duration::from_millis(5)).await;
    let p = OllamaNative::new(&base, Some(8192));
    let mut text = String::new();
    let out = stream_chat(&build_client(), &p, &req("m"), &CancellationToken::new(), |_, d| text.push_str(d))
        .await
        .unwrap();
    assert_eq!(text, "Hello");
    assert!(!out.cancelled);
    assert_eq!(out.finish_reason.as_deref(), Some("stop"));
    let (request, _) = rx.await.unwrap();
    assert!(request.starts_with("POST /api/chat "));
    assert!(request.contains(r#""num_ctx":8192"#));
}

#[tokio::test]
async fn cancel_stops_mid_stream_and_closes_connection() {
    let parts: Vec<String> = (0..200)
        .map(|i| format!("{{\"message\":{{\"content\":\"t{i} \"}},\"done\":false}}\n"))
        .collect();
    let (base, rx) = mock_server(OK_NDJSON, parts, Duration::from_millis(20)).await;
    let p = OllamaNative::new(&base, None);
    let cancel = CancellationToken::new();
    let mut n = 0;
    let c2 = cancel.clone();
    let out = tokio::time::timeout(
        Duration::from_secs(5),
        stream_chat(&build_client(), &p, &req("m"), &cancel, |_, _| {
            n += 1;
            if n == 3 {
                c2.cancel();
            }
        }),
    )
    .await
    .expect("cancel returns promptly")
    .unwrap();
    assert!(out.cancelled);
    assert!(n < 10, "stopped after {n} chunks");
    // The server sees the hang-up long before its 200 parts are written.
    let (_, hung_up) = tokio::time::timeout(Duration::from_secs(5), rx).await.unwrap().unwrap();
    assert!(hung_up);
}

#[tokio::test]
async fn cancel_before_response_headers() {
    // Server accepts but never answers (a model still loading).
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move {
        let (_sock, _) = listener.accept().await.unwrap();
        tokio::time::sleep(Duration::from_secs(30)).await;
    });
    let cancel = CancellationToken::new();
    let c2 = cancel.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(100)).await;
        c2.cancel();
    });
    let p = OllamaNative::new(&base, None);
    let out = tokio::time::timeout(Duration::from_secs(5), stream_chat(&build_client(), &p, &req("m"), &cancel, |_, _| {}))
        .await
        .unwrap()
        .unwrap();
    assert!(out.cancelled);
}

#[tokio::test]
async fn http_error_status_maps_to_api_error() {
    let head = "HTTP/1.1 404 Not Found\r\nContent-Type: application/json\r\nConnection: close\r\n\r\n{\"error\":\"model \\\"nope\\\" not found, try pulling it first\"}";
    let (base, _rx) = mock_server(head, vec![], Duration::ZERO).await;
    let p = OllamaNative::new(&base, None);
    let err = stream_chat(&build_client(), &p, &req("nope"), &CancellationToken::new(), |_, _| {})
        .await
        .unwrap_err();
    assert_eq!(
        err,
        LlmError::Api { status: Some(404), message: "model \"nope\" not found, try pulling it first".into() }
    );
}

#[tokio::test]
async fn truncated_stream_is_an_error() {
    let parts = vec!["{\"message\":{\"content\":\"a\"},\"done\":false}\n".to_string()];
    let (base, _rx) = mock_server(OK_NDJSON, parts, Duration::ZERO).await;
    let p = OllamaNative::new(&base, None);
    let err = stream_chat(&build_client(), &p, &req("m"), &CancellationToken::new(), |_, _| {})
        .await
        .unwrap_err();
    assert!(matches!(err, LlmError::Protocol(_)), "{err:?}");
}

#[tokio::test]
async fn openai_stream_sends_bearer_and_decodes() {
    let parts = vec![SSE_STREAM.to_string()];
    let (base, rx) = mock_server(OK_SSE, parts, Duration::ZERO).await;
    let p = OpenAiCompatible::new(&format!("{base}/v1/"), Some("sk-test".into()));
    let mut text = String::new();
    let out = stream_chat(&build_client(), &p, &req("m"), &CancellationToken::new(), |_, d| text.push_str(d))
        .await
        .unwrap();
    assert_eq!(text, "Hi there");
    assert_eq!(out.usage, Some(Usage { input_tokens: Some(5), output_tokens: Some(2) }));
    let (request, _) = rx.await.unwrap();
    assert!(request.starts_with("POST /v1/chat/completions "), "{request}");
    assert!(request.to_ascii_lowercase().contains("authorization: bearer sk-test"));
}

#[tokio::test]
async fn anthropic_stream_sends_key_headers_and_decodes() {
    let (base, rx) = mock_server(OK_SSE, vec![ANTHROPIC_STREAM.to_string()], Duration::ZERO).await;
    let p = Anthropic::new(&format!("{base}/v1/"), Some("sk-ant-test".into()));
    let mut text = String::new();
    let mut reasoning = String::new();
    let out = stream_chat(&build_client(), &p, &req("m"), &CancellationToken::new(), |ch, d| match ch {
        Channel::Content => text.push_str(d),
        Channel::Reasoning => reasoning.push_str(d),
    })
    .await
    .unwrap();
    assert_eq!((text.as_str(), reasoning.as_str()), ("Hi thére", "hm"));
    assert_eq!(out.usage, Some(Usage { input_tokens: Some(12), output_tokens: Some(7) }));
    let (request, _) = rx.await.unwrap();
    let lower = request.to_ascii_lowercase();
    assert!(request.starts_with("POST /v1/messages "), "{request}");
    assert!(lower.contains("x-api-key: sk-ant-test"));
    assert!(lower.contains("anthropic-version: 2023-06-01"));
    assert!(!lower.contains("authorization:"), "key only in x-api-key");
}

#[tokio::test]
async fn anthropic_cancel_mid_stream_and_http_error() {
    let mut parts = vec!["event: message_start\ndata: {\"type\":\"message_start\",\"message\":{\"usage\":{\"input_tokens\":1}}}\n\n".to_string()];
    parts.extend((0..200).map(|i| {
        format!("event: content_block_delta\ndata: {{\"type\":\"content_block_delta\",\"index\":0,\"delta\":{{\"type\":\"text_delta\",\"text\":\"t{i} \"}}}}\n\n")
    }));
    let (base, rx) = mock_server(OK_SSE, parts, Duration::from_millis(20)).await;
    let p = Anthropic::new(&format!("{base}/v1"), Some("k".into()));
    let cancel = CancellationToken::new();
    let c2 = cancel.clone();
    let mut n = 0;
    let out = tokio::time::timeout(
        Duration::from_secs(5),
        stream_chat(&build_client(), &p, &req("m"), &cancel, |_, _| {
            n += 1;
            if n == 3 {
                c2.cancel();
            }
        }),
    )
    .await
    .unwrap()
    .unwrap();
    assert!(out.cancelled && n < 10);
    assert!(tokio::time::timeout(Duration::from_secs(5), rx).await.unwrap().unwrap().1);

    let head = "HTTP/1.1 401 Unauthorized\r\nContent-Type: application/json\r\nConnection: close\r\n\r\n{\"type\":\"error\",\"error\":{\"type\":\"authentication_error\",\"message\":\"invalid x-api-key\"}}";
    let (base, _rx) = mock_server(head, vec![], Duration::ZERO).await;
    let err = stream_chat(&build_client(), &Anthropic::new(&format!("{base}/v1"), Some("bad".into())), &req("m"), &CancellationToken::new(), |_, _| {})
        .await
        .unwrap_err();
    assert_eq!(err, LlmError::Api { status: Some(401), message: "invalid x-api-key".into() });
}

#[tokio::test]
async fn anthropic_list_models_and_truncated_stream() {
    let head = "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nConnection: close\r\n\r\n{\"data\":[{\"id\":\"claude-b\"},{\"id\":\"claude-a\"}],\"has_more\":false}";
    let (base, rx) = mock_server(head, vec![], Duration::ZERO).await;
    let models = list_models(&build_client(), &Anthropic::new(&format!("{base}/v1"), Some("k".into()))).await.unwrap();
    assert_eq!(models, vec!["claude-a", "claude-b"]);
    let (request, _) = rx.await.unwrap();
    assert!(request.starts_with("GET /v1/models?limit=1000 "), "{request}");
    assert!(request.to_ascii_lowercase().contains("x-api-key: k"));

    let parts = vec!["event: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\"a\"}}\n\n".to_string()];
    let (base, _rx) = mock_server(OK_SSE, parts, Duration::ZERO).await;
    let err = stream_chat(&build_client(), &Anthropic::new(&format!("{base}/v1"), None), &req("m"), &CancellationToken::new(), |_, _| {})
        .await
        .unwrap_err();
    assert!(matches!(err, LlmError::Protocol(_)), "{err:?}");
}

#[tokio::test]
async fn list_models_sorted_and_redirect_not_followed() {
    let head = "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nConnection: close\r\n\r\n{\"models\":[{\"name\":\"b\"},{\"name\":\"a\"}]}";
    let (base, _rx) = mock_server(head, vec![], Duration::ZERO).await;
    let models = list_models(&build_client(), &OllamaNative::new(&base, None)).await.unwrap();
    assert_eq!(models, vec!["a", "b"]);

    let head = "HTTP/1.1 302 Found\r\nLocation: http://example.com/\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
    let (base, _rx) = mock_server(head, vec![], Duration::ZERO).await;
    let err = list_models(&build_client(), &OllamaNative::new(&base, None)).await.unwrap_err();
    assert!(matches!(err, LlmError::Api { status: Some(302), .. }), "{err:?}");
}

#[tokio::test]
async fn connection_refused_is_network_error() {
    // Bind then drop to get a port nobody listens on.
    let port = TcpListener::bind("127.0.0.1:0").await.unwrap().local_addr().unwrap().port();
    let err = list_models(&build_client(), &OllamaNative::new(&format!("http://127.0.0.1:{port}"), None))
        .await
        .unwrap_err();
    assert!(matches!(err, LlmError::Network(_)), "{err:?}");
}

// --- registry + keychain (L2) ------------------------------------------------

use super::registry::{KeyUpdate, ProviderInput, Registry};
use super::secrets::{MemoryStore, SecretStore};
use std::sync::Arc;

fn input(id: Option<&str>, base_url: &str) -> ProviderInput {
    ProviderInput {
        id: id.map(str::to_string),
        kind: ProviderKind::OpenAiCompatible,
        label: "  OpenAI  ".into(),
        base_url: base_url.into(),
        default_model: Some("  ".into()),
        num_ctx: Some(8192),
    }
}

fn set(v: &str) -> KeyUpdate {
    KeyUpdate::Set { value: v.into() }
}

#[test]
fn save_new_provider_stores_key_in_keychain_not_file() {
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(MemoryStore::default());
    let reg = Registry::new(dir.path().into(), config::load(dir.path()), store.clone());

    let res = reg.save(input(None, "https://api.openai.com/v1/"), set("  sk-secret-123  ")).unwrap();
    let p = &res.provider;
    assert!(p.id.starts_with("p-") && p.id.len() == 10, "{}", p.id);
    assert_eq!(p.label, "OpenAI");
    assert_eq!(p.base_url, "https://api.openai.com/v1");
    assert_eq!(p.default_model, None);
    assert_eq!(p.num_ctx, Some(8192), "context window kept for every kind (budget)");
    assert!(p.has_api_key && !res.key_cleared);
    assert_eq!(store.get(&p.id).unwrap().as_deref(), Some("sk-secret-123"));

    let file = std::fs::read_to_string(dir.path().join(config::FILE_NAME)).unwrap();
    assert!(!file.contains("sk-secret"), "key must not be in the file");
    assert!(file.contains("\"hasApiKey\": true"));

    // "Restart": a fresh registry from the file and the same keychain.
    let reg2 = Registry::new(dir.path().into(), config::load(dir.path()), store.clone());
    let again = reg2.get(&p.id).unwrap();
    assert_eq!(reg2.api_key(&again).unwrap().as_deref(), Some("sk-secret-123"));
    assert_eq!(reg2.list().len(), 2, "default Ollama + new provider");
}

#[test]
fn origin_change_without_new_key_deletes_key() {
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(MemoryStore::default());
    let reg = Registry::new(dir.path().into(), vec![], store.clone());
    let id = reg.save(input(None, "https://api.openai.com/v1"), set("sk-1")).unwrap().provider.id;

    // Same origin, other path: key kept.
    let r = reg.save(input(Some(&id), "https://api.openai.com/v2"), KeyUpdate::Keep).unwrap();
    assert!(r.provider.has_api_key && !r.key_cleared);
    assert!(store.get(&id).unwrap().is_some());

    // Other host: key deleted.
    let r = reg.save(input(Some(&id), "https://evil.example/v1"), KeyUpdate::Keep).unwrap();
    assert!(!r.provider.has_api_key && r.key_cleared);
    assert_eq!(store.get(&id).unwrap(), None);

    // Other host with a newly entered key: stored.
    let r = reg.save(input(Some(&id), "https://openrouter.ai/api/v1"), set("sk-2")).unwrap();
    assert!(r.provider.has_api_key && !r.key_cleared);

    // Port change counts as another origin.
    let r = reg.save(input(Some(&id), "https://openrouter.ai:8443/api/v1"), KeyUpdate::Keep).unwrap();
    assert!(r.key_cleared);
}

#[test]
fn clear_and_delete_remove_keys() {
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(MemoryStore::default());
    let reg = Registry::new(dir.path().into(), vec![], store.clone());
    let id = reg.save(input(None, "https://api.groq.com/openai/v1"), set("gsk")).unwrap().provider.id;

    let r = reg.save(input(Some(&id), "https://api.groq.com/openai/v1"), KeyUpdate::Clear).unwrap();
    assert!(!r.provider.has_api_key);
    assert_eq!(store.get(&id).unwrap(), None);
    assert_eq!(reg.api_key(&r.provider).unwrap(), None);

    reg.save(input(Some(&id), "https://api.groq.com/openai/v1"), set("gsk2")).unwrap();
    reg.delete(&id).unwrap();
    assert!(reg.get(&id).is_err());
    assert_eq!(store.get(&id).unwrap(), None);
    assert!(config::load(dir.path()).is_empty());
    assert!(reg.delete(&id).is_err());
}

#[test]
fn invalid_saves_change_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(MemoryStore::default());
    let reg = Registry::new(dir.path().into(), config::default_providers(), store.clone());

    assert!(reg.save(input(None, "https://h/v1"), set("   ")).is_err());
    assert!(reg.save(input(None, "https://h/v1"), set("a\nb")).is_err());
    assert!(reg.save(input(None, "ftp://h"), set("k")).is_err());
    assert!(reg.save(input(Some("nope"), "https://h/v1"), KeyUpdate::Keep).is_err());
    let mut blank = input(None, "https://h/v1");
    blank.label = "  ".into();
    assert!(reg.save(blank, KeyUpdate::Keep).is_err());

    assert_eq!(reg.list(), config::default_providers());
    assert!(store.0.lock().unwrap().is_empty());
    assert!(!dir.path().join(config::FILE_NAME).exists(), "nothing written");
}

#[test]
fn key_update_wire_format() {
    let k: KeyUpdate = serde_json::from_str(r#"{"action":"set","value":"x"}"#).unwrap();
    assert!(matches!(k, KeyUpdate::Set { .. }));
    assert!(matches!(serde_json::from_str(r#"{"action":"keep"}"#).unwrap(), KeyUpdate::Keep));
    assert!(matches!(serde_json::from_str(r#"{"action":"clear"}"#).unwrap(), KeyUpdate::Clear));
    let i: ProviderInput = serde_json::from_str(
        r#"{"id":null,"kind":"ollama_native","label":"L","baseUrl":"http://127.0.0.1:11434","defaultModel":null,"numCtx":16384}"#,
    )
    .unwrap();
    assert_eq!(i.num_ctx, Some(16384));
    // hasApiKey is Rust-owned: the frontend cannot set it.
    assert!(serde_json::from_str::<ProviderInput>(
        r#"{"kind":"ollama_native","label":"L","baseUrl":"http://h","hasApiKey":true}"#
    )
    .is_err());
}

/// Real OS keychain round trip. `cargo test llm::tests::live_keychain -- --ignored`
#[test]
#[ignore]
fn live_keychain_roundtrip() {
    use super::secrets::KeychainStore;
    let id = "adrianlm-test-entry";
    let s = KeychainStore;
    s.set(id, "secret-value").unwrap();
    assert_eq!(s.get(id).unwrap().as_deref(), Some("secret-value"));
    s.delete(id).unwrap();
    assert_eq!(s.get(id).unwrap(), None);
    s.delete(id).unwrap();
}

// --- real local Ollama (manual) ----------------------------------------------

/// `LLM_TEST_MODEL=llama3.1:8b cargo test llm::tests::live_ollama -- --ignored --nocapture`
/// Needs `ollama serve` on 127.0.0.1:11434 with the model pulled.
#[tokio::test]
#[ignore]
async fn live_ollama_stream_and_cancel() {
    let model = std::env::var("LLM_TEST_MODEL").expect("set LLM_TEST_MODEL");
    let client = build_client();
    let p = OllamaNative::new("http://127.0.0.1:11434", Some(16_384));
    let models = list_models(&client, &p).await.expect("Ollama reachable");
    assert!(models.contains(&model), "{model} not in {models:?}");

    let mut text = String::new();
    let out = stream_chat(&client, &p, &req_with(&model, "Reply with exactly: ok"), &CancellationToken::new(), |_, d| {
        text.push_str(d)
    })
    .await
    .unwrap();
    println!("reply: {text:?} {out:?}");
    assert!(!text.is_empty() && !out.cancelled);

    let cancel = CancellationToken::new();
    let c2 = cancel.clone();
    let mut chunks = 0;
    let out = stream_chat(&client, &p, &req_with(&model, "Count from 1 to 500, one number per line."), &cancel, |_, _| {
        chunks += 1;
        if chunks == 5 {
            c2.cancel();
        }
    })
    .await
    .unwrap();
    println!("cancelled after {chunks} chunks");
    assert!(out.cancelled && chunks < 20);
}

fn req_with(model: &str, prompt: &str) -> ChatRequest {
    ChatRequest {
        model: model.into(),
        messages: vec![ChatMessage { role: Role::User, content: prompt.into() }],
        ..Default::default()
    }
}

/// Attached note reaches the model. Same setup as `live_ollama_stream_and_cancel`.
#[tokio::test]
#[ignore]
async fn live_ollama_answers_from_attached_note() {
    use super::context::{build, ContextRef};
    let model = std::env::var("LLM_TEST_MODEL").expect("set LLM_TEST_MODEL");
    let (_tmp, root, ws) = crate::workspace::test_workspace();
    std::fs::write(root.join("week3.md"), "# Week 3\nThe course codename is BLUE HERON. The exam is on 14 March.").unwrap();
    let history = vec![ChatMessage { role: Role::User, content: "What is the course codename? Answer with the codename only.".into() }];
    let (system, report) = build(&ws, &[ContextRef::File { path: root.join("week3.md").display().to_string() }], &history, 16_384);
    assert!(!report.over_budget);
    let mut messages = vec![ChatMessage { role: Role::System, content: system.unwrap() }];
    messages.extend(history);
    let p = OllamaNative::new("http://127.0.0.1:11434", Some(16_384));
    let mut text = String::new();
    stream_chat(&build_client(), &p, &ChatRequest { model, messages, ..Default::default() }, &CancellationToken::new(), |_, d| text.push_str(d))
        .await
        .unwrap();
    println!("reply: {text:?}");
    assert!(text.to_uppercase().contains("BLUE HERON"), "{text}");
}

/// L8: the model cites the attached note as an `adrianlm://open` link whose
/// path passes `check_ref`. Same setup as `live_ollama_stream_and_cancel`.
#[tokio::test]
#[ignore]
async fn live_ollama_cites_attached_note() {
    use super::context::{build, check_ref, ContextRef};
    let model = std::env::var("LLM_TEST_MODEL").expect("set LLM_TEST_MODEL");
    let (_tmp, root, ws) = crate::workspace::test_workspace();
    std::fs::create_dir_all(root.join("week 3")).unwrap();
    std::fs::write(
        root.join("week 3/linear algebra.md"),
        "# Week 3\n\n## Matrix rank\nThe rank is the number of linearly independent rows.\n\n## Determinants\nA matrix is invertible iff its determinant is non-zero.",
    )
    .unwrap();
    let history = vec![ChatMessage { role: Role::User, content: "When is a matrix invertible? Cite the section.".into() }];
    let (system, _) = build(&ws, &[ContextRef::File { path: root.join("week 3/linear algebra.md").display().to_string() }], &history, 16_384);
    let mut messages = vec![ChatMessage { role: Role::System, content: system.unwrap() }];
    messages.extend(history);
    let p = OllamaNative::new("http://127.0.0.1:11434", Some(16_384));
    let mut text = String::new();
    stream_chat(&build_client(), &p, &ChatRequest { model, messages, ..Default::default() }, &CancellationToken::new(), |_, d| text.push_str(d))
        .await
        .unwrap();
    println!("reply: {text}");
    let start = text.find("adrianlm://open?path=").unwrap_or_else(|| panic!("no reference in: {text}"));
    let link = &text[start + "adrianlm://open?path=".len()..];
    let end = link.find(|c: char| c == '#' || c == ')' || c.is_whitespace()).unwrap_or(link.len());
    let path = percent_decode(&link[..end]);
    assert!(check_ref(&ws, &path).is_ok(), "cited path {path:?} does not resolve");
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let Ok(v) = u8::from_str_radix(&s[i + 1..i + 3], 16) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// L5 exit criterion: a long lecture summarized on a local 8B model.
/// `LLM_TEST_TRANSCRIPT=/path/to/x.transcription.json LLM_TEST_MODEL=gemma4:e4b
///  cargo test --lib live_ollama_summarizes -- --ignored --nocapture`
#[tokio::test]
#[ignore]
async fn live_ollama_summarizes_long_transcript() {
    use super::summarize::{budget, split_transcript, summarize, HttpCompleter};
    use std::time::Instant;
    let model = std::env::var("LLM_TEST_MODEL").expect("set LLM_TEST_MODEL");
    let path = std::env::var("LLM_TEST_TRANSCRIPT").expect("set LLM_TEST_TRANSCRIPT");
    let data: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    let text = super::context::format_transcript(&data, None, None).unwrap();
    let b = budget(16_384).unwrap();
    let parts = split_transcript(&text, b.part);
    println!("transcript ~{} tokens, {} parts", super::context::estimate_tokens(&text), parts.len());

    let p = OllamaNative::new("http://127.0.0.1:11434", Some(16_384));
    let mut c = HttpCompleter { client: build_client(), provider: &p, cancel: CancellationToken::new(), no_think: false };
    let start = Instant::now();
    let mut summary = String::new();
    let out = summarize(
        &mut c,
        &model,
        "lecture",
        &parts,
        b,
        &mut |pr| println!("[{:>5.1}s] {:?}", start.elapsed().as_secs_f32(), pr),
        &mut |ch, d| {
            if ch == Channel::Content {
                summary.push_str(d)
            }
        },
    )
    .await
    .unwrap();
    println!("--- {:.1}s, {:?}, no_think fallback: {}\n{summary}", start.elapsed().as_secs_f32(), out, c.no_think);
    assert!(!out.cancelled && summary.trim_start().starts_with("## Summary"), "{summary}");
}

/// L6 live check against the real API. Needs a key in the environment
/// (never in a file): `ANTHROPIC_API_KEY=… LLM_TEST_ANTHROPIC_MODEL=claude-haiku-5-5
/// cargo test --lib live_anthropic -- --ignored --nocapture`
#[tokio::test]
#[ignore]
async fn live_anthropic_stream_cancel_and_models() {
    let key = std::env::var("ANTHROPIC_API_KEY").expect("set ANTHROPIC_API_KEY");
    let model = std::env::var("LLM_TEST_ANTHROPIC_MODEL").unwrap_or_else(|_| "claude-haiku-5-5".into());
    let client = build_client();
    let p = Anthropic::new("https://api.anthropic.com/v1", Some(key));
    let models = list_models(&client, &p).await.expect("model list");
    println!("{} models, e.g. {:?}", models.len(), models.iter().take(5).collect::<Vec<_>>());
    assert!(models.contains(&model), "{model} not in {models:?}");

    let mut text = String::new();
    let out = stream_chat(&client, &p, &req_with(&model, "Reply with exactly: ok"), &CancellationToken::new(), |_, d| {
        text.push_str(d)
    })
    .await
    .unwrap();
    println!("reply: {text:?} {out:?}");
    assert!(!text.is_empty() && !out.cancelled && out.usage.is_some());

    let cancel = CancellationToken::new();
    let c2 = cancel.clone();
    let mut chunks = 0;
    let out = stream_chat(&client, &p, &req_with(&model, "Count from 1 to 300, one number per line."), &cancel, |_, _| {
        chunks += 1;
        if chunks == 3 {
            c2.cancel();
        }
    })
    .await
    .unwrap();
    assert!(out.cancelled && chunks < 20);
}
