//! An engine that loads more context than it was asked for, a limit on answers,
//! and the connector for apps that start a program instead of opening an address.
mod common;

use axum::extract::State;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use glass_core::GlassCore;
use glass_core::config::{AppConfig, ProviderMode};
use glass_core::events::AppEvent;
use glass_core::mcp::connector::Connector;
use glass_core::mcp::spawn_mcp_server;
use glass_core::provider::ModelInfo;
use rmcp::ServiceExt;
use serde_json::{Value, json};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, Once};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, DuplexStream, ReadHalf, WriteHalf};
use tokio::sync::Semaphore;

const HUGE: u32 = 262_144;

#[derive(Default)]
struct Fake {
    /// Loaded models and the context each reports
    loaded: Mutex<Vec<(String, u32)>>,
    chats: Mutex<Vec<Value>>,
    /// Jobs LM Studio runs at once per model, where it says so
    parallel: Mutex<Option<u32>>,
}

/// Never gets a permit, so "held" models never answer
static NEVER: Semaphore = Semaphore::const_new(0);

async fn models(State(f): State<Arc<Fake>>) -> Json<Value> {
    let loaded = f.loaded.lock().unwrap().clone();
    let parallel = *f.parallel.lock().unwrap();
    let rows: Vec<Value> = ["roomy", "roomy-gguf", "exact", "held"]
        .iter()
        .map(|id| {
            let instances: Vec<Value> = loaded
                .iter()
                .filter(|(l, _)| l == id)
                .map(|(l, ctx)| json!({"id": l,
                    "config": {"context_length": ctx, "parallel": parallel}}))
                .collect();
            let format = if id.ends_with("gguf") { "gguf" } else { "mlx" };
            json!({"type": "llm", "key": id, "display_name": id, "architecture": "test",
                "quantization": {"name": "4bit"}, "size_bytes": 1_000_000, "params_string": "270M",
                "loaded_instances": instances, "max_context_length": HUGE, "format": format})
        })
        .collect();
    Json(json!({ "models": rows }))
}

async fn load(State(f): State<Arc<Fake>>, Json(b): Json<Value>) -> Json<Value> {
    let id = b["model"].as_str().unwrap().to_string();
    let asked = b["context_length"].as_u64().unwrap() as u32;
    let real = if id.starts_with("roomy") { HUGE } else { asked };
    f.loaded.lock().unwrap().push((id, real));
    Json(json!({"status": "loaded", "load_config": {"context_length": real}}))
}

async fn unload(State(f): State<Arc<Fake>>, Json(b): Json<Value>) -> Json<Value> {
    let id = b["instance_id"].as_str().unwrap();
    f.loaded.lock().unwrap().retain(|(l, _)| l != id);
    Json(json!({}))
}

async fn chat(State(f): State<Arc<Fake>>, Json(b): Json<Value>) -> Response {
    let held = b["model"] == "held";
    f.chats.lock().unwrap().push(b);
    if held {
        let _ = NEVER.acquire().await;
    }
    let sse = format!(
        "data: {}\n\ndata: [DONE]\n\n",
        json!({"choices": [{"delta": {"content": "ok"}, "finish_reason": "stop"}]}),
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
    async fn new() -> Self {
        // These tests must never start or stop the LM Studio on this Mac
        static NO_LMS: Once = Once::new();
        NO_LMS.call_once(|| unsafe { std::env::set_var("GLASSROOM_LMS_PATH", "/nonexistent/lms") });
        let fake = Arc::new(Fake::default());
        let app = Router::new()
            .route("/api/v1/models", get(models))
            .route("/api/v1/models/load", post(load))
            .route("/api/v1/models/unload", post(unload))
            .route("/v1/chat/completions", post(chat))
            .with_state(Arc::clone(&fake));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, common::both_addresses(app, addr)).await.unwrap() });

        let dir = std::env::temp_dir().join(format!("glassroom_r6_{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut cfg = AppConfig {
            provider_mode: ProviderMode::Live,
            lm_studio_base_url: format!("http://{addr}"),
            ..Default::default()
        };
        for p in cfg.profiles.values_mut() {
            p.default_context_length = 4096;
            p.max_concurrent_models = 4;
            p.metal_budget_gb = 4.0;
        }
        let core = GlassCore::with_paths(cfg, &dir.join("glassroom.db")).await.unwrap();
        Self { core, fake, dir }
    }

    async fn model(&self, id: &str) -> ModelInfo {
        let models = self.core.list_models().await.unwrap();
        models.into_iter().find(|m| m.id == id).unwrap()
    }
}

