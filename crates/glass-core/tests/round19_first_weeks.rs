//! What the first weeks with two large models and two agents would run into (ADR-054). A process of
//! its own, because LM Studio arrives in the middle of one test.
mod common;

use axum::body::{Body, Bytes};
use axum::extract::State;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use glass_core::GlassCore;
use glass_core::config::{AppConfig, ProviderMode};
use glass_core::events::AppEvent;
use glass_core::files::AttachedFile;
use glass_core::provider::Reasoning;
use glass_core::runner::{CancelledBy, JobStatusSnapshot, StartTurnRequest};
use glass_core::shop::ShopModelItem;
use serde_json::{Value, json};
use std::path::PathBuf;
use std::sync::{Arc, LazyLock, Mutex};
use std::time::Duration;

/// Where the program of LM Studio will be. Nothing is there at first
static LMS: LazyLock<PathBuf> = LazyLock::new(|| {
    let path = std::env::temp_dir().join(format!("glassroom_lms_{}", uuid::Uuid::new_v4()));
    unsafe { std::env::set_var("GLASSROOM_LMS_PATH", &path) };
    path
});

#[derive(Default)]
struct Fake {
    chats: Mutex<Vec<Value>>,
    /// What the next answers say
    says: Mutex<String>,
    /// How long the list of models takes
    slow: Mutex<Duration>,
}

async fn models(State(f): State<Arc<Fake>>) -> Json<Value> {
    let slow = *f.slow.lock().unwrap();
    tokio::time::sleep(slow).await;
    let model = |id: &str, options: &[&str], default: &str| {
        json!({"type": "llm", "key": id, "display_name": id, "architecture": "test", "size_bytes": 1_000_000,
            "quantization": {"name": "4bit"}, "params_string": "270M", "format": "mlx", "max_context_length": 8192,
            "loaded_instances": [{"id": id, "config": {"context_length": 8192}}],
            "capabilities": {"reasoning": {"allowed_options": options, "default": default}}})
    };
    Json(json!({"models": [
        model("qwen4", &["off", "low", "high", "xhigh"], "high"),
        model("muse", &["low", "medium", "high", "xhigh"], "xhigh"),
        model("muse-held", &["low", "medium", "high", "xhigh"], "xhigh"),
        model("muse-silent", &["low", "medium", "high", "xhigh"], "xhigh"),
    ]}))
}

async fn chat(State(f): State<Arc<Fake>>, Json(body): Json<Value>) -> Response {
    let held = body["model"] == "muse-held";
    if body["model"] == "muse-silent" {
        f.chats.lock().unwrap().push(body);
        return Body::from_stream(futures::stream::pending::<std::io::Result<Bytes>>()).into_response();
    }
    f.chats.lock().unwrap().push(body);
    let says = f.says.lock().unwrap().clone();
    let event = |value: Value| Ok::<_, std::io::Error>(Bytes::from(format!("data: {value}\n\n")));
    let text = event(json!({"choices": [{"delta": {"content": says}}]}));
    if held {
        let first = futures::stream::iter([text]);
        return Body::from_stream(futures::StreamExt::chain(first, futures::stream::pending())).into_response();
    }
    let end = event(json!({"choices": [{"delta": {}, "finish_reason": "stop"}]}));
    Body::from_stream(futures::stream::iter([text, end, Ok(Bytes::from("data: [DONE]\n\n"))])).into_response()
}

struct Rig {
    core: Arc<GlassCore>,
    fake: Arc<Fake>,
    dir: PathBuf,
}

impl Drop for Rig {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

impl Rig {
    async fn new(mode: ProviderMode) -> Self {
        LazyLock::force(&LMS);
        let fake = Arc::new(Fake::default());
        let app = Router::new()
            .route("/api/v1/models", get(models))
            .route("/api/v1/models/download", post(async || Json(json!({"status": "completed", "job_id": "j", "total_size_bytes": 9}))))
            .route("/v1/chat/completions", post(chat))
            .with_state(Arc::clone(&fake));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, common::both_addresses(app, addr)).await.unwrap() });
        let dir = std::env::temp_dir().join(format!("glassroom_r19_{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let cfg = AppConfig {
            auto_live: mode == ProviderMode::Mock,
            provider_mode: mode,
            lm_studio_base_url: format!("http://{addr}"),
            mcp_port: 0,
            ..Default::default()
        };
        let core = GlassCore::with_paths(cfg, &dir.join("g.db")).await.unwrap();
        Self { core, fake, dir }
    }

    /// Runs one turn to its end. Returns the chat, the job, and what the model was sent
    async fn turn(&self, req: StartTurnRequest, says: &str) -> (String, JobStatusSnapshot, Value) {
        *self.fake.says.lock().unwrap() = says.to_string();
        let (started, done) = self.core.start_chat_turn(req).await.unwrap();
        assert_eq!(done.await.unwrap().status, "completed");
        let job = self.core.get_job_status(&started.job_id).await.unwrap();
        let body = self.fake.chats.lock().unwrap().last().unwrap().clone();
        (started.chat.id, job, body)
    }
}

