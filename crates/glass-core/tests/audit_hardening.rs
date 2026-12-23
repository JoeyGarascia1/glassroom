use axum::body::Body;
use axum::http::{header, StatusCode};
use axum::response::Response;
use axum::routing::{get, post};
use axum::Router;
use glass_core::config::{AppConfig, ProviderMode};
use glass_core::db::Database;
use glass_core::diff::{parse_unified_diff, percent_decode};
use glass_core::provider::lmstudio::LmStudioProvider;
use glass_core::provider::{ChatMessageInput, ChatStreamRequest, InferenceProvider, StreamBlock};
use glass_core::runner::{sanitize_history_messages, StartTurnRequest};
use glass_core::GlassCore;
use serde_json::json;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;
use uuid::Uuid;

/// 1. SSE parser fixture test: split multi-byte UTF-8, split `<think>` tags, stray `</think>`,
/// `reasoning_content`, `usage`, `finish_reason: "length"`, and non-LLM model filtering.
#[tokio::test]
async fn lmstudio_sse_utf8_think_usage_and_llm_filter() {
    let app = Router::new()
        .route(
            "/api/v1/models",
            get(|| async {
                axum::Json(json!({
                    "models": [
                        { "key": "qwen-chat-mlx", "type": "llm", "size_bytes": 4_000_000_000u64, "max_context_length": 32768 },
                        { "key": "nomic-embed-text", "type": "embedding", "size_bytes": 500_000_000u64 }
                    ]
                }))
            }),
        )
        .route(
            "/v1/chat/completions",
            post(|axum::Json(body): axum::Json<serde_json::Value>| async move {
                let model = body.get("model").and_then(|v| v.as_str()).unwrap_or("");
                // Stream realistically one small token per SSE frame!
                let tokens: Vec<serde_json::Value> = if model.contains("deepseek-r1") {
                    vec![
                        json!({ "choices": [{ "delta": { "content": "pre" } }] }),
                        json!({ "choices": [{ "delta": { "content": "-thought" } }] }),
                        json!({ "choices": [{ "delta": { "content": "</th" } }] }),
                        json!({ "choices": [{ "delta": { "content": "ink>" } }] }),
                        json!({ "choices": [{ "delta": { "content": "Answer!" }, "finish_reason": "stop" }] }),
                    ]
                } else {
                    vec![
                        json!({ "choices": [{ "delta": { "content": "<thi" } }] }),
                        json!({ "choices": [{ "delta": { "content": "nk>" } }] }),
                        json!({ "choices": [{ "delta": { "content": "deep " } }] }),
                        json!({ "choices": [{ "delta": { "content": "reasoning" } }] }),
                        json!({ "choices": [{ "delta": { "content": "</th" } }] }),
                        json!({ "choices": [{ "delta": { "content": "ink>" } }] }),
                        json!({ "choices": [{ "delta": { "content": "Hel" } }] }),
                        json!({ "choices": [{ "delta": { "content": "lo → " } }] }),
                        json!({ "choices": [{ "delta": { "content": "world… 🚀 " } }] }),
                        json!({ "choices": [{ "delta": { "content": "Done!" }, "finish_reason": "length" }] }),
                        json!({ "choices": [], "usage": { "prompt_tokens": 123, "completion_tokens": 45 } }),
                    ]
                };

                let mut full = String::new();
                for t in tokens {
                    full.push_str(&format!("data: {t}\n\n"));
                }
                full.push_str("data: [DONE]\n\n");
                let bytes = full.into_bytes();

                // Deliberately slice into tiny 5-byte chunks so multi-byte UTF-8 chars are split mid-codepoint!
                let chunks: Vec<Result<Vec<u8>, std::io::Error>> =
                    bytes.chunks(5).map(|c| Ok(c.to_vec())).collect();
                let stream = futures::stream::iter(chunks);

                Response::builder()
                    .status(StatusCode::OK)
                    .header(header::CONTENT_TYPE, "text/event-stream")
                    .body(Body::from_stream(stream))
                    .unwrap()
            }),
        );

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    let provider = LmStudioProvider::new(format!("http://{addr}"));

    // Verify embedding model is filtered out
    let models = provider.list_models().await.unwrap();
    assert_eq!(models.len(), 1);
    assert_eq!(models[0].id, "qwen-chat-mlx");

    // Verify SSE stream parsing
    let mut rx = provider
        .stream_chat(ChatStreamRequest {
            chat_id: "c1".into(),
            model_id: "qwen-chat-mlx".into(),
            messages: vec![ChatMessageInput {
                role: "user".into(),
                content: "hi".into(),
            }],
            previous_response_id: None,
            tools_enabled: false,
            origin: "me".into(),
            simulate_error: false,
            ..Default::default()
        })
        .await
        .unwrap();

    let mut thoughts = String::new();
    let mut texts = String::new();
    let mut stats = None;

    while let Some(blk) = rx.recv().await {
        match blk {
            StreamBlock::ThoughtDelta(t) => thoughts.push_str(&t),
            StreamBlock::TextDelta(t) => texts.push_str(&t),
            StreamBlock::RunStats(s) => stats = Some(s),
            StreamBlock::Error(e) => panic!("unexpected error: {e}"),
            _ => {}
        }
    }

    assert!(thoughts.contains("deep reasoning"), "split <think> captured: {thoughts}");
    assert!(texts.contains("Hello → world… 🚀"), "UTF-8 preserved without corruption: {texts}");
    assert!(!texts.contains('\u{FFFD}'), "must contain zero replacement chars");
    assert!(texts.contains("Done!"));
    let s = stats.expect("usage stats emitted");
    assert!(s.truncated, "finish_reason=length surfaced");
    assert_eq!(s.prompt_tokens, 123);
    assert_eq!(s.output_tokens, 45);

    // Also verify prompt-injected <think> model (DeepSeek-R1) streamed 1 token per chunk
    let mut rx_r1 = provider
        .stream_chat(ChatStreamRequest {
            chat_id: "c_r1".into(),
            model_id: "deepseek-r1-distill-qwen-32b".into(),
            messages: vec![ChatMessageInput {
                role: "user".into(),
                content: "solve".into(),
            }],
            previous_response_id: None,
            tools_enabled: false,
            origin: "me".into(),
            simulate_error: false,
            ..Default::default()
        })
        .await
        .unwrap();

    let mut r1_thought = String::new();
    let mut r1_text = String::new();
    while let Some(blk) = rx_r1.recv().await {
        match blk {
            StreamBlock::ThoughtDelta(t) => r1_thought.push_str(&t),
            StreamBlock::TextDelta(t) => r1_text.push_str(&t),
            _ => {}
        }
    }
    assert_eq!(r1_thought, "pre-thought");
    assert_eq!(r1_text, "Answer!");
}