#[tokio::test]
async fn an_engine_that_loads_more_context_doesnt_get_to_use_it() {
    let rig = Rig::new().await;
    let mut events = rig.core.events.subscribe();
    for _ in 0..2 {
        let ctx = rig.core.ensure_model_ready_for_inference("roomy").await.unwrap();
        assert_eq!(ctx, 4096);
        let m = rig.model("roomy").await;
        assert_eq!((m.active_context_length, m.reported_context_length), (4096, HUGE));
        // MLX only takes memory as the context fills
        assert_eq!(m.loaded_kv_gb(), m.kv_cache_gb(4096));
        rig.core.unload_model("roomy").await.unwrap();
    }
    let mut told = 0;
    while let Ok(event) = events.try_recv() {
        if let AppEvent::Notice { message, .. } = event {
            assert!(message.contains("262144 instead of 4096"), "{message}");
            told += 1;
        }
    }
    assert_eq!(told, 1, "said once per model");

    // llama.cpp has already taken the memory for all of it
    rig.core.ensure_model_ready_for_inference("roomy-gguf").await.unwrap();
    let m = rig.model("roomy-gguf").await;
    assert_eq!(m.active_context_length, 4096);
    assert_eq!(m.loaded_kv_gb(), m.kv_cache_gb(HUGE));
}

#[tokio::test]
async fn a_model_loaded_elsewhere_keeps_its_context_only_if_it_fits() {
    let rig = Rig::new().await;
    rig.fake.loaded.lock().unwrap().push(("exact".into(), 16_384));
    let m = rig.model("exact").await;
    assert_eq!((m.active_context_length, m.reported_context_length), (16_384, 0));

    let needed = m.size_gb + m.kv_cache_gb(HUGE);
    let mut cfg = rig.core.config.read().await.clone();
    for p in cfg.profiles.values_mut() {
        p.metal_budget_gb = (needed - 0.2).max(1.0);
    }
    assert!(needed > 1.2, "the test model is too small to exceed a budget: {needed}");
    rig.core.update_config(cfg).await.unwrap();
    *rig.fake.loaded.lock().unwrap() = vec![("exact".into(), HUGE)];
    let m = rig.model("exact").await;
    assert_eq!((m.active_context_length, m.reported_context_length), (4096, HUGE));
}

/// MLX gives every job a context of its own, llama.cpp shares one.
#[tokio::test]
async fn memory_counts_every_job_that_can_run_at_once() {
    let rig = Rig::new().await;
    let allow = async |jobs: usize| {
        let mut cfg = rig.core.config.read().await.clone();
        for p in cfg.profiles.values_mut() {
            p.max_concurrent_streams = jobs;
        }
        rig.core.update_config(cfg).await.unwrap();
    };
    let one_context = |m: &ModelInfo| m.kv_bytes_per_token as f64 * HUGE as f64 / 1024f64.powi(3);
    let grows_by = |more: &ModelInfo, less: &ModelInfo, contexts: f64| {
        let grown = more.kv_cache_gb(HUGE) - less.kv_cache_gb(HUGE);
        assert!((grown - contexts * one_context(less)).abs() < 0.11, "{grown}");
    };

    allow(1).await;
    let (one, shared) = (rig.model("exact").await, rig.model("roomy-gguf").await);
    assert!(one_context(&one) > 1.0, "too small to tell apart");
    allow(3).await;
    let three = rig.model("exact").await;
    assert_eq!(three.parallel_jobs, 3);
    grows_by(&three, &one, 2.0);
    assert_eq!(rig.model("roomy-gguf").await.kv_cache_gb(HUGE), shared.kv_cache_gb(HUGE));

    // LM Studio runs four at once, however many GLASSROOM allows, unless its settings say otherwise
    allow(12).await;
    assert_eq!(rig.model("exact").await.parallel_jobs, 4);
    rig.fake.loaded.lock().unwrap().push(("exact".into(), 4096));
    for (says, counted) in [(2, 2), (8, 8), (16, 12)] {
        *rig.fake.parallel.lock().unwrap() = Some(says);
        assert_eq!(rig.model("exact").await.parallel_jobs, counted);
    }
}

/// What fits for one chat may not fit for several, and the refusal says so.
#[tokio::test]
async fn a_load_is_refused_if_its_parallel_jobs_dont_fit() {
    let rig = Rig::new().await;
    let set = async |jobs: usize, budget: f64| {
        let mut cfg = rig.core.config.read().await.clone();
        for p in cfg.profiles.values_mut() {
            p.max_concurrent_streams = jobs;
            p.default_context_length = 16_384;
            p.metal_budget_gb = budget;
        }
        rig.core.update_config(cfg).await.unwrap();
    };
    let mut events = rig.core.events.subscribe();
    set(1, 2.0).await;
    let one = rig.model("exact").await.kv_cache_gb(16_384);
    set(4, 2.0).await;
    let four = rig.model("exact").await.kv_cache_gb(16_384);
    assert!(one < 2.0 && four > 2.0, "{one} {four}");
    let refused = rig.core.ensure_model_ready_for_inference("exact").await.unwrap_err();
    let refused = refused.to_string();
    assert!(refused.contains("for itself and 4 chats at once"), "{refused}");
    assert!(refused.contains("Chats running at once"), "{refused}");
    assert!(rig.fake.loaded.lock().unwrap().is_empty());

    set(1, 2.0).await;
    rig.core.ensure_model_ready_for_inference("exact").await.unwrap();
    // The app's own numbers follow a changed setting
    let mut listed = Vec::new();
    while let Ok(event) = events.try_recv() {
        if let AppEvent::ModelsUpdated(models) = event {
            listed.push(models.iter().find(|m| m.id == "exact").unwrap().parallel_jobs);
        }
    }
    assert_eq!(listed[..3], [1, 4, 1]);
}

