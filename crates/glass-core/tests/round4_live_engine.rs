//! Round 4 audit: runs, memory and the agent bridge against a fake LM Studio.
mod common;

use axum::body::Body;
use axum::extract::State;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use glass_core::GlassCore;
use glass_core::config::{AppConfig, HardwareProfile, ProviderMode};
use glass_core::provider::lmstudio::LmStudioProvider;
use glass_core::provider::{ChatMessageInput, ChatStreamRequest, InferenceProvider, StreamBlock};
use glass_core::runner::{CancelledBy, StartTurnRequest};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, Once};
use std::time::{Duration, Instant};

const MB: u64 = 1_000_000;
const PROFILE: &str = "dev_m1_8gb";

#[derive(Default)]
struct Fake {
    sizes: BTreeMap<String, u64>,
    loaded: Mutex<Vec<String>>,
    load_ms: u64,
    unload_ms: u64,
    unloads: Mutex<Vec<String>>,
    /// (now, highest seen)
    loading: Mutex<(usize, usize)>,
    /// Chat requests whose connection is still open
    open_chats: Arc<AtomicUsize>,
    last_messages: Mutex<Vec<Value>>,
}

struct Open(Arc<AtomicUsize>);
impl Open {
    fn new(f: &Fake) -> Self {
        f.open_chats.fetch_add(1, Ordering::SeqCst);
        Self(Arc::clone(&f.open_chats))
    }
}
impl Drop for Open {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

async fn models(State(f): State<Arc<Fake>>) -> Json<Value> {
    let loaded = f.loaded.lock().unwrap().clone();
    let rows: Vec<Value> = f
        .sizes
        .iter()
        .map(|(id, size)| {
            let instances: Vec<Value> = loaded
                .iter()
                .filter(|l| *l == id)
                .map(|l| json!({"id": l, "config": {}}))
                .collect();
            // Names starting with "always" can't switch reasoning off, like gpt-oss
            let caps = if id.starts_with("always") {
                json!({"reasoning": {"allowed_options": ["low", "high"], "default": "low"}})
            } else {
                json!({})
            };
            json!({
                "type": "llm", "key": id, "display_name": id, "architecture": "test",
                "quantization": {"name": "4bit"}, "size_bytes": size, "params_string": "270M",
                "loaded_instances": instances, "max_context_length": 4096, "format": "mlx",
                "capabilities": caps
            })
        })
        .collect();
    Json(json!({ "models": rows }))
}

async fn load(State(f): State<Arc<Fake>>, Json(b): Json<Value>) -> Json<Value> {
    let id = b["model"].as_str().unwrap().to_string();
    let g = Arc::clone(&f);
    // Like the real server, a load goes on even if the client hangs up
    let work = tokio::spawn(async move {
        {
            let mut n = g.loading.lock().unwrap();
            n.0 += 1;
            n.1 = n.1.max(n.0);
        }
        tokio::time::sleep(Duration::from_millis(g.load_ms)).await;
        g.loading.lock().unwrap().0 -= 1;
        g.loaded.lock().unwrap().push(id);
    });
    let _ = work.await;
    Json(json!({"status": "loaded"}))
}

async fn unload(State(f): State<Arc<Fake>>, Json(b): Json<Value>) -> Json<Value> {
    let id = b["instance_id"].as_str().unwrap().to_string();
    tokio::time::sleep(Duration::from_millis(f.unload_ms)).await;
    f.loaded.lock().unwrap().retain(|l| *l != id);
    f.unloads.lock().unwrap().push(id);
    Json(json!({}))
}

fn event(content: &str) -> String {
    format!(
        "data: {}\n\n",
        json!({"choices": [{"delta": {"content": content}}]})
    )
}

fn sse(parts: &[&str]) -> Response {
    let mut s: String = parts.iter().map(|p| event(p)).collect();
    s.push_str(&format!(
        "data: {}\n\ndata: [DONE]\n\n",
        json!({"choices": [{"delta": {}, "finish_reason": "stop"}]})
    ));
    ([("content-type", "text/event-stream")], s).into_response()
}

fn drip(open: Open, text: &'static str, every: Duration) -> Response {
    let stream = futures::stream::unfold(open, move |open| async move {
        tokio::time::sleep(every).await;
        Some((Ok::<_, std::io::Error>(event(text).into_bytes()), open))
    });
    Response::builder()
        .header("content-type", "text/event-stream")
        .body(Body::from_stream(stream))
        .unwrap()
}

/// The model name picks the behaviour.
async fn chat(State(f): State<Arc<Fake>>, Json(b): Json<Value>) -> Response {
    *f.last_messages.lock().unwrap() = b["messages"].as_array().cloned().unwrap_or_default();
    match b["model"].as_str().unwrap() {
        "hang-headers" => {
            let _open = Open::new(&f);
            std::future::pending().await
        }
        "hang-prefill" => drip(Open::new(&f), "x", Duration::from_secs(3600)),
        "slow-chat" => drip(Open::new(&f), "word ", Duration::from_millis(50)),
        "mentions-tag" => sse(&[
            "The parser looks for the ",
            "`<think>`",
            " tag. ",
            "Two bugs.",
        ]),
        "always-direct" => sse(&["The capital ", "is Paris."]),
        "empty" => ([("content-type", "text/event-stream")], "data: [DONE]\n\n").into_response(),
        _ => sse(&["ok"]),
    }
}

struct Rig {
    core: Arc<GlassCore>,
    fake: Arc<Fake>,
    cfg: AppConfig,
    dir: PathBuf,
}

impl Drop for Rig {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

async fn rig(
    sizes: &[(&str, u64)],
    (load_ms, unload_ms): (u64, u64),
    tweak: impl FnOnce(&mut HardwareProfile),
) -> Rig {
    // These tests must never start or stop the LM Studio on this Mac
    static NO_LMS: Once = Once::new();
    NO_LMS.call_once(|| unsafe { std::env::set_var("GLASSROOM_LMS_PATH", "/nonexistent/lms") });

    let fake = Arc::new(Fake {
        sizes: sizes.iter().map(|(a, b)| (a.to_string(), *b)).collect(),
        load_ms,
        unload_ms,
        ..Default::default()
    });
    let app = Router::new()
        .route("/api/v1/models", get(models))
        .route("/api/v1/models/load", post(load))
        .route("/api/v1/models/unload", post(unload))
        .route("/v1/chat/completions", post(chat))
        .with_state(Arc::clone(&fake));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, common::both_addresses(app, addr)).await.unwrap() });

    let dir = std::env::temp_dir().join(format!("glassroom_r4_{}", uuid::Uuid::new_v4()));
    let mut cfg = AppConfig {
        provider_mode: ProviderMode::Live,
        lm_studio_base_url: format!("http://{addr}"),
        ..Default::default()
    };
    let p = cfg.profiles.get_mut(PROFILE).unwrap();
    p.max_concurrent_models = 3;
    p.max_concurrent_streams = 4;
    p.default_context_length = 2048;
    p.auto_unload_on_switch = false;
    p.voice_stt_model = "no-such-speech-model.bin".into();
    tweak(p);
    let core = GlassCore::with_paths(cfg.clone(), &dir.join("g.db"))
        .await
        .unwrap();
    Rig {
        core,
        fake,
        cfg,
        dir,
    }
}

