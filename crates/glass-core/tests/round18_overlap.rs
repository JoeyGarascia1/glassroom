//! Jobs that meet: a message to a model that is being unloaded, a second try that ends early, an app
//! that ends in the middle of a test, and all of it at once (ADR-053).
mod common;

use axum::body::{Body, Bytes};
use axum::extract::State;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use glass_core::GlassCore;
use glass_core::config::{AppConfig, ProviderMode};
use glass_core::events::AppEvent;
use glass_core::runner::admission::MemoryState;
use glass_core::runner::{CancelledBy, StartTurnRequest};
use serde_json::{Value, json};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, Once};
use std::time::{Duration, Instant};

const MODELS: [&str; 7] =
    ["longer", "big", "small", "third", "held", "echo", "x"];

#[derive(Default)]
struct Fake {
    installed: Mutex<Vec<String>>,
    loaded: Mutex<Vec<String>>,
    loads: Mutex<Vec<String>>,
    chats: Mutex<Vec<(Instant, Value)>>,
    /// When a "held" answer lost its reader
    closed: Mutex<Vec<Instant>>,
}

impl Fake {
    fn requests(&self, model: &str) -> usize {
        let chats = self.chats.lock().unwrap();
        chats.iter().filter(|(_, b)| b["model"] == model).count()
    }
}

struct Open(Arc<Fake>);
impl Drop for Open {
    fn drop(&mut self) {
        self.0.closed.lock().unwrap().push(Instant::now());
    }
}

async fn models(State(f): State<Arc<Fake>>) -> Json<Value> {
    let loaded = f.loaded.lock().unwrap().clone();
    let installed = f.installed.lock().unwrap().clone();
    let rows: Vec<Value> = installed
        .iter()
        .map(|id| {
            let instances: Vec<Value> =
                loaded.iter().filter(|l| *l == id).map(|l| json!({"id": l, "config": {}})).collect();
            json!({"type": "llm", "key": id, "display_name": id, "architecture": "test",
                "quantization": {"name": "4bit"}, "size_bytes": if id == "big" { 500_000_000 } else { 1_000_000 }, "params_string": "270M",
                "loaded_instances": instances, "max_context_length": 8192, "format": "mlx"})
        })
        .collect();
    Json(json!({ "models": rows }))
}

async fn load(State(f): State<Arc<Fake>>, Json(b): Json<Value>) -> Json<Value> {
    let id = b["model"].as_str().unwrap().to_string();
    f.loads.lock().unwrap().push(id.clone());
    f.loaded.lock().unwrap().push(id.clone());
    Json(json!({"status": "loaded", "instance_id": id}))
}

async fn unload(State(f): State<Arc<Fake>>, Json(b): Json<Value>) -> Json<Value> {
    let id = b["instance_id"].as_str().unwrap();
    tokio::time::sleep(Duration::from_millis(600)).await;
    f.loaded.lock().unwrap().retain(|l| l != id);
    Json(json!({}))
}

fn event(value: Value) -> Result<Bytes, std::io::Error> {
    Ok(Bytes::from(format!("data: {value}\n\n")))
}