fn from(origin: &str, model: &str, chat: Option<&str>) -> StartTurnRequest {
    StartTurnRequest {
        origin: origin.into(),
        model_id: model.into(),
        chat_id: chat.map(Into::into),
        prompt: "What does it say?".into(),
        ..Default::default()
    }
}

fn file(lines: Option<(u32, u32)>, text: &str) -> AttachedFile {
    AttachedFile { path: "/w/a.log".into(), lines, text: text.into(), tokens: 20, part_of: None }
}

fn sent(body: &Value) -> Vec<&str> {
    body["messages"].as_array().unwrap().iter().filter(|m| m["role"] == "user").map(|m| m["content"].as_str().unwrap()).collect()
}

/// An agent sends a file, changes it and sends it again in the same chat.
#[tokio::test(flavor = "multi_thread")]
async fn only_the_newest_copy_of_a_file_counts() {
    let r = Rig::new(ProviderMode::Live).await;
    let ask = |chat: Option<&str>, file: AttachedFile| StartTurnRequest { files: vec![file], ..from("claude", "muse", chat) };
    let old = "error: the disk is full today\nretrying the upload in a minute\n";
    let new = "error: the token has expired\nretrying the upload in a minute\n";
    let (chat, job, _) = r.turn(ask(None, file(None, old)), "> error: the disk is full today").await;
    assert_eq!(job.quotes.unwrap().in_file, ["a.log:1"]);

    let (_, job, body) = r.turn(ask(Some(&chat), file(None, old)), "> error: the disk is full today").await;
    let said = sent(&body);
    assert_eq!(said.iter().filter(|m| m.contains("disk is full")).count(), 1, "{said:?}");
    assert!(said.last().unwrap().contains("/w/a.log is above and has not changed since."), "{said:?}");
    assert_eq!(job.quotes.unwrap().in_file, ["a.log:1"], "it still counts as sent");

    let answer = "> error: the disk is full today\n> error: the token has expired\n> retrying the upload in a minute";
    let (_, job, body) = r.turn(ask(Some(&chat), file(None, new)), answer).await;
    let last = sent(&body).last().unwrap().to_string();
    assert!(last.starts_with("This copy of /w/a.log is newer") && last.contains("token has expired"), "{last}");
    let quotes = job.quotes.unwrap();
    assert_eq!(quotes.in_file, ["a.log:1", "a.log:2"]);
    assert_eq!(quotes.not_in_file.len() + quotes.differs.len(), 1, "{quotes:?}");

    // Other lines of the same file are no newer copy of it
    let (_, job, body) = r.turn(ask(Some(&chat), file(Some((2, 2)), "retrying the upload in a minute")), "> error: the token has expired").await;
    assert!(sent(&body).last().unwrap().starts_with("<file "), "{body}");
    assert_eq!(job.quotes.unwrap().in_file, ["a.log:1"]);
}

/// Once the older messages no longer fit, "above" would point to nothing.
#[tokio::test(flavor = "multi_thread")]
async fn a_file_goes_out_again_when_its_message_is_left_out() {
    let r = Rig::new(ProviderMode::Live).await;
    let text = "one line of many words in a file\n".repeat(300);
    let ask = |chat: Option<&str>| StartTurnRequest { files: vec![file(None, &text)], ..from("claude", "muse", chat) };
    let (chat, ..) = r.turn(ask(None), "ok").await;
    let filler = StartTurnRequest { prompt: "word ".repeat(4_000), ..from("claude", "muse", Some(&chat)) };
    r.turn(filler, "ok").await;
    let (_, job, body) = r.turn(ask(Some(&chat)), "ok").await;
    assert!(job.history_trimmed > 0);
    assert!(sent(&body).last().unwrap().contains(&text), "the model has to see the file");
}