fn ask(model: &str, prompt: &str) -> StartTurnRequest {
    StartTurnRequest {
        chat_id: None,
        title: None,
        origin: "claude".into(),
        sender_label: None,
        model_id: model.into(),
        prompt: prompt.into(),
        context: None,
        folder_id: None,
        tools_enabled: false,
        simulate_error: false,
        ..Default::default()
    }
}

async fn eventually(what: &str, mut check: impl FnMut() -> bool) {
    let until = Instant::now() + Duration::from_secs(4);
    while !check() {
        assert!(Instant::now() < until, "still not true after 4 s: {what}");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// A2: Stop has to close the connection, or LM Studio keeps working on the prompt.
#[tokio::test(flavor = "multi_thread")]
async fn stop_before_the_first_token_closes_the_request() {
    for model in ["hang-headers", "hang-prefill"] {
        let r = rig(&[(model, MB)], (5, 0), |_| {}).await;
        let (started, done) = r.core.start_chat_turn(ask(model, "q")).await.unwrap();
        let open = Arc::clone(&r.fake.open_chats);
        eventually("request open", || open.load(Ordering::SeqCst) == 1).await;
        assert!(r.core.cancel_run(&started.job_id).await);
        assert_eq!(done.await.unwrap().status, "cancelled");
        eventually("request closed", || open.load(Ordering::SeqCst) == 0).await;
    }
}

/// A2: the wait for response headers counts towards the first-token limit.
#[tokio::test(flavor = "multi_thread")]
async fn first_token_limit_covers_every_silent_wait() {
    let r = rig(&[("hang-headers", MB)], (5, 0), |_| {}).await;
    for model in ["hang-headers", "hang-prefill"] {
        let limit = Duration::from_millis(300);
        let p = LmStudioProvider::with_timeouts(r.cfg.lm_studio_base_url.clone(), limit, limit);
        let req = ChatStreamRequest {
            chat_id: "c".into(),
            model_id: model.into(),
            messages: vec![ChatMessageInput {
                role: "user".into(),
                content: "q".into(),
            }],
            previous_response_id: None,
            tools_enabled: false,
            origin: "me".into(),
            simulate_error: false,
            ..Default::default()
        };
        let reply = async {
            match p.stream_chat(req).await {
                Err(err) => err.to_string(),
                Ok(mut rx) => loop {
                    match rx.recv().await {
                        Some(StreamBlock::Error(err)) => break err,
                        Some(StreamBlock::PromptEval { .. }) => {}
                        other => panic!("{model}: expected an error, got {other:?}"),
                    }
                },
            }
        };
        let err = tokio::time::timeout(Duration::from_secs(3), reply).await;
        assert!(!err.expect("never gave up").is_empty());
    }
}

/// A1, A9: answers must not vanish into the reasoning, and no answer is not a success.
#[tokio::test(flavor = "multi_thread")]
async fn answers_are_not_lost() {
    let sizes = [("mentions-tag", MB), ("always-direct", MB), ("empty", MB)];
    let r = rig(&sizes, (5, 0), |_| {}).await;
    for (model, answer) in [
        (
            "mentions-tag",
            "The parser looks for the `<think>` tag. Two bugs.",
        ),
        ("always-direct", "The capital is Paris."),
    ] {
        let (started, done) = r.core.start_chat_turn(ask(model, "q")).await.unwrap();
        let out = done.await.unwrap();
        assert_eq!(
            (out.status.as_str(), out.output_text.as_str()),
            ("completed", answer)
        );
        // The saved chat has to agree with what was returned
        let chat = r
            .core
            .get_chat_detail(&started.chat.id)
            .await
            .unwrap()
            .unwrap();
        let blocks = &chat.messages.last().unwrap().blocks;
        assert!(
            blocks.iter().all(|b| b.block_type != "thought"),
            "{blocks:?}"
        );
        assert!(
            blocks
                .iter()
                .any(|b| b.block_type == "text" && b.content == answer)
        );
    }
    let (_, done) = r.core.start_chat_turn(ask("empty", "q")).await.unwrap();
    let out = done.await.unwrap();
    assert_eq!(out.status, "failed");
    assert!(out.error.is_some());
}

/// A7: a model that can't fit is refused without touching what is loaded.
#[tokio::test(flavor = "multi_thread")]
async fn a_model_that_cannot_fit_unloads_nothing() {
    let sizes = [("mine", MB), ("other-app", MB), ("huge", 900_000 * MB)];
    let r = rig(&sizes, (5, 0), |p| p.auto_unload_on_switch = true).await;
    r.fake.loaded.lock().unwrap().push("other-app".into());
    let (_, done) = r.core.start_chat_turn(ask("mine", "q")).await.unwrap();
    assert_eq!(done.await.unwrap().status, "completed");
    let (_, done) = r.core.start_chat_turn(ask("huge", "q")).await.unwrap();
    let out = done.await.unwrap();
    assert_eq!(out.status, "failed");
    assert!(out.error.unwrap().contains("huge needs about"));
    assert!(r.fake.unloads.lock().unwrap().is_empty());
}

/// A7: switching frees as little as it needs, GLASSROOM's own models first, never a busy one.
#[tokio::test(flavor = "multi_thread")]
async fn switching_models_unloads_only_what_it_needs() {
    let sizes = [("other-app", 2 * MB), ("mine", MB), ("next", MB)];
    let r = rig(&sizes, (5, 0), |p| {
        p.auto_unload_on_switch = true;
        p.max_concurrent_models = 2;
    })
    .await;
    r.fake.loaded.lock().unwrap().push("other-app".into());
    for model in ["mine", "next"] {
        let (_, done) = r.core.start_chat_turn(ask(model, "q")).await.unwrap();
        assert_eq!(done.await.unwrap().status, "completed");
    }
    assert_eq!(*r.fake.unloads.lock().unwrap(), ["mine"]);

    // "slow-chat" gets its first message while "idle" is still being unloaded for "next"
    let sizes = [("idle", 400 * MB), ("slow-chat", 100 * MB), ("next", MB)];
    let r = rig(&sizes, (5, 400), |p| {
        p.auto_unload_on_switch = true;
        p.max_concurrent_models = 1;
    })
    .await;
    *r.fake.loaded.lock().unwrap() = vec!["idle".into(), "slow-chat".into()];
    let (_, _next) = r.core.start_chat_turn(ask("next", "q")).await.unwrap();
    tokio::time::sleep(Duration::from_millis(150)).await;
    let (_, _slow) = r.core.start_chat_turn(ask("slow-chat", "q")).await.unwrap();
    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert!(!r.fake.unloads.lock().unwrap().contains(&"slow-chat".into()));
    assert!(!r.core.get_active_runs().await.is_empty());
    r.core.shutdown().await;
}

/// A4: a caller that gives up mid-load must not let a second load start beside the first.
#[tokio::test(flavor = "multi_thread")]
async fn an_abandoned_load_still_holds_its_place() {
    let r = rig(&[("alpha", MB), ("beta", MB)], (600, 0), |_| {}).await;
    let abandoned = r.core.ensure_model_ready_for_inference("alpha");
    let gave_up = tokio::time::timeout(Duration::from_millis(200), abandoned).await;
    assert!(gave_up.is_err());
    r.core
        .ensure_model_ready_for_inference("beta")
        .await
        .unwrap();
    assert_eq!(r.fake.loading.lock().unwrap().1, 1);
    // Both were loaded for GLASSROOM, so quitting frees both
    r.core.shutdown().await;
    assert!(r.fake.loaded.lock().unwrap().is_empty());
}

/// A4: quitting in the middle of a load must not leave the model in memory.
#[tokio::test(flavor = "multi_thread")]
async fn quitting_mid_load_leaves_nothing_loaded() {
    let r = rig(&[("alpha", MB)], (1000, 0), |_| {}).await;
    let _turn = r.core.start_chat_turn(ask("alpha", "q")).await.unwrap();
    tokio::time::sleep(Duration::from_millis(300)).await;
    let began = Instant::now();
    r.core.shutdown().await;
    assert!(began.elapsed() < Duration::from_secs(5));
    tokio::time::sleep(Duration::from_millis(900)).await;
    assert!(r.fake.loaded.lock().unwrap().is_empty());
}

/// A13: once a job says it is done, its slot and its chat have to be free.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_follow_up_right_after_done_is_never_refused() {
    let r = rig(&[("fast", MB)], (1, 0), |p| p.max_concurrent_streams = 1).await;
    let (first, done) = r.core.start_chat_turn(ask("fast", "q")).await.unwrap();
    done.await.unwrap();
    for i in 0..60 {
        let mut next = ask("fast", "q");
        next.chat_id = Some(first.chat.id.clone());
        let (job, done) = r.core.start_chat_turn(next).await.expect("refused");
        if i % 2 == 0 {
            done.await.unwrap();
        } else {
            while !r.core.get_job_status(&job.job_id).await.unwrap().ended() {
                tokio::task::yield_now().await;
            }
        }
    }
}

/// A12, B11: a long chat keeps working by dropping its oldest turns; a message that can't fit is refused.
#[tokio::test(flavor = "multi_thread")]
async fn long_chats_are_trimmed_and_oversized_messages_refused() {
    let r = rig(&[("fast", MB)], (1, 0), |_| {}).await;
    let long = |n: usize| format!("turn {n} {}", "some words here ".repeat(130));
    let (first, done) = r.core.start_chat_turn(ask("fast", &long(0))).await.unwrap();
    done.await.unwrap();
    let mut last = first.job_id.clone();
    for n in 1..6 {
        let mut next = ask("fast", &long(n));
        next.chat_id = Some(first.chat.id.clone());
        let (job, done) = r.core.start_chat_turn(next).await.unwrap();
        assert_eq!(done.await.unwrap().status, "completed");
        last = job.job_id;
    }
    assert!(r.core.get_job_status(&last).await.unwrap().history_trimmed > 0);
    let sent = r.fake.last_messages.lock().unwrap().clone();
    let newest = sent.last().unwrap()["content"].as_str().unwrap();
    assert!(newest.starts_with("turn 5"));
    assert!(
        sent.iter()
            .all(|m| !m["content"].as_str().unwrap().contains("turn 0 "))
    );

    let refused = r
        .core
        .start_chat_turn(ask("fast", &"word ".repeat(9000)))
        .await;
    let err = match refused {
        Err(err) => err.to_string(),
        Ok((_, done)) => done.await.unwrap().error.expect("must not be sent"),
    };
    assert!(err.contains("tokens"), "{err}");
}

struct Mcp {
    http: reqwest::Client,
    url: String,
    session: String,
}

impl Mcp {
    async fn connect(core: &Arc<GlassCore>) -> Self {
        let url = core.start_mcp(0).await.unwrap();
        let mut me = Self {
            http: reqwest::Client::new(),
            url,
            session: String::new(),
        };
        let hello = me
            .send(
                json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
                "protocolVersion": "2025-06-18", "capabilities": {},
                "clientInfo": {"name": "claude-code", "version": "1"}}}),
            )
            .await;
        me.session = hello.headers()["mcp-session-id"].to_str().unwrap().into();
        let _ = hello.text().await;
        me.send(json!({"jsonrpc": "2.0", "method": "notifications/initialized"}))
            .await;
        me
    }

    async fn send(&self, body: Value) -> reqwest::Response {
        let mut req = self
            .http
            .post(&self.url)
            .header("Accept", "application/json, text/event-stream");
        if !self.session.is_empty() {
            req = req.header("mcp-session-id", &self.session);
        }
        req.json(&body).send().await.unwrap()
    }

    /// The tool's text, and whether it was an error
    async fn raw(&self, id: u64, tool: &str, args: Value) -> (String, bool) {
        let body = json!({"jsonrpc": "2.0", "id": id, "method": "tools/call",
            "params": {"name": tool, "arguments": args}});
        let text = self.send(body).await.text().await.unwrap();
        let line = text
            .lines()
            .filter_map(|l| l.strip_prefix("data:").map(str::trim))
            .find(|d| d.starts_with('{'))
            .unwrap_or(text.trim());
        let reply: Value = serde_json::from_str(line).expect(&text);
        let result = &reply["result"];
        (
            result["content"][0]["text"]
                .as_str()
                .unwrap_or_default()
                .into(),
            result["isError"] == true,
        )
    }

    async fn call(&self, tool: &str, args: Value) -> Value {
        let (text, is_error) = self.raw(2, tool, args).await;
        assert!(!is_error, "{tool}: {text}");
        serde_json::from_str(&text).expect(&text)
    }

    /// Like `call`, with the output, which follows the facts as text of its own
    async fn finished(&self, tool: &str, args: Value) -> Value {
        let body = json!({"jsonrpc": "2.0", "id": 4, "method": "tools/call",
            "params": {"name": tool, "arguments": args}});
        let text = self.send(body).await.text().await.unwrap();
        let line = text
            .lines()
            .filter_map(|l| l.strip_prefix("data:").map(str::trim))
            .find(|d| d.starts_with('{'))
            .unwrap_or(text.trim());
        let reply: Value = serde_json::from_str(line).expect(&text);
        let content = &reply["result"]["content"];
        let mut facts: Value = serde_json::from_str(content[0]["text"].as_str().unwrap()).unwrap();
        facts["output"] = content[1]["text"].clone();
        facts
    }
}

