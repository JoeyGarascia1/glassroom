use axum::body::Body;
use axum::http::header;
use axum::response::Response;
use axum::routing::post;
use axum::{Json, Router};
use glass_core::db::{Database, MessageBlockRecord};
use glass_core::provider::lmstudio::LmStudioProvider;
use glass_core::provider::{ChatMessageInput, ChatStreamRequest, InferenceProvider, StreamBlock};
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};
use tokio::net::TcpListener;

/// Regression test: `/api/v1/chat` MUST emit `StreamBlock::Error` when the connection drops
/// mid-stream after emitting partial `message.delta` chunks without a terminal `chat.end`.
#[tokio::test]
async fn v1_chat_mid_stream_drop_is_error_not_completed() {
    let app = Router::new().route(
        "/api/v1/chat",
        post(|| async {
            let sse = concat!(
                "event: prompt_processing.progress\n",
                "data: {\"type\":\"prompt_processing.progress\",\"progress\":0.5}\n\n",
                "event: message.delta\n",
                "data: {\"type\":\"message.delta\",\"content\":\"Half an answer\"}\n\n",
            );
            Response::builder()
                .status(200)
                .header(header::CONTENT_TYPE, "text/event-stream")
                .body(Body::from(sse))
                .unwrap()
        }),
    );

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    let provider = LmStudioProvider::new(format!("http://{addr}"));
    let mut rx = provider
        .stream_chat(ChatStreamRequest {
            chat_id: "c1".into(),
            model_id: "qwen".into(),
            messages: vec![ChatMessageInput {
                role: "user".into(),
                content: "hello".into(),
            }],
            origin: "claude".into(),
            ..Default::default()
        })
        .await
        .unwrap();

    let mut saw_progress = false;
    let mut saw_error = false;
    let mut saw_stats = false;
    while let Some(blk) = rx.recv().await {
        match blk {
            StreamBlock::PromptEval { pct, .. } if pct > 0.0 => saw_progress = true,
            StreamBlock::Error(_) => saw_error = true,
            StreamBlock::RunStats(_) => saw_stats = true,
            _ => {}
        }
    }
    assert!(saw_progress, "expected prompt_processing.progress");
    assert!(saw_error, "abrupt drop without chat.end must emit Error");
    assert!(!saw_stats, "abrupt drop must not emit RunStats");
}

/// Regression test: multi-turn chats never rely on server-side `previous_response_id` state,
/// ensuring trimmed or edited turns are sent cleanly via `/v1/chat/completions`.
#[tokio::test]
async fn multi_turn_uses_completions_history_not_previous_response_id() {
    let seen_paths: Arc<Mutex<Vec<String>>> = Arc::default();
    let p_v1 = Arc::clone(&seen_paths);
    let p_cc = Arc::clone(&seen_paths);

    let app = Router::new()
        .route(
            "/api/v1/chat",
            post(move |Json(_body): Json<Value>| {
                let paths = Arc::clone(&p_v1);
                async move {
                    paths.lock().unwrap().push("/api/v1/chat".into());
                    Response::builder().status(500).body(Body::empty()).unwrap()
                }
            }),
        )
        .route(
            "/v1/chat/completions",
            post(move |Json(_body): Json<Value>| {
                let paths = Arc::clone(&p_cc);
                async move {
                    paths.lock().unwrap().push("/v1/chat/completions".into());
                    let sse = concat!(
                        "data: {\"choices\":[{\"delta\":{\"content\":\"Updated reply\"},\"finish_reason\":\"stop\"}]}\n\n",
                        "data: [DONE]\n\n"
                    );
                    Response::builder()
                        .status(200)
                        .header(header::CONTENT_TYPE, "text/event-stream")
                        .body(Body::from(sse))
                        .unwrap()
                }
            }),
        );

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    let provider = LmStudioProvider::new(format!("http://{addr}"));
    let mut rx = provider
        .stream_chat(ChatStreamRequest {
            chat_id: "c2".into(),
            model_id: "qwen".into(),
            messages: vec![
                ChatMessageInput { role: "user".into(), content: "Turn 1".into() },
                ChatMessageInput { role: "assistant".into(), content: "Answer 1".into() },
                ChatMessageInput { role: "user".into(), content: "Turn 2".into() },
            ],
            previous_response_id: Some("resp_stale_123".into()),
            origin: "me".into(),
            ..Default::default()
        })
        .await
        .unwrap();

    let mut text = String::new();
    while let Some(blk) = rx.recv().await {
        if let StreamBlock::TextDelta(t) = blk {
            text.push_str(&t);
        }
    }
    assert_eq!(text, "Updated reply");
    assert_eq!(seen_paths.lock().unwrap().as_slice(), &["/v1/chat/completions"]);
}

/// Regression test: `search_chats` matches substrings inside identifiers (e.g. `budget` inside
/// `metal_budget_gb`) and never depends on FTS5 virtual tables.
#[tokio::test]
async fn search_finds_substrings_inside_words() {
    let dir = std::env::temp_dir().join(format!("glassroom_r11_{}", uuid::Uuid::new_v4()));
    let db_path = dir.join("glassroom.db");
    let db = Database::connect(&db_path).await.unwrap();

    db.create_chat("c1", "Tuning", "me", None, None, "qwen", "completed")
        .await
        .unwrap();
    db.insert_message("m1", "c1", "user").await.unwrap();
    db.upsert_block(&MessageBlockRecord {
        id: "b1".into(),
        message_id: "m1".into(),
        seq_index: 0,
        block_type: "text".into(),
        content: "Check metal_budget_gb and err429".into(),
        metadata_json: json!({}).to_string(),
    })
    .await
    .unwrap();

    let hits_budget = db.search_chats("budget").await.unwrap();
    assert_eq!(hits_budget.len(), 1);
    assert_eq!(hits_budget[0].id, "c1");

    let hits_429 = db.search_chats("429").await.unwrap();
    assert_eq!(hits_429.len(), 1);
    assert_eq!(hits_429[0].id, "c1");

    db.shutdown().await;
    let _ = std::fs::remove_dir_all(&dir);
}