/// Another level begins the prompt differently, so the model would read the files again.
#[tokio::test(flavor = "multi_thread")]
async fn the_user_goes_on_at_the_level_of_the_agent() {
    let r = Rig::new(ProviderMode::Live).await;
    let low = StartTurnRequest { reasoning: Some(Reasoning::Low), ..from("claude", "muse", None) };
    let (chat, _, body) = r.turn(low, "ok").await;
    assert_eq!(body["reasoning_effort"], "low");
    let (_, _, body) = r.turn(from("me", "muse", Some(&chat)), "ok").await;
    assert_eq!(body["reasoning_effort"], "low");
    let high = StartTurnRequest { reasoning: Some(Reasoning::High), ..from("me", "muse", Some(&chat)) };
    assert_eq!(r.turn(high, "ok").await.2["reasoning_effort"], "high", "the user's choice");
    assert_eq!(r.turn(from("me", "muse", Some(&chat)), "ok").await.2["reasoning_effort"], "low");
    // Another model has read nothing yet, and a chat of the user's own has no such level
    assert_eq!(r.turn(from("me", "qwen4", Some(&chat)), "ok").await.2["reasoning_effort"], Value::Null);
    assert_eq!(r.turn(from("me", "muse", None), "ok").await.2["reasoning_effort"], Value::Null);
}