/// Claude Code cuts the middle out of a long error, so what a stopped job wrote is no error.
#[tokio::test(flavor = "multi_thread")]
async fn what_a_stopped_job_wrote_comes_whole() {
    let r = rig(&[("slow-chat", MB), ("hang-headers", MB)], (300, 0), |_| {}).await;
    let mcp = Mcp::connect(&r.core).await;
    let stop = async |after: Duration| {
        tokio::time::sleep(after).await;
        for job in r.core.get_active_runs().await {
            r.core.cancel_run_by(&job.job_id, CancelledBy::User).await;
        }
    };
    for (model, is_nothing) in [("slow-chat", false), ("hang-headers", true)] {
        let args = json!({"task": "t", "model": model, "caller": "claude"});
        let (got, ()) = tokio::join!(mcp.raw(2, "delegate_local_task", args), stop(Duration::from_secs(2)));
        let facts: Value = serde_json::from_str(&got.0).expect(&got.0);
        assert_eq!((&facts["status"], got.1), (&json!("cancelled"), is_nothing), "{facts}");
    }
}

/// B3, B6, B7: one answer shape, waiting instead of polling, and results that outlive the app.
#[tokio::test(flavor = "multi_thread")]
async fn agents_get_the_same_answer_everywhere_and_after_a_restart() {
    let r = rig(&[("fast", MB), ("slow-chat", MB)], (300, 0), |p| {
        p.max_concurrent_streams = 1
    })
    .await;
    let mcp = Mcp::connect(&r.core).await;
    let job = mcp
        .call("start_local_job", json!({"task": "t", "model": "fast"}))
        .await;
    assert_eq!(job["status"], "running");
    let waited = mcp
        .finished(
            "get_local_job_status",
            json!({"job_id": job["job_id"], "wait_seconds": 20}),
        )
        .await;
    assert_eq!(
        (&waited["status"], &waited["output"]),
        (&json!("completed"), &json!("ok"))
    );
    assert!(waited.get("error").is_none());
    let direct = mcp
        .finished("delegate_local_task", json!({"task": "t", "model": "fast"}))
        .await;
    let keys = |v: &Value| v.as_object().unwrap().keys().cloned().collect::<Vec<_>>();
    assert_eq!(keys(&waited), keys(&direct));

    // The only slot is taken: the next job waits in line, and says so
    let slow = mcp
        .call(
            "start_local_job",
            json!({"task": "t", "model": "slow-chat"}),
        )
        .await;
    let next = mcp
        .call("start_local_job", json!({"task": "t", "model": "fast"}))
        .await;
    assert_eq!(
        (&next["status"], &next["queue_position"]),
        (&json!("queued"), &json!(1))
    );
    let runs = mcp.call("get_active_runs", json!({})).await;
    assert_eq!(
        (&runs["max_parallel"], &runs["free_slots"]),
        (&json!(1), &json!(0))
    );
    mcp.call("cancel_local_job", json!({"job_id": slow["job_id"]}))
        .await;
    let slow = mcp
        .call(
            "get_local_job_status",
            json!({"job_id": slow["job_id"], "wait_seconds": 5}),
        )
        .await;
    assert_eq!(slow["status"], "cancelled");

    r.core.shutdown().await;
    let again = GlassCore::with_paths(r.cfg.clone(), &r.dir.join("g.db"))
        .await
        .unwrap();
    let mcp = Mcp::connect(&again).await;
    for by in [
        json!({"job_id": waited["job_id"]}),
        json!({"chat_id": waited["chat_id"]}),
    ] {
        let stored = mcp.finished("get_local_job_status", by).await;
        assert_eq!(
            (&stored["status"], &stored["output"]),
            (&json!("completed"), &json!("ok"))
        );
    }
}

