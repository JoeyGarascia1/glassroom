//! Chats appear without waiting for LM Studio, a model loads while the user
//! types, and long texts say how long reading takes.
mod common;

use axum::extract::State;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use glass_core::GlassCore;
use glass_core::config::{AppConfig, ProviderMode};
use glass_core::events::AppEvent;
use glass_core::provider::{ModelState, StreamBlock};
use glass_core::runner::StartTurnRequest;
use serde_json::{Value, json};
use sqlx::Connection;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, Once};
use std::time::{Duration, Instant};
use tokio::sync::Semaphore;

const PROFILE: &str = "dev_m1_8gb";

struct Fake {
    /// Name, size in GiB, loaded
    models: Mutex<Vec<(&'static str, u64, bool)>>,
    /// Every load and unload, in order
    done: Mutex<Vec<String>>,
    /// The list answers after this long
    list_delay: Mutex<Duration>,
    /// Loads finish once per permit
    loads: Semaphore,
}

async fn list(State(f): State<Arc<Fake>>) -> Json<Value> {
    let delay = *f.list_delay.lock().unwrap();
    tokio::time::sleep(delay).await;
    let rows: Vec<Value> = f
        .models
        .lock()
        .unwrap()
        .iter()
        .map(|(id, gib, loaded)| {
            let copies = if *loaded { json!([{"id": id, "config": {"context_length": 40_000}}]) } else { json!([]) };
            json!({"type": "llm", "key": id, "display_name": id, "architecture": "test",
                "size_bytes": (gib << 30).max(1_000_000), "params_string": "270M", "format": "mlx",
                "loaded_instances": copies, "max_context_length": 200_000})
        })
        .collect();
    Json(json!({ "models": rows }))
}

fn set(f: &Fake, id: &str, now: bool, what: &str) {
    f.models.lock().unwrap().iter_mut().find(|m| m.0 == id).unwrap().2 = now;
    f.done.lock().unwrap().push(format!("{what} {id}"));
}

async fn load(State(f): State<Arc<Fake>>, Json(b): Json<Value>) -> Json<Value> {
    let id = b["model"].as_str().unwrap();
    f.loads.acquire().await.unwrap().forget();
    set(&f, id, true, "load");
    Json(json!({"status": "loaded", "instance_id": id, "load_config": {"context_length": b["context_length"]}}))
}

async fn unload(State(f): State<Arc<Fake>>, Json(b): Json<Value>) -> Json<Value> {
    set(&f, b["instance_id"].as_str().unwrap(), false, "unload");
    Json(json!({}))
}

async fn chat() -> Response {
    let sse = format!(
        "data: {}\n\ndata: {}\n\ndata: [DONE]\n\n",
        json!({"choices": [{"delta": {"content": "ok"}}]}),
        json!({"choices": [{"delta": {}, "finish_reason": "stop"}], "usage": {"prompt_tokens": 9, "completion_tokens": 1}}),
    );
    ([("content-type", "text/event-stream")], sse).into_response()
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
    async fn new(models: &[(&'static str, u64, bool)], at_once: usize, unloads: bool) -> Self {
        // These tests must never start or stop the LM Studio on this Mac
        static NO_LMS: Once = Once::new();
        NO_LMS.call_once(|| unsafe { std::env::set_var("GLASSROOM_LMS_PATH", "/nonexistent/lms") });
        let fake = Arc::new(Fake {
            models: Mutex::new(models.to_vec()),
            done: Mutex::default(),
            list_delay: Mutex::default(),
            loads: Semaphore::new(100),
        });
        let app = Router::new()
            .route("/api/v1/models", get(list))
            .route("/api/v1/models/load", post(load))
            .route("/api/v1/models/unload", post(unload))
            .route("/v1/chat/completions", post(chat))
            .with_state(Arc::clone(&fake));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, common::both_addresses(app, addr)).await.unwrap() });
        let dir = std::env::temp_dir().join(format!("glassroom_r10_{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut cfg = AppConfig {
            provider_mode: ProviderMode::Live,
            lm_studio_base_url: format!("http://{addr}"),
            ..Default::default()
        };
        let p = cfg.profiles.get_mut(PROFILE).unwrap();
        p.max_concurrent_models = at_once;
        p.auto_unload_on_switch = unloads;
        p.default_context_length = 40_000;
        let core = GlassCore::with_paths(cfg, &dir.join("g.db")).await.unwrap();
        Self { core, fake, dir }
    }

    fn done(&self) -> Vec<String> {
        self.fake.done.lock().unwrap().clone()
    }

    async fn loaded(&self) -> Vec<String> {
        let models = self.core.list_models().await.unwrap();
        models.into_iter().filter(|m| m.state == ModelState::Loaded).map(|m| m.id).collect()
    }

    async fn settle(&self) {
        // A load ends with a new list, and only then is its lock free
        for _ in 0..200 {
            tokio::time::sleep(Duration::from_millis(10)).await;
            if self.fake.loads.available_permits() > 0 {
                break;
            }
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }

    async fn says(&self, model: &str, prompt: &str) -> (String, String) {
        let req = StartTurnRequest {
            origin: "me".into(),
            model_id: model.into(),
            prompt: prompt.into(),
            ..Default::default()
        };
        let (started, done) = self.core.start_chat_turn(req).await.unwrap();
        (started.chat.id, done.await.unwrap().status)
    }
}

/// The chats are there at once, however long LM Studio takes, and the window knows that the empty
/// list means nothing.
#[tokio::test(flavor = "multi_thread")]
async fn chats_dont_wait_for_a_slow_lm_studio() {
    let r = Rig::new(&[("a", 0, false)], 2, false).await;
    r.says("a", "Hello").await;
    let quick = r.core.first_state().await.unwrap();
    assert_eq!((quick.models.len(), quick.models_pending, quick.chats.len()), (1, false, 1));

    *r.fake.list_delay.lock().unwrap() = Duration::from_secs(4);
    let from = Instant::now();
    let state = r.core.first_state().await.unwrap();
    assert!(from.elapsed() < Duration::from_secs(2), "{:?}", from.elapsed());
    assert_eq!((state.models.len(), state.models_pending, state.chats.len()), (0, true, 1));
}

/// Typing loads the model once, the answer then finds it, and nothing else has to go for it.
#[tokio::test(flavor = "multi_thread")]
async fn typing_loads_the_model_if_there_is_room() {
    let r = Rig::new(&[("a", 0, false), ("b", 0, false), ("huge", 900, false)], 1, true).await;
    assert!(!r.core.warm_model("gone").await.unwrap());
    assert!(!r.core.warm_model("huge").await.unwrap(), "it doesn't fit");
    assert!(r.done().is_empty());

    assert!(r.core.warm_model("a").await.unwrap());
    r.settle().await;
    assert!(!r.core.warm_model("a").await.unwrap(), "it is there already");
    assert_eq!(r.says("a", "Hello").await.1, "completed");
    assert_eq!(r.done(), ["load a"]);

    // "a" was used, and only one model may be loaded: typing for "b" leaves it alone, sending doesn't
    assert!(!r.core.warm_model("b").await.unwrap());
    assert_eq!(r.done(), ["load a"]);
    assert_eq!(r.says("b", "Hello").await.1, "completed");
    assert_eq!(r.done(), ["load a", "unload a", "load b"]);
}

/// While another load runs, typing starts none. A message sent during its own load waits for that.
#[tokio::test(flavor = "multi_thread")]
async fn a_message_uses_the_load_that_typing_started() {
    let r = Rig::new(&[("a", 0, false), ("b", 0, false)], 2, false).await;
    r.fake.loads.forget_permits(100);
    assert!(r.core.warm_model("a").await.unwrap());
    assert!(!r.core.warm_model("b").await.unwrap());
    let says = r.says("a", "Hello");
    let release = async {
        tokio::time::sleep(Duration::from_millis(200)).await;
        r.fake.loads.add_permits(100);
    };
    let ((_, status), ()) = tokio::join!(says, release);
    assert_eq!(status, "completed");
    assert_eq!(r.done(), ["load a"]);
}

/// Where models are never unloaded by themselves, one that only typing loaded still makes way:
/// the user never asked for it. One that was used doesn't.
#[tokio::test(flavor = "multi_thread")]
async fn a_model_nobody_asked_for_makes_way() {
    let r = Rig::new(&[("a", 0, false), ("b", 0, false), ("c", 0, false)], 1, false).await;
    assert!(r.core.warm_model("a").await.unwrap());
    r.settle().await;
    assert_eq!(r.says("b", "Hello").await.1, "completed");
    assert_eq!(r.done(), ["load a", "unload a", "load b"]);
    assert_eq!(r.says("c", "Hello").await.1, "failed");
    assert_eq!(r.loaded().await, ["b"]);

    // Used once, it is like any other
    r.core.unload_model("b").await.unwrap();
    assert!(r.core.warm_model("a").await.unwrap());
    r.settle().await;
    assert_eq!(r.says("a", "Hello").await.1, "completed");
    assert_eq!(r.says("b", "Hello").await.1, "failed");
    assert_eq!(r.loaded().await, ["a"]);
}

/// How long reading takes comes from earlier first messages that the model had to read in full.
#[tokio::test(flavor = "multi_thread")]
async fn long_texts_say_how_long_reading_takes() {
    let r = Rig::new(&[("a", 0, false), ("b", 0, false)], 2, true).await;
    // About 20,000 tokens, each with another start
    let long = |n: u32| format!("Log {n}\n{}", "some words of a long log file\n".repeat(2700));
    let mut events = r.core.events.subscribe();
    let mut expected = async |model: &str, prompt: &str| {
        while events.try_recv().is_ok() {}
        let (chat, status) = r.says(model, prompt).await;
        let saved = r.core.get_chat_detail(&chat).await.unwrap().unwrap();
        assert_eq!(status, "completed", "{:?}", saved.messages.last().unwrap().blocks);
        let told = std::iter::from_fn(|| events.try_recv().ok()).find_map(|e| match e {
            AppEvent::StreamBlockReceived {
                block: StreamBlock::PromptEval { expected_ms, .. },
                ..
            } => Some(expected_ms),
            _ => None,
        });
        (chat, told.expect("reading is announced"))
    };
    let db = r.dir.join("g.db");
    // What the engine measured, as if it had been a real model
    let took = async |chat: &str, tokens: u32, ms: u32| {
        let mut conn = sqlx::SqliteConnection::connect(&format!("sqlite://{}", db.display())).await.unwrap();
        sqlx::query("UPDATE messages SET prompt_tokens = ?, ttft_ms = ? WHERE chat_id = ? AND role = 'assistant'")
            .bind(tokens)
            .bind(ms)
            .bind(chat)
            .execute(&mut conn)
            .await
            .unwrap();
        conn.close().await.unwrap();
    };

    let (first, told) = expected("a", &long(1)).await;
    assert_eq!(told, None, "nothing is known yet");
    took(&first, 20_000, 40_000).await;
    let (second, told) = expected("a", &long(2)).await;
    assert_eq!(told, None, "one case could be anything");
    took(&second, 20_000, 40_000).await;

    let (third, told) = expected("a", &long(3)).await;
    let told = told.expect("two cases are known");
    assert!((30_000..50_000).contains(&told), "{told}");
    took(&third, 20_000, 40_000).await;

    // The same text again went fast, because LM Studio still knew it. That says nothing about others
    let (again, told) = expected("a", &long(3)).await;
    assert_eq!(told, None, "it may still be known");
    took(&again, 20_000, 200).await;
    let (_, told) = expected("a", &long(4)).await;
    assert!((30_000..50_000).contains(&told.unwrap()), "{told:?}");

    assert_eq!(expected("a", "Short").await.1, None);
    assert_eq!(expected("b", &long(5)).await.1, None, "another model has its own speed");
}