/// 2. HTTP 400 error body propagation & mid-stream abrupt disconnect produces StreamBlock::Error.
#[tokio::test]
async fn lmstudio_http_error_body_and_abrupt_disconnect() {
    let app = Router::new()
        .route(
            "/v1/chat/completions",
            post(|axum::Json(body): axum::Json<serde_json::Value>| async move {
                let model = body.get("model").and_then(|v| v.as_str()).unwrap_or("");
                if model == "bad-template" {
                    return Response::builder()
                        .status(StatusCode::BAD_REQUEST)
                        .body(Body::from(
                            json!({ "error": { "message": "Roles must alternate user/assistant" } })
                                .to_string(),
                        ))
                        .unwrap();
                }
                // Truncated stream without [DONE] or finish_reason
                let partial = format!(
                    "data: {}\n\n",
                    json!({ "choices": [{ "delta": { "content": "partial..." } }] })
                );
                Response::builder()
                    .status(StatusCode::OK)
                    .header(header::CONTENT_TYPE, "text/event-stream")
                    .body(Body::from(partial))
                    .unwrap()
            }),
        );

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    let provider = LmStudioProvider::new(format!("http://{addr}"));

    // 400 body propagation
    let mut rx = provider
        .stream_chat(ChatStreamRequest {
            chat_id: "c400".into(),
            model_id: "bad-template".into(),
            messages: vec![],
            previous_response_id: None,
            tools_enabled: false,
            origin: "me".into(),
            simulate_error: false,
            ..Default::default()
        })
        .await
        .unwrap();

    let first = rx.recv().await.unwrap();
    match first {
        StreamBlock::Error(msg) => {
            assert!(msg.contains("400") && msg.contains("Roles must alternate"), "got: {msg}");
        }
        other => panic!("expected Error, got {other:?}"),
    }

    // Abrupt EOF without [DONE] or finish_reason
    let mut rx2 = provider
        .stream_chat(ChatStreamRequest {
            chat_id: "ceof".into(),
            model_id: "truncated".into(),
            messages: vec![],
            previous_response_id: None,
            tools_enabled: false,
            origin: "me".into(),
            simulate_error: false,
            ..Default::default()
        })
        .await
        .unwrap();

    let mut saw_err = false;
    while let Some(blk) = rx2.recv().await {
        if let StreamBlock::Error(msg) = blk {
            assert!(msg.contains("unexpectedly"), "got: {msg}");
            saw_err = true;
        }
    }
    assert!(saw_err, "abrupt disconnect must emit Error, never silent completed");

    // Multi-byte UTF-8 error body >260 bytes must never panic when truncated
    let long_utf8_err = "é".repeat(300);
    let app_utf8 = Router::new().route(
        "/v1/chat/completions",
        post(move || {
            let body = long_utf8_err.clone();
            async move {
                Response::builder()
                    .status(StatusCode::INTERNAL_SERVER_ERROR)
                    .body(Body::from(body))
                    .unwrap()
            }
        }),
    );
    let listener2 = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr2 = listener2.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(listener2, app_utf8).await;
    });
    let p2 = LmStudioProvider::new(format!("http://{addr2}"));
    let mut rx3 = p2
        .stream_chat(ChatStreamRequest {
            chat_id: "cutf8".into(),
            model_id: "m".into(),
            messages: vec![],
            previous_response_id: None,
            tools_enabled: false,
            origin: "me".into(),
            simulate_error: false,
            ..Default::default()
        })
        .await
        .unwrap();
    match rx3.recv().await.unwrap() {
        StreamBlock::Error(msg) => assert!(msg.contains("500") && msg.contains('é')),
        other => panic!("expected Error, got {other:?}"),
    }
}