/// B4: nobody is waiting once the client cancels its call, so the run has to stop.
#[tokio::test(flavor = "multi_thread")]
async fn cancelling_the_call_stops_the_run() {
    let r = rig(&[("slow-chat", MB)], (1, 0), |_| {}).await;
    let mcp = Mcp::connect(&r.core).await;
    let open = Arc::clone(&r.fake.open_chats);
    let args = json!({"task": "t", "model": "slow-chat"});
    let cancel = async {
        eventually("run started", || open.load(Ordering::SeqCst) == 1).await;
        mcp.send(
            json!({"jsonrpc": "2.0", "method": "notifications/cancelled",
            "params": {"requestId": 9, "reason": "user stopped"}}),
        )
        .await;
        eventually("run stopped", || open.load(Ordering::SeqCst) == 0).await;
    };
    tokio::select! {
        _ = cancel => {}
        _ = async {
            let body = json!({"jsonrpc": "2.0", "id": 9, "method": "tools/call",
                "params": {"name": "delegate_local_task", "arguments": args}});
            let _ = mcp.send(body).await.text().await;
            std::future::pending::<()>().await
        } => {}
    }
}

/// B10: an agent must not mistake the mock engine's text for a model's answer.
#[tokio::test(flavor = "multi_thread")]
async fn mock_replies_are_marked() {
    let dir = std::env::temp_dir().join(format!("glassroom_r4_{}", uuid::Uuid::new_v4()));
    let core = GlassCore::with_paths(AppConfig::default(), &dir.join("g.db"))
        .await
        .unwrap();
    let mcp = Mcp::connect(&core).await;
    let out = mcp
        .call("delegate_local_task", json!({"task": "How many rows?"}))
        .await;
    assert_eq!(out["simulated"], true);
    assert!(out["note"].as_str().unwrap().contains("mock mode"));
    let _ = std::fs::remove_dir_all(&dir);
}