/// Muse Glimmer may answer without thinking first. What it wrote until then is an answer.
#[tokio::test(flavor = "multi_thread")]
async fn a_stopped_answer_without_thoughts_is_an_answer() {
    let r = Rig::new(ProviderMode::Live).await;
    *r.fake.says.lock().unwrap() = "The first half of an answer".into();
    let (job, done) = r.core.start_chat_turn(from("claude", "muse-held", None)).await.unwrap();
    // Taken for a thought, it would never get as far as writing
    for _ in 0..250 {
        if r.core.get_job_status(&job.job_id).await.unwrap().phase == "streaming" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    r.core.cancel_run_by(&job.job_id, CancelledBy::User).await;
    let out = done.await.unwrap();
    assert_eq!((out.status.as_str(), out.output_text.as_str()), ("cancelled", "The first half of an answer"));
}

/// Opened before LM Studio was installed, the app finds it without being closed.
#[tokio::test(flavor = "multi_thread")]
async fn lm_studio_is_found_once_it_is_installed() {
    let r = Rig::new(ProviderMode::Mock).await;
    let mut events = r.core.events.subscribe();
    r.core.startup().await;
    assert_eq!(r.core.config.read().await.provider_mode, ProviderMode::Mock);
    std::fs::write(&*LMS, "#!/bin/sh\n").unwrap();
    let told = tokio::time::timeout(Duration::from_secs(20), async {
        loop {
            if let AppEvent::Notice { message, .. } = events.recv().await.unwrap()
                && message.starts_with("LM Studio is here now")
            {
                break;
            }
        }
    });
    let told = told.await;
    std::fs::remove_file(&*LMS).unwrap();
    told.expect("it was not found");
    let cfg = r.core.config.read().await.clone();
    assert_eq!((cfg.provider_mode, cfg.auto_live), (ProviderMode::Live, false));
    assert!(r.core.list_models().await.unwrap().iter().any(|m| m.id == "muse"));
    r.core.shutdown().await;
}

/// LM Studio puts another version of a model under the name of the one that is there.
#[tokio::test(flavor = "multi_thread")]
async fn a_download_that_adds_no_model_is_explained() {
    let r = Rig::new(ProviderMode::Live).await;
    let mut events = r.core.events.subscribe();
    let item: ShopModelItem = serde_json::from_value(json!({"id": "test/muse-6bit", "display_name": "Muse 6bit", "author": "test",
        "source": "huggingface", "family": "other", "quantization": "6bit", "format": "mlx", "estimated_size_gb": 0.1,
        "max_context_length": 4096, "downloads": 0, "likes": 0, "url": "", "summary": ""})).unwrap();
    r.core.download_shop_model(item).await.unwrap();
    let told = tokio::time::timeout(Duration::from_secs(20), async {
        loop {
            if let AppEvent::Notice { message, .. } = events.recv().await.unwrap() {
                break message;
            }
        }
    });
    let told = told.await.expect("nothing was said");
    assert!(told.contains("Muse 6bit") && told.contains("another version"), "{told}");
}

/// Two parts of a file that has changed, in one message. Each is newer, and both count.
#[tokio::test(flavor = "multi_thread")]
async fn two_parts_of_a_changed_file_both_count() {
    let r = Rig::new(ProviderMode::Live).await;
    let ask = |chat: Option<&str>, files: Vec<AttachedFile>| StartTurnRequest { files, ..from("claude", "muse", chat) };
    let lines = |word: &str| (1..=9).map(|n| format!("{word} line {n} of the log\n")).collect::<String>();
    let part = |from: usize, to: usize| {
        let text = lines("new").lines().skip(from - 1).take(to + 1 - from).collect::<Vec<_>>().join("\n");
        file(Some((from as u32, to as u32)), &text)
    };
    let (chat, ..) = r.turn(ask(None, vec![file(None, &lines("old"))]), "ok").await;
    let answer = "> new line 2 of the log\n> new line 8 of the log";
    let (_, job, body) = r.turn(ask(Some(&chat), vec![part(1, 3), part(7, 9)]), answer).await;
    let last = sent(&body).last().unwrap().to_string();
    assert_eq!(last.matches("Where they differ, only this one counts.").count(), 2, "{last}");
    assert_eq!(job.quotes.unwrap().in_file, ["a.log:2", "a.log:8"]);
}

/// Stopped before its first word, a question must not become a part of the next one.
#[tokio::test(flavor = "multi_thread")]
async fn a_question_stopped_early_stays_apart_from_the_next() {
    let r = Rig::new(ProviderMode::Live).await;
    let first = StartTurnRequest { prompt: "Write about a lighthouse.".into(), ..from("me", "muse-silent", None) };
    let (job, done) = r.core.start_chat_turn(first).await.unwrap();
    for _ in 0..250 {
        if !r.fake.chats.lock().unwrap().is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    r.core.cancel_run_by(&job.job_id, CancelledBy::User).await;
    assert_eq!(done.await.unwrap().status, "cancelled");
    let next = StartTurnRequest { prompt: "What is 17 times 23?".into(), ..from("me", "muse", Some(&job.chat.id)) };
    let (_, _, body) = r.turn(next, "391").await;
    let said: Vec<(&str, &str)> = body["messages"].as_array().unwrap().iter()
        .map(|m| (m["role"].as_str().unwrap(), m["content"].as_str().unwrap()))
        .collect();
    assert_eq!(said, [
        ("user", "Write about a lighthouse."),
        ("assistant", "(Stopped by the user before an answer.)"),
        ("user", "What is 17 times 23?"),
    ]);
}

/// Agents' jobs hold whole files, so after some months a common word is in thousands of them.
#[tokio::test(flavor = "multi_thread")]
async fn search_shows_the_users_own_chats_first() {
    let r = Rig::new(ProviderMode::Live).await;
    let ask = |origin: &str, prompt: &str| StartTurnRequest { prompt: prompt.into(), ..from(origin, "muse", None) };
    let (own, ..) = r.turn(ask("me", "How much memory does it take?"), "ok").await;
    let (spoken, ..) = r.turn(ask("voice", "Is there memory left?"), "ok").await;
    let mut jobs = Vec::new();
    for _ in 0..3 {
        jobs.push(r.turn(ask("claude", "Find memory in the log"), "ok").await.0);
    }
    let found: Vec<String> = r.core.search_chats("memory").await.unwrap().into_iter().map(|c| c.id).collect();
    jobs.reverse();
    assert_eq!(found, [vec![spoken, own], jobs].concat());
}

/// It was "started" although it was running, and the user was told that it didn't start.
#[tokio::test(flavor = "multi_thread")]
async fn a_busy_lm_studio_is_not_called_closed() {
    let r = Rig::new(ProviderMode::Live).await;
    *r.fake.slow.lock().unwrap() = Duration::from_secs(12);
    let begun = std::time::Instant::now();
    let err = r.core.list_models_waking().await.unwrap_err().to_string();
    assert!(err.contains("too busy to answer") && begun.elapsed() < Duration::from_secs(25), "{err}");
}