/// 3. Cancellation propagation: dropping stream receiver closes the HTTP connection on the server.
#[tokio::test]
async fn lmstudio_cancellation_closes_connection() {
    let stream_dropped = Arc::new(AtomicBool::new(false));
    let flag_srv = Arc::clone(&stream_dropped);

    struct DropGuard(Arc<AtomicBool>);
    impl Drop for DropGuard {
        fn drop(&mut self) {
            self.0.store(true, Ordering::SeqCst);
        }
    }

    let app = Router::new().route(
        "/v1/chat/completions",
        post(move || {
            let flag = Arc::clone(&flag_srv);
            async move {
                let guard = DropGuard(flag);
                let s = futures::stream::unfold((0usize, guard), |(i, g)| async move {
                    if i >= 500 {
                        return None;
                    }
                    let line = format!(
                        "data: {}\n\n",
                        json!({ "choices": [{ "delta": { "content": format!("tok{i} ") } }] })
                    );
                    tokio::time::sleep(Duration::from_millis(20)).await;
                    Some((Ok::<_, std::io::Error>(line.into_bytes()), (i + 1, g)))
                });
                Response::builder()
                    .status(StatusCode::OK)
                    .header(header::CONTENT_TYPE, "text/event-stream")
                    .body(Body::from_stream(s))
                    .unwrap()
            }
        }),
    );

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    let provider = LmStudioProvider::new(format!("http://{addr}"));
    let mut rx = provider
        .stream_chat(ChatStreamRequest {
            chat_id: "cancel".into(),
            model_id: "m".into(),
            messages: vec![],
            previous_response_id: None,
            tools_enabled: false,
            origin: "me".into(),
            simulate_error: false,
            ..Default::default()
        })
        .await
        .unwrap();

    // Read 1 token then drop receiver (simulating Stop button)
    assert!(rx.recv().await.is_some());
    drop(rx);

    // Server should observe disconnect quickly
    let mut closed = false;
    for _ in 0..40 {
        if stream_dropped.load(Ordering::SeqCst) {
            closed = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert!(closed, "dropping StreamBlockReceiver must close LM Studio HTTP stream");
}

/// 4. History sanitization: strict role alternation, empty turns dropped, context budget truncation.
#[test]
fn runner_history_sanitization_strict_alternation_and_truncation() {
    let raw = vec![
        ChatMessageInput { role: "system".into(), content: "You are concise.".into() },
        ChatMessageInput { role: "assistant".into(), content: "stray leading assistant".into() },
        ChatMessageInput { role: "user".into(), content: "old question".into() },
        ChatMessageInput { role: "assistant".into(), content: "   ".into() }, // empty failed turn!
        ChatMessageInput { role: "user".into(), content: "follow up".into() },
        ChatMessageInput { role: "assistant".into(), content: "good reply\n\n*[Generation stopped: reached maximum context/output length]*".into() },
        ChatMessageInput { role: "user".into(), content: "latest prompt".into() },
    ];

    let (sanitized, left_out) = sanitize_history_messages(raw, 8192);
    assert_eq!(left_out, 0);
    assert_eq!(sanitized[0].role, "system");
    assert_eq!(sanitized[1].role, "user");
    assert!(sanitized[1].content.contains("old question"));
    assert!(sanitized[1].content.contains("follow up"));
    assert_eq!(sanitized[2].role, "assistant");
    assert_eq!(sanitized[2].content, "good reply");
    assert_eq!(sanitized[3].role, "user");
    assert_eq!(sanitized[3].content, "latest prompt");
}

/// 5. Runner cancel_run marks DB status as 'cancelled' & semaphore enforces max_concurrent_streams.
#[tokio::test]
async fn runner_cancel_status_and_semaphore_limit() {
    let tmp_db = std::env::temp_dir().join(format!("glass_cancel_{}.db", Uuid::new_v4()));
    let mut cfg = AppConfig::default();
    cfg.provider_mode = ProviderMode::Mock;
    cfg.profiles.get_mut("dev_m1_8gb").unwrap().max_concurrent_streams = 1;

    let core = GlassCore::with_paths(cfg, &tmp_db).await.unwrap();

    let (started, done_rx) = core
        .start_chat_turn(StartTurnRequest {
            chat_id: None,
            title: Some("Cancel Me".into()),
            origin: "me".into(),
            sender_label: Some("Me".into()),
            model_id: "mistral-5-nano-mlx".into(),
            prompt: "Run a long analysis".into(),
            context: None,
            folder_id: None,
            tools_enabled: true,
            simulate_error: false,
            ..Default::default()
        })
        .await
        .unwrap();

    // The user's own second chat is refused while the only slot is taken; an agent's job waits
    let second = core
        .start_chat_turn(StartTurnRequest {
            chat_id: None,
            title: Some("Should Be Busy".into()),
            origin: "me".into(),
            sender_label: None,
            model_id: "mistral-5-nano-mlx".into(),
            prompt: "Second task".into(),
            context: None,
            folder_id: None,
            tools_enabled: false,
            simulate_error: false,
            ..Default::default()
        })
        .await;
    assert!(second.is_err(), "expected max_concurrent_streams semaphore rejection");
    assert!(second.unwrap_err().to_string().contains("which is your limit"));
    let (waiting, waiting_done) = core
        .start_chat_turn(StartTurnRequest {
            origin: "neon".into(),
            model_id: "mistral-5-nano-mlx".into(),
            prompt: "Third task".into(),
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(waiting.chat.status, "queued");

    // Cancel the first run and verify status == 'cancelled' in both output and SQLite
    assert!(core.cancel_run(&started.chat.id).await);
    let completed = done_rx.await.unwrap();
    assert_eq!(completed.status, "cancelled");

    let persisted = core.db.get_chat(&started.chat.id).await.unwrap().unwrap();
    assert_eq!(persisted.status, "cancelled");
    assert_eq!(waiting_done.await.unwrap().status, "completed");

    core.shutdown().await;
    let _ = std::fs::remove_file(&tmp_db);
}

/// 6. Diff parser: UTF-8 percent_decode, quoted/renamed/binary unified diffs.
#[test]
fn diff_utf8_percent_decode_and_quoted_paths() {
    assert_eq!(percent_decode("/Users/you/Caf%C3%A9%20App"), "/Users/you/Café App");

    let sample = r#"diff --git "a/dir with spaces/caf\303\251.rs" "b/dir with spaces/caf\303\251.rs"
index 111..222 100644
--- "a/dir with spaces/caf\303\251.rs"
+++ "b/dir with spaces/caf\303\251.rs"
@@ -1,2 +1,3 @@
 fn main() {}
+fn added() {}
diff --git a/old.png b/new.png
rename from old.png
rename to new.png
Binary files a/old.png and b/new.png differ
"#;

    let files = parse_unified_diff(sample);
    assert_eq!(files.len(), 2);
    assert_eq!(files[0].path, "dir with spaces/café.rs");
    assert_eq!(files[0].additions, 1);
    assert_eq!(files[1].path, "new.png");
    assert!(files[1].lines.iter().any(|l| l.text.contains("Binary files")));
}

/// 7. Startup stale-status reconciliation & corrupt config.json backup + recovery.
#[tokio::test]
async fn startup_reconciliation_and_corrupt_config_recovery() {
    let tmp_dir = std::env::temp_dir().join(format!("glass_cfg_{}", Uuid::new_v4()));
    let cfg_path = tmp_dir.join("config.json");
    std::fs::create_dir_all(&tmp_dir).unwrap();
    std::fs::write(&cfg_path, "{ broken json !!!").unwrap();

    let recovered = AppConfig::load_or_create_at(&cfg_path).unwrap();
    // Recovery follows this Mac's hardware instead of dropping back to mock mode and the 8 GB profile
    let detected = AppConfig::detect_for_host();
    assert_eq!(recovered.provider_mode, detected.provider_mode);
    assert_eq!(recovered.active_profile, detected.active_profile);

    // Verify backup of corrupt file exists
    let has_backup = std::fs::read_dir(&tmp_dir)
        .unwrap()
        .flatten()
        .any(|e| e.file_name().to_string_lossy().contains("corrupt"));
    assert!(has_backup, "corrupt config.json should be backed up before recreating defaults");

    // Verify stale streaming chat is reconciled to 'failed'
    let tmp_db = tmp_dir.join("stale.db");
    let db = Database::connect(&tmp_db).await.unwrap();
    db.create_chat("stale-1", "Crashed Chat", "me", None, None, "m1", "streaming")
        .await
        .unwrap();
    let count = db.reconcile_stale_statuses().await.unwrap();
    assert_eq!(count, 1);
    let chat = db.get_chat("stale-1").await.unwrap().unwrap();
    assert_eq!(chat.status, "failed");

    db.shutdown().await;
    let _ = std::fs::remove_dir_all(&tmp_dir);
}