async fn chat(State(f): State<Arc<Fake>>, Json(b): Json<Value>) -> Response {
    let model = b["model"].as_str().unwrap().to_string();
    f.chats.lock().unwrap().push((Instant::now(), b));
    let words = |n: usize, open: Open, guard: bool| {
        let (f, model) = (Arc::clone(&f), model.clone());
        let drip = futures::stream::unfold((open, 0), move |(open, at)| {
            let (f, model) = (Arc::clone(&f), model.clone());
            async move {
                if at > n { return None; }
                tokio::time::sleep(Duration::from_millis(20)).await;
                if guard && !f.loaded.lock().unwrap().contains(&model) {
                    return Some((Err(std::io::Error::other("the model was unloaded")), (open, n + 1)));
                }
                // Each try begins with a thought of its own
                if at == 0 && model == "longer" {
                    let thought = format!("try {}", f.requests("longer"));
                    return Some((event(json!({"choices": [{"delta": {"reasoning_content": thought}}]})), (open, 1)));
                }
                let last = if at == n { json!("stop") } else { Value::Null };
                Some((event(json!({"choices": [{"delta": {"content": "word "}, "finish_reason": last}]})), (open, at + 1)))
            }
        });
        Body::from_stream(drip).into_response()
    };
    match model.as_str() {
        // Crashes after about 100 words, and the second time after a few
        "longer" => {
            let n = if f.requests("longer") == 1 { 100 } else { 3 };
            let g = Arc::clone(&f);
            tokio::spawn(async move {
                tokio::time::sleep(Duration::from_millis(20 * n + 30)).await;
                g.loaded.lock().unwrap().retain(|l| l != "longer");
            });
            words(5000, Open(Arc::clone(&f)), true)
        }
        "big" | "small" | "third" => words(40, Open(Arc::clone(&f)), true),
        "held" => {
            let open = Open(Arc::clone(&f));
            let drip = futures::stream::unfold(open, |open| async move {
                tokio::time::sleep(Duration::from_millis(20)).await;
                Some((event(json!({"choices": [{"delta": {"content": "."}}]})), open))
            });
            Body::from_stream(drip).into_response()
        }
        _ => {
            let end = event(json!({"choices": [{"delta": {"content": "ok"}, "finish_reason": "stop"}]}));
            let done = Ok(Bytes::from("data: [DONE]\n\n"));
            Body::from_stream(futures::stream::iter([end, done])).into_response()
        }
    }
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

fn ask(model: &str, origin: &str) -> StartTurnRequest {
    StartTurnRequest {
        model_id: model.into(),
        origin: origin.into(),
        prompt: "Go".into(),
        ..Default::default()
    }
}

impl Rig {
    async fn new() -> Self {
        // These tests must never start or stop the LM Studio on this Mac
        static NO_LMS: Once = Once::new();
        NO_LMS.call_once(|| unsafe { std::env::set_var("GLASSROOM_LMS_PATH", "/nonexistent/lms") });
        let fake = Arc::new(Fake::default());
        *fake.installed.lock().unwrap() = MODELS.map(ToString::to_string).to_vec();
        let app = Router::new()
            .route("/api/v1/models", get(models))
            .route("/api/v1/models/load", post(load))
            .route("/api/v1/models/unload", post(unload))
            .route("/v1/chat/completions", post(chat))
            .with_state(Arc::clone(&fake));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, common::both_addresses(app, addr)).await.unwrap() });
        let dir = std::env::temp_dir().join(format!("glassroom_r7_{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut cfg = AppConfig {
            provider_mode: ProviderMode::Live,
            lm_studio_base_url: format!("http://{addr}"),
            ..Default::default()
        };
        for p in cfg.profiles.values_mut() {
            p.max_concurrent_models = 8;
            p.max_concurrent_streams = 4;
            p.default_context_length = 4096;
        }
        let core = GlassCore::with_paths(cfg, &dir.join("g.db")).await.unwrap();
        Self { core, fake, dir }
    }

    /// Runs one job and returns its status, output and error.
    async fn run(&self, model: &str, origin: &str) -> (String, String, String) {
        let (job, done) = self.core.start_chat_turn(ask(model, origin)).await.unwrap();
        let out = done.await.unwrap();
        // What the window reads back is what the agent got
        let chat = self.core.get_chat_detail(&job.chat.id).await.unwrap().unwrap();
        let answer = chat.messages.last().unwrap();
        let saved: String = answer.blocks.iter().map(|b| b.content.as_str()).collect();
        assert!(saved.starts_with(&out.output_text), "{saved}");
        assert_eq!(chat.chat.status, out.status);
        (out.status, out.output_text, out.error.unwrap_or_default())
    }
}


/// A model makes way for another one, and the user writes to it at that moment.
#[tokio::test(flavor = "multi_thread")]
async fn a_message_to_a_model_that_is_just_making_way() {
    for origin in ["me", "claude"] {
        let r = Rig::new().await;
        let mut cfg = r.core.config.read().await.clone();
        for p in cfg.profiles.values_mut() {
            p.max_concurrent_models = 2;
            p.auto_unload_on_switch = true;
        }
        r.core.update_config(cfg).await.unwrap();
        assert_eq!(r.run("big", "me").await.0, "completed");
        assert_eq!(r.run("small", "me").await.0, "completed");
        let _agent = r.core.start_chat_turn(ask("third", "claude")).await.unwrap();
        tokio::time::sleep(Duration::from_millis(300)).await;
        let (_, mine) = r.core.start_chat_turn(ask("big", origin)).await.unwrap();
        let mine = mine.await.unwrap();
        assert_eq!(mine.status, "completed", "{origin}");
    }
}