#[tokio::test]
async fn answers_get_the_room_the_prompt_leaves() {
    let rig = Rig::new().await;
    let endpoint = rig.core.start_mcp(0).await.unwrap();
    let port = port_of(&endpoint);
    let mut app = App::start(move || port, "claude-ai").await;
    for (task, most) in [("Say ok".to_string(), 4096), ("word ".repeat(2000), 2048)] {
        let (facts, _) = app
            .call("delegate_local_task", json!({"task": task, "model": "roomy"}), None)
            .await;
        assert_eq!(facts["status"], "completed", "{facts}");
        let sent = rig.fake.chats.lock().unwrap().last().unwrap().clone();
        let limit = sent["max_tokens"].as_u64().unwrap();
        assert!(limit >= 1000 && limit < most, "{limit} of {most}");
    }
}

fn port_of(endpoint: &str) -> u16 {
    let host = endpoint.split('/').nth(2).unwrap();
    host.rsplit(':').next().unwrap().parse().unwrap()
}

async fn free_port() -> u16 {
    let probe = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    probe.local_addr().unwrap().port()
}

/// An app that talks to the connector over its standard input and output.
struct App {
    to: WriteHalf<DuplexStream>,
    from: tokio::io::Lines<BufReader<ReadHalf<DuplexStream>>>,
    next_id: u64,
    progress: Vec<Value>,
}

impl App {
    async fn start(port: impl Fn() -> u16 + Send + Sync + 'static, name: &str) -> Self {
        let (ours, theirs) = tokio::io::duplex(1 << 20);
        tokio::spawn(async move {
            let service = Connector::new(port).serve(theirs).await.unwrap();
            let _ = service.waiting().await;
        });
        let (read, to) = tokio::io::split(ours);
        let from = BufReader::new(read).lines();
        let mut app = Self { to, from, next_id: 1, progress: Vec::new() };
        let hello = json!({"protocolVersion": "2025-06-18", "capabilities": {},
            "clientInfo": {"name": name, "version": "1"}});
        let answer = app.ask("initialize", hello).await;
        assert_eq!(answer["result"]["serverInfo"]["name"], "glassroom", "{answer}");
        assert!(answer["result"]["instructions"].as_str().unwrap().len() > 500);
        app.send(json!({"jsonrpc": "2.0", "method": "notifications/initialized"})).await;
        app
    }

    async fn send(&mut self, message: Value) {
        self.to.write_all(format!("{message}\n").as_bytes()).await.unwrap();
    }

    async fn send_request(&mut self, method: &str, params: Value) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        self.send(json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params})).await;
        id
    }

    async fn answer_to(&mut self, id: u64) -> Value {
        let reading = async {
            loop {
                let line = self.from.next_line().await.unwrap().expect("the connector ended");
                let message: Value = serde_json::from_str(&line).unwrap();
                if message["id"] == id {
                    return message;
                }
                if message["method"] == "notifications/progress" {
                    self.progress.push(message["params"].clone());
                }
            }
        };
        tokio::time::timeout(Duration::from_secs(20), reading).await.expect("no answer")
    }

    async fn ask(&mut self, method: &str, params: Value) -> Value {
        let id = self.send_request(method, params).await;
        self.answer_to(id).await
    }

    /// The facts a tool returns, and whether it counts as an error.
    async fn call(&mut self, tool: &str, args: Value, token: Option<&str>) -> (Value, bool) {
        let mut params = json!({"name": tool, "arguments": args});
        if let Some(token) = token {
            params["_meta"] = json!({"progressToken": token});
        }
        let answer = self.ask("tools/call", params).await;
        let result = &answer["result"];
        let text = result["content"][0]["text"].as_str().unwrap_or_else(|| panic!("{answer}"));
        (serde_json::from_str(text).unwrap(), result["isError"] == true)
    }
}