/// B9: Stop ends a spoken question for good, and a missing speech model is reported up front.
#[tokio::test(flavor = "multi_thread")]
async fn stopping_a_voice_question_stays_stopped() {
    let r = rig(&[("hang-prefill", MB)], (1, 0), |_| {}).await;
    let err = r.core.voice.start_listening(&r.core).await.unwrap_err();
    assert!(err.to_string().contains("Settings > Voice"), "{err}");

    let core = Arc::clone(&r.core);
    let question = tokio::spawn(async move {
        let text = "Explain write-ahead logging in two sentences".to_string();
        core.voice.handle_directive(Arc::clone(&core), text).await
    });
    let open = Arc::clone(&r.fake.open_chats);
    eventually("question sent", || open.load(Ordering::SeqCst) == 1).await;
    let busy = r
        .core
        .voice
        .handle_directive(Arc::clone(&r.core), "Explain it again".into())
        .await;
    assert!(busy.is_err(), "a second question must wait");
    r.core.voice.stop_speaking(&r.core).await;
    assert_eq!(question.await.unwrap().unwrap_err().to_string(), "Stopped");
    eventually("request closed", || open.load(Ordering::SeqCst) == 0).await;
    let snap = r.core.voice.snapshot(&r.core).await;
    assert_eq!(serde_json::to_value(snap).unwrap()["status"], "standby");
}
