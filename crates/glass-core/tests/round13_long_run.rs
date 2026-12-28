//! Many jobs with every kind of failure at random. Afterwards nothing may be stuck, lost or left
//! running. `GLASSROOM_TEST_JOBS` and `GLASSROOM_TEST_SEED` change the run.

use axum::body::{Body, Bytes};
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use futures::StreamExt;
use glass_core::GlassCore;
use glass_core::config::{AppConfig, ProviderMode};
use glass_core::events::AppEvent;
use glass_core::runner::StartTurnRequest;
use serde_json::{Value, json};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Default)]
struct Fake {
    loaded: Mutex<Vec<String>>,
    /// Answers being written now
    open: Arc<AtomicUsize>,
}

/// Counts an answer as long as LM Studio works on it
struct Open(Arc<AtomicUsize>);

impl Open {
    fn new(count: &Arc<AtomicUsize>) -> Self {
        count.fetch_add(1, Ordering::SeqCst);
        Self(Arc::clone(count))
    }
}

impl Drop for Open {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

async fn models(State(f): State<Arc<Fake>>) -> Json<Value> {
    let loaded = f.loaded.lock().unwrap().clone();
    let rows: Vec<Value> = ["one", "two"]
        .iter()
        .map(|id| {
            let copies: Vec<Value> = loaded
                .iter()
                .filter(|l| l == id)
                .map(|l| json!({"id": l, "config": {"context_length": 4096}}))
                .collect();
            json!({"type": "llm", "key": id, "display_name": id, "architecture": "test", "size_bytes": 1_000_000,
                "params_string": "270M", "format": "mlx", "max_context_length": 8192, "loaded_instances": copies})
        })
        .collect();
    Json(json!({ "models": rows }))
}

async fn load(State(f): State<Arc<Fake>>, Json(b): Json<Value>) -> Json<Value> {
    let id = b["model"].as_str().unwrap().to_string();
    tokio::time::sleep(Duration::from_millis(5)).await;
    let mut loaded = f.loaded.lock().unwrap();
    if !loaded.contains(&id) {
        loaded.push(id.clone());
    }
    Json(json!({"status": "loaded", "instance_id": id}))
}

async fn unload(State(f): State<Arc<Fake>>, Json(b): Json<Value>) -> Json<Value> {
    f.loaded.lock().unwrap().retain(|l| b["instance_id"] != **l);
    Json(json!({}))
}

/// The text of a job ends with what is to happen to it.
async fn new_address(State(f): State<Arc<Fake>>, Json(b): Json<Value>) -> Response {
    let delta = |text: &str| json!({"type": "message.delta", "content": text});
    let end = |tokens: &Value| {
        json!({"type": "chat.end", "result": {"output": [], "stats": {"input_tokens": 9, "total_output_tokens": tokens}}})
    };
    answer(&f, b["input"].as_str().unwrap(), &b["model"], &b["max_output_tokens"], &delta, &end)
}

async fn old_address(State(f): State<Arc<Fake>>, Json(b): Json<Value>) -> Response {
    let text = b["messages"].as_array().unwrap().last().unwrap()["content"].as_str().unwrap().to_string();
    let delta = |text: &str| json!({"choices": [{"delta": {"content": text}}]});
    let end = |tokens: &Value| {
        let why = if *tokens == b["max_tokens"] { "length" } else { "stop" };
        json!({"choices": [{"delta": {}, "finish_reason": why}], "usage": {"prompt_tokens": 9, "completion_tokens": tokens}})
    };
    answer(&f, &text, &b["model"], &b["max_tokens"], &delta, &end)
}

fn answer(
    f: &Fake,
    text: &str,
    model: &Value,
    most: &Value,
    delta: &dyn Fn(&str) -> Value,
    end: &dyn Fn(&Value) -> Value,
) -> Response {
    let events = match text.rsplit(' ').next().unwrap() {
        "refused" => return (StatusCode::INTERNAL_SERVER_ERROR, "no").into_response(),
        "garbage" => return ([("content-type", "text/event-stream")], "data: {oops\n\n\u{fffd}").into_response(),
        "empty" => vec![end(&json!(0))],
        "breaks" => vec![delta("Half")],
        "crash" => {
            f.loaded.lock().unwrap().retain(|l| *model != **l);
            vec![delta("Half")]
        }
        "error" => vec![delta("Some"), json!({"type": "error", "error": {"message": "engine trouble"}})],
        "long" => (0..150).map(|n| delta(&format!("word{n} "))).chain([end(&json!(150))]).collect(),
        "cut" => vec![delta("The first half of"), end(most)],
        "hangs" => vec![delta("Wait"), Value::Null],
        _ => vec![delta("fine"), end(&json!(3))],
    };
    let open = Open::new(&f.open);
    let stream = futures::stream::iter(events).then(move |event| {
        let _counted = &open;
        async move {
            tokio::time::sleep(Duration::from_millis(1)).await;
            if event.is_null() {
                std::future::pending::<()>().await;
            }
            Ok::<_, std::io::Error>(Bytes::from(format!("data: {event}\n\n")))
        }
    });
    ([("content-type", "text/event-stream")], Body::from_stream(stream)).into_response()
}

async fn rig(fake: &Arc<Fake>) -> (Arc<GlassCore>, PathBuf) {
    let app = Router::new()
        .route("/api/v1/models", get(models))
        .route("/api/v1/models/load", post(load))
        .route("/api/v1/models/unload", post(unload))
        .route("/api/v1/chat", post(new_address))
        .route("/v1/chat/completions", post(old_address))
        .with_state(Arc::clone(fake));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let dir = std::env::temp_dir().join(format!("glassroom_r13_{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut cfg = AppConfig {
        provider_mode: ProviderMode::Live,
        lm_studio_base_url: url,
        mcp_port: 0,
        ..Default::default()
    };
    let p = cfg.profiles.get_mut("dev_m1_8gb").unwrap();
    (p.max_concurrent_models, p.max_concurrent_streams, p.default_context_length) = (2, 4, 4096);
    p.auto_unload_on_switch = false;
    (GlassCore::with_paths(cfg, &dir.join("g.db")).await.unwrap(), dir)
}

fn job(origin: &str, model: &str, text: String) -> StartTurnRequest {
    StartTurnRequest { origin: origin.into(), model_id: model.into(), prompt: text, ..Default::default() }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn nothing_is_stuck_after_many_jobs_and_random_failures() {
    let number = |name: &str, usual: u64| std::env::var(name).ok().and_then(|v| v.parse().ok()).unwrap_or(usual);
    let (jobs, seed) = (number("GLASSROOM_TEST_JOBS", 80), number("GLASSROOM_TEST_SEED", 7));
    let fake = Arc::new(Fake::default());
    let (core, dir) = rig(&fake).await;

    let mut state = seed;
    let mut any = move |below: usize| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state % below as u64) as usize
    };
    let fates = [
        "fine", "fine", "fine", "long", "cut", "breaks", "empty", "error", "refused", "garbage", "crash", "hangs",
    ];
    let (mut started, mut full) = (Vec::new(), 0);
    while started.len() < jobs as usize {
        let fate = fates[any(fates.len())];
        let origin = ["claude", "codex", "me", "cursor"][any(4)];
        let mut req = job(origin, ["one", "two"][any(2)], format!("Job {} {fate}", started.len()));
        if any(6) == 0 && !started.is_empty() {
            let (chat, ..): &(String, _, _, _) = &started[any(started.len())];
            req.chat_id = Some(chat.clone());
        }
        match core.start_chat_turn(req).await {
            Ok((turn, done)) => {
                if fate == "hangs" || any(6) == 0 {
                    let (core, id, wait) = (Arc::clone(&core), turn.job_id.clone(), any(60) as u64);
                    // One that still waits in line hasn't started to hang yet
                    tokio::spawn(async move {
                        tokio::time::sleep(Duration::from_millis(wait)).await;
                        while core.get_job_status(&id).await.is_some_and(|j| !j.ended()) {
                            core.cancel_run(&id).await;
                            tokio::time::sleep(Duration::from_millis(50)).await;
                        }
                    });
                }
                started.push((turn.chat.id, turn.job_id, fate, done));
            }
            // The user may only have so many chats at once, and a chat takes one message at a time
            Err(_) => {
                full += 1;
                assert!(full < jobs * 100, "no job gets in any more");
                tokio::time::sleep(Duration::from_millis(15)).await;
            }
        }
        if any(40) == 0 {
            let _ = core.unload_model("one").await;
        }
    }

    for (_, id, fate, done) in started {
        let ended = tokio::time::timeout(Duration::from_secs(40), done).await;
        let ended = ended.unwrap_or_else(|_| panic!("a job never ended: {fate}")).unwrap();
        match fate {
            "fine" | "long" | "cut" => assert_ne!(ended.status, "failed", "{fate}: {:?}", ended.error),
            "hangs" => assert_eq!(ended.status, "cancelled"),
            _ => assert_ne!(ended.status, "completed", "{fate}"),
        }
        // The app only remembers the last ones
        if let Some(listed) = core.get_job_status(&id).await {
            assert_eq!(listed.phase, ended.status, "{fate}: the list of jobs says something else");
            assert_eq!(listed.truncated, fate == "cut" && ended.status == "completed", "{fate}");
        }
    }
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(core.runner.active_runs().await.is_empty());
    assert_eq!(fake.open.load(Ordering::SeqCst), 0, "LM Studio still works on an answer nobody waits for");
    let (_, done) = core.start_chat_turn(job("claude", "one", "One more".into())).await.unwrap();
    assert_eq!(done.await.unwrap().status, "completed");
    core.shutdown().await;
    let _ = std::fs::remove_dir_all(&dir);
}

/// Behind other windows the app looks at the memory every 25 s. Not once a job runs.
#[tokio::test(flavor = "multi_thread")]
async fn a_job_that_starts_behind_other_windows_is_watched() {
    let fake = Arc::new(Fake::default());
    let (core, dir) = rig(&fake).await;
    let mut events = core.events.subscribe();
    core.set_window_in_front(false);
    core.set_window_on_screen(false);
    core.startup().await;
    let mut look = async || while !matches!(events.recv().await.unwrap(), AppEvent::MemoryUpdated(_)) {};
    // Starting up looks a few times. Then it is quiet
    while tokio::time::timeout(Duration::from_secs(2), look()).await.is_ok() {}
    let began = Instant::now();
    let (turn, _done) = core.start_chat_turn(job("claude", "one", "This hangs".into())).await.unwrap();
    look().await;
    // Loading the model shows new figures as well, so wait for the watch itself
    while began.elapsed() < Duration::from_millis(1500) {
        look().await;
    }
    assert!(began.elapsed() < Duration::from_secs(8), "{:?}", began.elapsed());
    core.cancel_run(&turn.job_id).await;
    core.shutdown().await;
    let _ = std::fs::remove_dir_all(&dir);
}