#[tokio::test]
async fn the_connector_works_whichever_app_is_opened_first() {
    let port = free_port().await;
    let mut app = App::start(move || port, "claude-ai").await;
    let listed = app.ask("tools/list", json!({})).await;
    let tools = listed["result"]["tools"].as_array().unwrap();
    assert_eq!(tools.len(), 7, "all tools, though GLASSROOM is closed");
    assert!(tools.iter().all(|t| t["inputSchema"].is_object()));
    let (facts, failed) = app.call("list_local_models", json!({}), None).await;
    assert!(failed && facts["status"] == "not_open", "{facts}");
    assert!(facts["error"].as_str().unwrap().contains("nothing was sent"));

    // GLASSROOM opens, closes and opens again; the calling app never notices
    let rig = Rig::new().await;
    for _ in 0..2 {
        let open = spawn_mcp_server(Arc::clone(&rig.core), port).await.unwrap();
        let (facts, failed) = app.call("list_local_models", json!({}), None).await;
        assert!(!failed && facts["models"].as_array().unwrap().len() == 4, "{facts}");
        let (job, _) = app
            .call("delegate_local_task", json!({"task": "Say ok", "model": "exact"}), None)
            .await;
        assert_eq!(job["status"], "completed", "{job}");
        let chat = rig.core.db.get_chat(job["chat_id"].as_str().unwrap()).await.unwrap().unwrap();
        assert_eq!((chat.origin.as_str(), chat.sender_label.as_deref()), ("claude", Some("Claude")));
        open.shutdown();
        drop(open);
        tokio::time::sleep(Duration::from_millis(200)).await;
        let (facts, failed) = app.call("list_local_models", json!({}), None).await;
        assert!(failed && facts["status"] == "not_open", "{facts}");
    }
}

#[tokio::test]
async fn progress_and_cancelling_pass_through_the_connector() {
    let rig = Rig::new().await;
    let port = port_of(&rig.core.start_mcp(0).await.unwrap());
    let mut app = App::start(move || port, "claude-code").await;
    let args = json!({"task": "Never ends", "model": "held"});
    let (job, _) = app.call("start_local_job", args.clone(), None).await;
    let ask = json!({"job_id": job["job_id"], "wait_seconds": 1});
    let (state, _) = app.call("get_local_job_status", ask.clone(), Some("mine")).await;
    assert_eq!(state["status"], "running", "{state}");
    assert!(!app.progress.is_empty());
    assert!(app.progress.iter().all(|p| p["progressToken"] == "mine"), "{:?}", app.progress);

    // Without a token there must be no progress the app didn't ask for
    app.progress.clear();
    app.call("get_local_job_status", ask, None).await;
    assert!(app.progress.is_empty(), "{:?}", app.progress);
    app.call("cancel_local_job", json!({"job_id": job["job_id"]}), None).await;

    let before = rig.fake.chats.lock().unwrap().len();
    let id = app
        .send_request("tools/call", json!({"name": "delegate_local_task", "arguments": args}))
        .await;
    let running = async {
        while rig.fake.chats.lock().unwrap().len() == before {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    };
    tokio::time::timeout(Duration::from_secs(10), running).await.unwrap();
    app.send(json!({"jsonrpc": "2.0", "method": "notifications/cancelled",
        "params": {"requestId": id, "reason": "changed my mind"}}))
        .await;
    let stopped = async {
        while !rig.core.get_active_runs().await.is_empty() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    };
    tokio::time::timeout(Duration::from_secs(10), stopped).await.expect("still running");
}

#[tokio::test]
async fn a_call_that_breaks_off_is_never_reported_as_unsent() {
    // Greets like GLASSROOM, then hangs up on the tool call
    let calls = Arc::new(Mutex::new(0));
    let seen = Arc::clone(&calls);
    let app = Router::new().route(
        "/mcp",
        post(move |Json(b): Json<Value>| async move {
            match b["method"].as_str() {
                Some("initialize") => Json(json!({"jsonrpc": "2.0", "id": b["id"], "result": {
                    "protocolVersion": "2025-06-18", "capabilities": {"tools": {}},
                    "serverInfo": {"name": "glassroom", "version": "1"}}}))
                .into_response(),
                Some("tools/call") => {
                    *seen.lock().unwrap() += 1;
                    axum::http::StatusCode::INTERNAL_SERVER_ERROR.into_response()
                }
                Some(m) if m.starts_with("notifications/") => {
                    axum::http::StatusCode::ACCEPTED.into_response()
                }
                _ => axum::http::StatusCode::BAD_REQUEST.into_response(),
            }
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

    let mut app = App::start(move || port, "claude-ai").await;
    let (facts, failed) = app.call("delegate_local_task", json!({"task": "x"}), None).await;
    assert!(failed && facts["status"] == "unknown", "{facts}");
    assert!(facts["error"].as_str().unwrap().contains("get_active_runs"));
    assert_eq!(*calls.lock().unwrap(), 1, "sent once, not again");
}