/// An agent's job starts over once if the engine crashes. Of two tries that end early the longer text
/// stays, with its own thoughts.
#[tokio::test(flavor = "multi_thread")]
async fn a_few_words_of_the_second_try_do_not_cost_the_first() {
    let r = Rig::new().await;
    let (job, done) = r.core.start_chat_turn(ask("longer", "claude")).await.unwrap();
    let out = done.await.unwrap();
    assert_eq!((out.status.as_str(), r.fake.requests("longer")), ("failed", 2));
    let words = out.output_text.split_whitespace().count();
    assert!(words > 50, "only {words} words are left");
    let chat = r.core.get_chat_detail(&job.chat.id).await.unwrap().unwrap();
    let blocks = &chat.messages.last().unwrap().blocks;
    let of = |kind: &str| blocks.iter().filter(|b| b.block_type == kind).map(|b| b.content.trim()).collect::<Vec<_>>();
    assert_eq!(of("thought"), ["try 1"]);
    assert_eq!(of("text")[0], out.output_text.trim());
}

/// The app is killed while a test runs: the next start removes the chat of the test.
#[tokio::test(flavor = "multi_thread")]
async fn a_crash_during_a_test_leaves_no_chat() {
    let r = Rig::new().await;
    r.core.import_tests("{\"task\":\"test one\"}").await.unwrap();
    r.core.run_tests("held", None, None).await.unwrap();
    while r.fake.requests("held") == 0 {
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    tokio::time::sleep(Duration::from_millis(400)).await;
    let cfg = r.core.config.read().await.clone();
    // What the next start finds after a crash: the files as they are now
    let copy = r.dir.join("after");
    std::fs::create_dir_all(&copy).unwrap();
    for file in ["g.db", "g.db-wal"] {
        let _ = std::fs::copy(r.dir.join(file), copy.join(file));
    }
    let again = GlassCore::with_paths(cfg, &copy.join("g.db")).await.unwrap();
    let left: Vec<_> = again.list_chats().await.unwrap().iter().map(|c| format!("{} ({})", c.title, c.status)).collect();
    r.core.stop_tests().await;
    assert!(left.is_empty(), "{left:?}");
}

/// Everything at once: start, go on, stop, load, unload, other limits, short memory, the test set.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn everything_at_once_leaves_nothing_stuck() {
    {
        let seed = 11u64;
        let r = Rig::new().await;
        r.core.import_tests("{\"task\":\"test one\"}\n{\"task\":\"test two\"}").await.unwrap();
        let mut state = seed;
        let mut any = move |below: usize| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state % below as u64) as usize
        };
        let names = ["small", "third", "echo", "x"];
        let mut turns = Vec::new();
        let (mut refused, mut unloads) = (0, Vec::new());
        for _ in 0..260 {
            let model = names[any(4)];
            match any(16) {
                0 => {
                    let core = Arc::clone(&r.core);
                    unloads.push(tokio::spawn(async move { let _ = core.unload_for_user(model).await; }));
                }
                1 => {
                    let core = Arc::clone(&r.core);
                    unloads.push(tokio::spawn(async move { let _ = core.load_model(model, 0).await; }));
                }
                2 => r.core.runner.set_max_concurrent_streams(1 + any(5)),
                3 => r.core.runner.set_memory([MemoryState::Enough, MemoryState::Tight, MemoryState::Critical][any(3)]),
                4 => drop(r.core.run_tests(model, None, None).await),
                5 => r.core.stop_tests().await,
                6 | 7 if !turns.is_empty() => {
                    let (id, _, _): &(String, String, tokio::sync::oneshot::Receiver<_>) = &turns[any(turns.len())];
                    r.core.cancel_run_by(id, CancelledBy::User).await;
                }
                _ => {
                    let mut req = ask(model, ["claude", "codex", "me"][any(3)]);
                    if any(4) == 0 && !turns.is_empty() {
                        req.chat_id = Some(turns[any(turns.len())].1.clone());
                    }
                    match r.core.start_chat_turn(req).await {
                        Ok((t, done)) => turns.push((t.job_id, t.chat.id, done)),
                        Err(_) => refused += 1,
                    }
                }
            }
            tokio::time::sleep(Duration::from_millis(any(40) as u64)).await;
        }
        r.core.runner.set_memory(MemoryState::Enough);
        r.core.runner.set_max_concurrent_streams(4);
        for u in unloads {
            u.await.unwrap();
        }
        let mut ends = std::collections::BTreeMap::new();
        let mut why = std::collections::BTreeMap::new();
        for (id, _, done) in turns {
            let out = tokio::time::timeout(Duration::from_secs(60), done).await.expect("stuck").unwrap();
            assert_eq!(r.core.get_job_status(&id).await.map_or(out.status.clone(), |j| j.phase), out.status);
            *ends.entry(out.status).or_insert(0) += 1;
            if let Some(e) = out.error {
                *why.entry(e).or_insert(0) += 1;
            }
        }
        r.core.stop_tests().await;
        tokio::time::sleep(Duration::from_millis(1500)).await;
        assert!(why.is_empty(), "{why:?} of {ends:?}, {refused} refused");
        assert!(r.core.get_active_runs().await.is_empty());
        assert_eq!(r.core.runner.agent_slots(), (3, 3), "a slot is lost");
        let chats = r.core.list_chats().await.unwrap();
        assert!(chats.iter().all(|c| ["completed", "failed", "cancelled"].contains(&c.status.as_str()) && !c.title.starts_with("Test:")));
    }
}

/// With the settings of a large Mac, where nothing makes way by itself: an agent frees memory with
/// `unload_local_model` (which calls `unload_model`), and the user writes to that model meanwhile.
#[tokio::test(flavor = "multi_thread")]
async fn a_message_while_the_model_is_being_unloaded() {
    let mut ends = Vec::new();
    for origin in ["me", "claude"] {
        let r = Rig::new().await;
        let mut cfg = r.core.config.read().await.clone();
        for p in cfg.profiles.values_mut() {
            p.auto_unload_on_switch = false;
        }
        r.core.update_config(cfg).await.unwrap();
        assert_eq!(r.run("big", "me").await.0, "completed");
        let core = Arc::clone(&r.core);
        let gone = tokio::spawn(async move { core.unload_model("big").await.map(|_| ()) });
        tokio::time::sleep(Duration::from_millis(200)).await;
        let (_, done) = r.core.start_chat_turn(ask("big", origin)).await.unwrap();
        let out = done.await.unwrap();
        gone.await.unwrap().unwrap();
        ends.push(format!("{origin}: {} {:?}, loaded {} times", out.status, out.error, r.fake.loads.lock().unwrap().len()));
    }
    assert!(ends.iter().all(|e| e.contains("completed")));
}

/// LM Studio is closed, and a download of the same model was once begun.
#[tokio::test(flavor = "multi_thread")]
async fn a_download_without_lm_studio_says_so_at_once() {
    let r = Rig::new().await;
    let mut cfg = r.core.config.read().await.clone();
    cfg.lm_studio_base_url = "http://127.0.0.1:9".into();
    r.core.update_config(cfg).await.unwrap();
    let item: glass_core::shop::ShopModelItem = serde_json::from_value(json!({"id": "a/New", "display_name": "New",
        "author": "a", "source": "huggingface", "family": "other", "quantization": "4bit", "format": "mlx",
        "estimated_size_gb": 1.0, "max_context_length": 4096, "downloads": 0, "likes": 0, "url": "", "summary": ""})).unwrap();
    r.core.db.set_ui_state("download:a/New", &json!({"item": item, "job": "job_1"})).await.unwrap();
    let mut events = r.core.events.subscribe();
    r.core.download_shop_model(item).await.unwrap();
    let why = tokio::time::timeout(Duration::from_secs(15), async {
        loop {
            if let AppEvent::DownloadProgress { error: Some(why), .. } = events.recv().await.unwrap() {
                break why;
            }
        }
    });
    let why = why.await.expect("it still waits for LM Studio");
    assert!(why.contains("not reachable"), "{why}");
}
