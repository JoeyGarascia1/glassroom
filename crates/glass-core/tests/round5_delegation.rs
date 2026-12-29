//! What makes delegating pay off, against a fake LM Studio.
mod common;

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use glass_core::GlassCore;
use glass_core::config::{AppConfig, ProviderMode};
use glass_core::provider::Reasoning;
use glass_core::roles::{ModelRole, RoleModel};
use glass_core::runner::{CancelledBy, StartTurnRequest};
use glass_core::runner::admission::MemoryState;
use serde_json::{Value, json};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, Once};
use std::time::Duration;
use tokio::sync::Semaphore;

const TASKS: &str = "io.modelcontextprotocol/tasks";
const MODELS: [&str; 11] = [
    "echo", "held", "held-too", "cut", "long", "thinker", "picky", "small", "swollen", "quoter",
    "qwen4",
];

/// Right, right but shortened and wrapped, changed, invented, and from the task itself
const QUOTES: &str = "It timed out:
> **error: request 17 timed out after 60s**
> retrying … on worker-3
> error: request 18 timed out after 30s
> the disk was full on Sunday
> say which line failed";

struct Fake {
    loaded: Mutex<Vec<String>>,
    /// Every chat request, as sent
    chats: Mutex<Vec<Value>>,
    /// "held" models answer once per permit
    release: Semaphore,
    /// Every load, as (model, context)
    loads: Mutex<Vec<(String, u64)>>,
}

impl Fake {
    fn context_of(&self, id: &str) -> Option<u64> {
        let loads = self.loads.lock().unwrap();
        loads.iter().rev().find(|(model, _)| model == id).map(|(_, context)| *context)
    }
}

async fn models(State(f): State<Arc<Fake>>) -> Json<Value> {
    let loaded = f.loaded.lock().unwrap().clone();
    let rows: Vec<Value> = MODELS
        .iter()
        .map(|id| {
            let instances: Vec<Value> = loaded
                .iter()
                .filter(|l| l == id)
                .map(|l| json!({"id": l, "config": {"context_length": f.context_of(l)}}))
                .collect();
            let reasoning = match *id {
                "thinker" => json!({"allowed_options": ["off", "on"], "default": "on"}),
                "picky" => json!({"allowed_options": ["low", "medium", "high"], "default": "medium"}),
                "qwen4" => json!({"allowed_options": ["off", "low", "high", "xhigh"], "default": "high"}),
                _ => Value::Null,
            };
            json!({"type": "llm", "key": id, "display_name": id, "architecture": "test",
                "quantization": {"name": "4bit"}, "size_bytes": 1_000_000, "params_string": "270M",
                "loaded_instances": instances, "max_context_length": 8192, "format": "mlx",
                "capabilities": {"reasoning": reasoning}})
        })
        .collect();
    Json(json!({ "models": rows }))
}

async fn load(State(f): State<Arc<Fake>>, Json(b): Json<Value>) -> Json<Value> {
    let id = b["model"].as_str().unwrap().to_string();
    assert_eq!(b["echo_load_config"], true);
    // "small" never gets the context it was asked for
    let context = if id == "small" { 1024 } else { b["context_length"].as_u64().unwrap() };
    f.loads.lock().unwrap().push((id.clone(), context));
    f.loaded.lock().unwrap().push(id);
    Json(json!({"status": "loaded", "load_config": {"context_length": context}}))
}

async fn unload(State(f): State<Arc<Fake>>, Json(b): Json<Value>) -> Json<Value> {
    let id = b["instance_id"].as_str().unwrap().to_string();
    f.loaded.lock().unwrap().retain(|l| *l != id);
    Json(json!({}))
}

async fn chat(State(f): State<Arc<Fake>>, Json(b): Json<Value>) -> Response {
    let model = b["model"].as_str().unwrap().to_string();
    let effort = b["reasoning_effort"].clone();
    f.chats.lock().unwrap().push(b);
    if model == "picky" && !effort.is_null() {
        return (StatusCode::BAD_REQUEST, "unsupported reasoning_effort").into_response();
    }
    if model.starts_with("held") {
        f.release.acquire().await.unwrap().forget();
    }
    let long: String = (0..7000).map(|n| format!("{n:09}\n")).collect();
    let (thought, text, finish) = match model.as_str() {
        "cut" => ("", "The first half of", "length"),
        "long" => ("", long.as_str(), "stop"),
        "quoter" => ("", QUOTES, "stop"),
        "thinker" => ("Hmm.", "ok", "stop"),
        _ => ("", "ok", "stop"),
    };
    // "swollen" counts far more tokens than GLASSROOM estimated
    let read = if model == "swollen" { 5000 } else { 10 };
    let sse = format!(
        "data: {}\n\ndata: {}\n\ndata: {}\n\ndata: [DONE]\n\n",
        json!({"choices": [{"delta": {"reasoning_content": thought}}]}),
        json!({"choices": [{"delta": {"content": text}}]}),
        json!({"choices": [{"delta": {}, "finish_reason": finish}],
            "usage": {"prompt_tokens": read, "completion_tokens": 3}}),
    );
    ([("content-type", "text/event-stream")], sse).into_response()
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

impl Rig {
    async fn new(streams: usize) -> Self {
        // These tests must never start or stop the LM Studio on this Mac
        static NO_LMS: Once = Once::new();
        NO_LMS.call_once(|| unsafe { std::env::set_var("GLASSROOM_LMS_PATH", "/nonexistent/lms") });
        let fake = Arc::new(Fake {
            loaded: Mutex::default(),
            chats: Mutex::default(),
            release: Semaphore::new(0),
            loads: Mutex::default(),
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

        let dir = std::env::temp_dir().join(format!("glassroom_r5_{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(dir.join("shared")).unwrap();
        let mut cfg = AppConfig {
            provider_mode: ProviderMode::Live,
            lm_studio_base_url: format!("http://{addr}"),
            ..Default::default()
        };
        let p = cfg.profiles.get_mut("dev_m1_8gb").unwrap();
        p.max_concurrent_models = 8;
        p.max_concurrent_streams = streams;
        p.default_context_length = 4096;
        p.auto_unload_on_switch = false;
        let core = GlassCore::with_paths(cfg.clone(), &dir.join("g.db"))
            .await
            .unwrap();
        Self { core, fake, cfg, dir }
    }

    async fn restarted(&self) -> Arc<GlassCore> {
        self.core.shutdown().await;
        GlassCore::with_paths(self.cfg.clone(), &self.dir.join("g.db"))
            .await
            .unwrap()
    }

    fn last_chat(&self) -> Value {
        self.fake.chats.lock().unwrap().last().unwrap().clone()
    }

    /// A message the user types into `chat`
    async fn user_says(&self, chat: &Value, prompt: &str, model: &str) -> String {
        let req = StartTurnRequest {
            chat_id: chat.as_str().map(Into::into),
            origin: "me".into(),
            model_id: model.into(),
            prompt: prompt.into(),
            ..Default::default()
        };
        let (_, done) = self.core.start_chat_turn(req).await.unwrap();
        done.await.unwrap().status
    }
}

/// An MCP client. `caps` are the capabilities it declares; `modern` clients use the 2026-07-28
/// protocol, which has no session and repeats who they are with every request.
struct Mcp {
    http: reqwest::Client,
    url: String,
    session: Option<String>,
    name: &'static str,
    caps: Value,
}

fn messages(raw: &str) -> Vec<Value> {
    let found: Vec<Value> = raw
        .lines()
        .filter_map(|l| l.strip_prefix("data:").map(str::trim))
        .filter(|d| d.starts_with('{'))
        .map(|d| serde_json::from_str(d).unwrap())
        .collect();
    if found.is_empty() {
        vec![serde_json::from_str(raw.trim()).expect(raw)]
    } else {
        found
    }
}

impl Mcp {
    async fn connect(core: &Arc<GlassCore>, name: &'static str, caps: Value, modern: bool) -> Self {
        let mut me = Self {
            http: reqwest::Client::new(),
            url: core.start_mcp(0).await.unwrap(),
            session: None,
            name,
            caps,
        };
        if !modern {
            let hello = me
                .post(json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
                    "protocolVersion": "2025-06-18", "capabilities": me.caps,
                    "clientInfo": {"name": name, "version": "1"}}}))
                .await;
            me.session = Some(hello.headers()["mcp-session-id"].to_str().unwrap().into());
            let _ = hello.text().await;
            me.post(json!({"jsonrpc": "2.0", "method": "notifications/initialized"}))
                .await;
        }
        me
    }

    async fn plain(core: &Arc<GlassCore>) -> Self {
        Self::connect(core, "claude-code", json!({}), false).await
    }

    async fn post(&self, mut body: Value) -> reqwest::Response {
        let mut req = self
            .http
            .post(&self.url)
            .header("Accept", "application/json, text/event-stream");
        if let Some(session) = &self.session {
            req = req.header("mcp-session-id", session);
        } else if body["method"] != "initialize" {
            let method = body["method"].as_str().unwrap().to_string();
            let named = body["params"]["name"]
                .as_str()
                .or(body["params"]["taskId"].as_str())
                .unwrap_or_default()
                .to_string();
            req = req
                .header("MCP-Protocol-Version", "2026-07-28")
                .header("Mcp-Method", method);
            if !named.is_empty() {
                req = req.header("Mcp-Name", named);
            }
            body["params"]["_meta"] = json!({
                "io.modelcontextprotocol/protocolVersion": "2026-07-28",
                "io.modelcontextprotocol/clientInfo": {"name": self.name, "version": "1"},
                "io.modelcontextprotocol/clientCapabilities": self.caps,
            });
        }
        req.json(&body).send().await.unwrap()
    }

    /// Everything the server sent for one request; the answer comes last
    async fn rpc(&self, method: &str, params: Value) -> Vec<Value> {
        let body = json!({"jsonrpc": "2.0", "id": 2, "method": method, "params": params});
        messages(&self.post(body).await.text().await.unwrap())
    }

    async fn result(&self, method: &str, params: Value) -> Value {
        let reply = self.rpc(method, params).await.pop().unwrap();
        assert!(reply["error"].is_null(), "{method}: {reply}");
        reply["result"].clone()
    }

    /// The facts about the job, its output and whether the call failed
    async fn call(&self, tool: &str, args: Value) -> (Value, String, bool) {
        let result = self
            .result("tools/call", json!({"name": tool, "arguments": args}))
            .await;
        unpack(&result)
    }

    async fn ok(&self, tool: &str, args: Value) -> Value {
        let (facts, _, is_error) = self.call(tool, args).await;
        assert!(!is_error, "{tool}: {facts}");
        facts
    }

    async fn error(&self, tool: &str, args: Value) -> String {
        let (facts, _, is_error) = self.call(tool, args).await;
        assert!(is_error, "{tool}: {facts}");
        facts["error"].as_str().unwrap().to_string()
    }
}

fn unpack(result: &Value) -> (Value, String, bool) {
    let content = &result["content"];
    (
        serde_json::from_str(content[0]["text"].as_str().expect(&result.to_string())).unwrap(),
        content[1]["text"].as_str().unwrap_or_default().to_string(),
        result["isError"] == true,
    )
}

async fn eventually(what: &str, mut check: impl AsyncFnMut() -> bool) {
    for _ in 0..200 {
        if check().await {
            return;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("still not true after 4 s: {what}");
}

/// Item 1: files reach the model without passing through the agent, and only from shared folders.
#[tokio::test(flavor = "multi_thread")]
async fn files_go_to_the_model_and_never_back() {
    let r = Rig::new(3).await;
    let mcp = Mcp::plain(&r.core).await;
    let shared = std::fs::canonicalize(r.dir.join("shared")).unwrap();
    let log = shared.join("build.log");
    std::fs::write(&log, "line one\nerror: TOPSECRET42\nline three\n").unwrap();
    let args = |files: Value| json!({"task": "Which line failed?", "model": "echo", "files": files});

    // Nothing is shared until the user says so, and a refusal leaves no chat behind
    let err = mcp.error("delegate_local_task", args(json!([{"path": log}]))).await;
    assert!(err.contains("none are shared yet") && err.contains("Only the user"), "{err}");
    assert!(r.core.list_chats().await.unwrap().is_empty());

    let mut cfg = r.core.config.read().await.clone();
    let folder = r.core.check_shared_folder(shared.display().to_string()).await;
    cfg.agent_folders = vec![folder.unwrap(), "not/absolute".into()];
    let cfg = r.core.update_config(cfg).await.unwrap();
    assert_eq!(cfg.agent_folders, [shared.display().to_string()]);
    let listed = mcp.ok("list_local_models", json!({})).await;
    assert_eq!(listed["shared_folders"], json!([shared]));

    let (facts, output, _) = mcp
        .call("delegate_local_task", args(json!([{"path": log, "end_line": 2}])))
        .await;
    assert_eq!(output, "ok");
    assert!(!facts.to_string().contains("TOPSECRET42"), "{facts}");
    let sent = r.last_chat()["messages"].clone();
    assert_eq!(sent.as_array().unwrap().len(), 1, "no system message: {sent}");
    let sent = sent[0]["content"].as_str().unwrap().to_string();
    let at = |s: &str| sent.find(s).unwrap_or_else(|| panic!("no {s} in {sent}"));
    assert!(sent.starts_with("You are doing one task"));
    assert!(at("lines=\"1-2\"") < at("TOPSECRET42") && at("TOPSECRET42") < at("Which line failed?"));
    assert!(!sent.contains("line three"));

    // The user sees which file was read; a follow-up still has it
    let chat = r.core.get_chat_detail(facts["chat_id"].as_str().unwrap()).await;
    let blocks = &chat.unwrap().unwrap().messages[0].blocks;
    assert_eq!(blocks[0].content, "Which line failed?");
    let about: Value = serde_json::from_str(&blocks[1].metadata_json).unwrap();
    assert_eq!(about["file"]["path"], json!(log));
    mcp.ok(
        "delegate_local_task",
        json!({"task": "And why?", "model": "echo", "chat_id": facts["chat_id"]}),
    )
    .await;
    assert!(r.last_chat().to_string().contains("TOPSECRET42"));

    // Too much: say what takes the room
    std::fs::write(shared.join("big.txt"), "some words here ".repeat(2000)).unwrap();
    let files = json!([log, shared.join("big.txt")]);
    let err = mcp.error("start_local_job", args(files)).await;
    assert!(err.contains("big.txt: 7") && err.contains("room for 3072"), "{err}");

    // A long log is counted as what it is, and comes back as parts that fit
    let line = |n: u32| format!("2026-12-22T14:05:09.{n:06}Z request {n} took {n} ms\n");
    std::fs::write(shared.join("long.log"), (0..300).map(line).collect::<String>()).unwrap();
    let whole = json!([shared.join("long.log")]);
    let err = mcp.error("start_local_job", args(whole)).await;
    let (_, ranges) = err.split_once("each of these ranges fits: ").unwrap_or_else(|| panic!("{err}"));
    let (ranges, _) = ranges.split_once('.').unwrap();
    assert!(ranges.starts_with("1-") && ranges.ends_with("-300"), "{err}");
    for range in ranges.split(", ") {
        let (from, to) = range.split_once('-').unwrap();
        let (from, to): (u32, u32) = (from.parse().unwrap(), to.parse().unwrap());
        let part = json!([{"path": shared.join("long.log"), "start_line": from, "end_line": to}]);
        mcp.ok("start_local_job", args(part)).await;
    }
}

/// A log as programs write it, and an agent that misspells a parameter: neither may end in an answer
/// about something else.
#[tokio::test(flavor = "multi_thread")]
async fn a_job_reads_what_the_agent_meant() {
    let r = Rig::new(3).await;
    let mcp = Mcp::plain(&r.core).await;
    let shared = std::fs::canonicalize(r.dir.join("shared")).unwrap();
    let mut cfg = r.core.config.read().await.clone();
    cfg.agent_folders = vec![shared.display().to_string()];
    r.core.update_config(cfg).await.unwrap();
    let log = shared.join("run.log");
    std::fs::write(&log, b"\x1b[1;31merror:\x1b[0m disk full\nna\xefve line\n").unwrap();

    let refused = async |tool: &str, args: Value| {
        let reply = mcp.rpc("tools/call", json!({"name": tool, "arguments": args})).await;
        reply.last().unwrap().to_string()
    };
    let with = |files: Value| json!({"task": "What failed?", "model": "echo", "files": files});
    let said = refused("delegate_local_task", with(json!([{"path": log, "lines": "1-1"}]))).await;
    assert!(said.contains("`lines`") && said.contains("`start_line`"), "{said}");
    let args = json!({"task": "What failed?", "model": "echo", "file": [log]});
    let said = refused("start_local_job", args).await;
    assert!(said.contains("`file`") && said.contains("`files`"), "{said}");
    let said = refused("get_local_job_status", json!({"job": "x"})).await;
    assert!(said.contains("`job`") && said.contains("`job_id`"), "{said}");
    assert!(r.fake.chats.lock().unwrap().is_empty(), "no model was asked");
    assert!(r.core.list_chats().await.unwrap().is_empty(), "and no chat is left behind");

    let job = mcp.ok("delegate_local_task", with(json!([log]))).await;
    let sent = r.last_chat()["messages"][0]["content"].as_str().unwrap().to_string();
    assert!(sent.contains("error: disk full\nna\u{fffd}ve line"), "{sent:?}");
    assert!(job["note"].as_str().unwrap().contains("run.log"), "{job}");
}

/// The IDs of finished jobs are gone with the session that started them.
#[tokio::test(flavor = "multi_thread")]
async fn a_new_session_finds_finished_jobs() {
    let r = Rig::new(3).await;
    let mcp = Mcp::plain(&r.core).await;
    let mut jobs = Vec::new();
    for n in 1..=6 {
        let args = json!({"task": format!("Task {n}"), "model": "echo"});
        jobs.push(mcp.ok("delegate_local_task", args).await);
    }
    let cut = mcp.ok("delegate_local_task", json!({"task": "Task 7", "model": "cut"})).await;
    jobs.push(cut);
    r.core.db.create_chat("mine", "Private", "me", None, None, "echo", "completed").await.unwrap();
    let running = mcp.ok("start_local_job", json!({"task": "Task 8", "model": "held"})).await;

    let next = Mcp::plain(&r.core).await;
    let seen = next.ok("get_active_runs", json!({})).await;
    let listed = seen["finished"].as_array().unwrap().clone();
    let ids: Vec<&Value> = listed.iter().map(|j| &j["job_id"]).collect();
    let latest: Vec<&Value> = jobs.iter().rev().take(5).map(|j| &j["job_id"]).collect();
    assert_eq!(ids, latest, "{seen}");
    assert_eq!(listed[1]["title"], "Task 6");
    assert_eq!(listed[1]["status"], jobs[5]["status"]);
    assert!(!seen.to_string().contains("Private"), "{seen}");
    assert_eq!(seen["runs"][0]["job_id"], running["job_id"]);
    let again = next.ok("get_local_job_status", json!({"job_id": ids[1]})).await;
    assert_eq!(again["status"], jobs[5]["status"]);
    r.fake.release.add_permits(1);
    let done = json!({"job_id": running["job_id"], "wait_seconds": 5});
    next.ok("get_local_job_status", done).await;

    let core = r.restarted().await;
    let seen = Mcp::plain(&core).await.ok("get_active_runs", json!({})).await;
    assert_eq!(seen["finished"][0]["job_id"], running["job_id"], "{seen}");
    assert_eq!(seen["finished"][4]["job_id"], jobs[3]["job_id"], "{seen}");
}

/// The engine knows how long the prompt was, and a follow-up may have lost its file.
#[tokio::test(flavor = "multi_thread")]
async fn an_answer_on_half_the_material_says_so() {
    let r = Rig::new(3).await;
    let mcp = Mcp::plain(&r.core).await;
    let job = mcp.ok("delegate_local_task", json!({"task": "t", "model": "swollen"})).await;
    assert!(job["note"].as_str().unwrap().contains("longer than the model's context"), "{job}");

    let shared = std::fs::canonicalize(r.dir.join("shared")).unwrap();
    let file = shared.join("notes.txt");
    std::fs::write(&file, "some words here ".repeat(600)).unwrap();
    let mut cfg = r.core.config.read().await.clone();
    cfg.agent_folders = vec![shared.display().to_string()];
    r.core.update_config(cfg).await.unwrap();
    let first = mcp
        .ok("delegate_local_task", json!({"task": "Sum up", "model": "echo", "files": [file]}))
        .await;
    assert!(first.get("note").is_none(), "{first}");
    let task = "and more words ".repeat(400);
    let next = json!({"task": task, "model": "echo", "chat_id": first["chat_id"]});
    let next = mcp.ok("delegate_local_task", next).await;
    let note = next["note"].as_str().unwrap();
    assert!(note.contains("left out") && note.contains("notes.txt. If the task needs it"), "{note}");

    let again = r.restarted().await;
    let by = json!({"job_id": job["job_id"]});
    let stored = Mcp::plain(&again).await.ok("get_local_job_status", by).await;
    assert!(stored["note"].as_str().unwrap().contains("longer than the model's context"));
}

/// Item 2: an answer that stopped at the context limit never looks finished, also after a restart.
#[tokio::test(flavor = "multi_thread")]
async fn a_cut_off_answer_says_so() {
    let r = Rig::new(3).await;
    let mcp = Mcp::plain(&r.core).await;
    let args = json!({"task": "t", "model": "cut"});
    let (facts, output, _) = mcp.call("delegate_local_task", args).await;
    assert_eq!((&facts["truncated"], output.as_str()), (&json!(true), "The first half of"));
    assert!(facts["note"].as_str().unwrap().contains("Cut off"));
    let whole = mcp.ok("delegate_local_task", json!({"task": "t", "model": "echo"})).await;
    assert!(whole.get("truncated").is_none() && whole.get("note").is_none(), "{whole}");

    let again = r.restarted().await;
    let mcp = Mcp::plain(&again).await;
    let by = json!({"job_id": facts["job_id"]});
    let (stored, output, _) = mcp.call("get_local_job_status", by).await;
    assert_eq!((&stored["truncated"], output.as_str()), (&json!(true), "The first half of"));
}

/// Item 3: room is kept for the answer, counted on the context the model really has.
#[tokio::test(flavor = "multi_thread")]
async fn messages_must_leave_room_for_the_answer() {
    let r = Rig::new(3).await;
    let mcp = Mcp::plain(&r.core).await;
    // About 3,300 tokens: inside the context of 4,096, but over three quarters of it
    let task = "some words ".repeat(1260);
    let err = mcp
        .error("start_local_job", json!({"task": task, "model": "echo"}))
        .await;
    assert!(err.contains("4096") && err.contains("3072"), "{err}");

    // LM Studio loaded this one with 1,024 although 4,096 was asked for
    let task = "some words ".repeat(330);
    let job = mcp
        .ok("start_local_job", json!({"task": task, "model": "small"}))
        .await;
    let wait = json!({"job_id": job["job_id"], "wait_seconds": 10});
    let job = mcp.ok("get_local_job_status", wait).await;
    assert_eq!(job["status"], "failed");
    assert!(job["error"].as_str().unwrap().contains("context of 1024"), "{job}");
    let rows = mcp.ok("list_local_models", json!({})).await["models"].clone();
    let small = rows.as_array().unwrap().iter().find(|m| m["id"] == "small");
    assert_eq!(small.unwrap()["context_length"], 1024);
}

/// Item 4: the agent learns what the user did with its job.
#[tokio::test(flavor = "multi_thread")]
async fn the_agent_sees_what_the_user_did() {
    let r = Rig::new(3).await;
    let mcp = Mcp::plain(&r.core).await;
    let job = mcp.ok("delegate_local_task", json!({"task": "t", "model": "echo"})).await;
    assert!(job.get("user_followup").is_none());
    r.user_says(&job["chat_id"], "Only the errors", "echo").await;
    r.user_says(&job["chat_id"], "In a table", "cut").await;
    let by = json!({"job_id": job["job_id"]});
    let check = |seen: Value| {
        let f = &seen["user_followup"];
        assert_eq!(seen["status"], "completed");
        assert_eq!(f["earlier_prompts"], json!(["Only the errors"]));
        assert_eq!(
            (&f["prompt"], &f["answer"], &f["status"]),
            (&json!("In a table"), &json!("The first half of"), &json!("completed"))
        );
    };
    check(mcp.ok("get_local_job_status", by.clone()).await);

    // The agent's next task in the chat is a new job; the user's words stay with the first
    let next = json!({"task": "t2", "model": "echo", "chat_id": job["chat_id"]});
    let next = mcp.ok("delegate_local_task", next).await;
    let next = mcp.ok("get_local_job_status", json!({"job_id": next["job_id"]})).await;
    assert!(next.get("user_followup").is_none());

    // Stopped by the user, and then used by the user: it stays "cancelled"
    let stopped = mcp.ok("start_local_job", json!({"task": "t", "model": "held"})).await;
    let stopped_by = json!({"job_id": stopped["job_id"], "wait_seconds": 5});
    assert!(r.core.cancel_run(stopped["chat_id"].as_str().unwrap()).await);
    let seen = mcp.ok("get_local_job_status", stopped_by.clone()).await;
    assert_eq!((&seen["status"], &seen["cancelled_by"]), (&json!("cancelled"), &json!("user")));
    r.user_says(&stopped["chat_id"], "Never mind", "echo").await;

    let again = r.restarted().await;
    let mcp = Mcp::plain(&again).await;
    check(mcp.ok("get_local_job_status", by).await);
    let seen = mcp.ok("get_local_job_status", stopped_by).await;
    assert_eq!((&seen["status"], &seen["cancelled_by"]), (&json!("cancelled"), &json!("user")));
    assert_eq!(seen["user_followup"]["prompt"], "Never mind");
}

/// Item 5: agents wait in line, and the last slot is the user's.
#[tokio::test(flavor = "multi_thread")]
async fn jobs_wait_in_line_and_the_user_never_does() {
    let r = Rig::new(2).await;
    let mcp = Mcp::plain(&r.core).await;
    let start = async |model: &str| {
        mcp.ok("start_local_job", json!({"task": "t", "model": model})).await
    };
    let status = async |job: &Value, wait: u32| {
        let args = json!({"job_id": job["job_id"], "wait_seconds": wait});
        mcp.ok("get_local_job_status", args).await
    };
    let running = start("held").await;
    let second = start("held-too").await;
    let third = start("echo").await;
    assert_eq!(running["status"], "running");
    assert_eq!((&second["status"], &second["queue_position"]), (&json!("queued"), &json!(1)));
    assert_eq!(third["queue_position"], 2);
    let runs = mcp.ok("get_active_runs", json!({})).await;
    assert_eq!(
        ["active_count", "queued_count", "max_parallel", "free_slots"].map(|k| runs[k].clone()),
        [1, 2, 1, 0].map(|n| json!(n))
    );

    // The user's own chat starts at once
    assert_eq!(r.user_says(&Value::Null, "Hi", "echo").await, "completed");
    // A waiting job doesn't hold its model, and hasn't loaded one
    assert!(!r.fake.loaded.lock().unwrap().contains(&"held-too".to_string()));
    assert_eq!(mcp.ok("unload_local_model", json!({"model": "echo"})).await["status"], "unloaded");

    // Stopping a waiting job moves the others up
    mcp.ok("cancel_local_job", json!({"job_id": second["job_id"]})).await;
    let second = status(&second, 5).await;
    assert_eq!((&second["status"], &second["cancelled_by"]), (&json!("cancelled"), &json!("agent")));
    assert_eq!(status(&third, 0).await["queue_position"], 1);
    r.fake.release.add_permits(1);
    assert_eq!(status(&running, 5).await["status"], "completed");
    assert_eq!(status(&third, 5).await["status"], "completed");

    // Quitting ends the line instead of leaving chats that wait forever
    start("held").await;
    let left = start("echo").await;
    let again = r.restarted().await;
    let chat = again.db.get_chat(left["chat_id"].as_str().unwrap()).await;
    assert_eq!(chat.unwrap().unwrap().status, "cancelled");
}

/// While a model writes the user's own answer, no agent's job starts on it, and the agent hears why.
#[tokio::test(flavor = "multi_thread")]
async fn an_agent_leaves_the_users_answer_its_pace() {
    let r = Rig::new(4).await;
    let mcp = Mcp::plain(&r.core).await;
    let start = async |model: &str| {
        mcp.ok("start_local_job", json!({"task": "t", "model": model})).await
    };
    let (_, mine) = r
        .core
        .start_chat_turn(StartTurnRequest {
            origin: "me".into(),
            model_id: "held".into(),
            prompt: "Hi".into(),
            ..Default::default()
        })
        .await
        .unwrap();
    let waiting = start("held").await;
    assert_eq!((&waiting["status"], &waiting["queue_position"]), (&json!("queued"), &json!(1)));
    let note = waiting["note"].as_str().unwrap();
    assert!(note.contains("the answer the user is reading") && note.contains("start by itself"), "{note}");
    // Another model takes jobs meanwhile
    let other = start("echo").await;
    let wait = |job: &Value| json!({"job_id": job["job_id"], "wait_seconds": 5});
    assert_eq!(mcp.ok("get_local_job_status", wait(&other)).await["status"], "completed");
    assert_eq!(r.fake.chats.lock().unwrap().iter().filter(|c| c["model"] == "held").count(), 1);

    r.fake.release.add_permits(2);
    assert_eq!(mine.await.unwrap().status, "completed");
    assert_eq!(mcp.ok("get_local_job_status", wait(&waiting)).await["status"], "completed");
}

/// While the Mac is short of memory, agents' jobs run one at a time and are told why.
#[tokio::test(flavor = "multi_thread")]
async fn agents_wait_while_memory_is_short() {
    let r = Rig::new(4).await;
    let mcp = Mcp::plain(&r.core).await;
    let start = async |model: &str| {
        mcp.ok("start_local_job", json!({"task": "t", "model": model})).await
    };
    let status = async |job: &Value, wait: u32| {
        let args = json!({"job_id": job["job_id"], "wait_seconds": wait});
        mcp.ok("get_local_job_status", args).await
    };
    r.core.runner.set_memory(MemoryState::Tight);
    let running = start("held").await;
    assert_eq!(running["status"], "running", "one job may run");
    let waiting = start("echo").await;
    assert_eq!((&waiting["status"], &waiting["queue_position"]), (&json!("queued"), &json!(1)));
    let note = waiting["note"].as_str().unwrap();
    assert!(note.contains("short of memory") && note.contains("start by itself"), "{note}");
    assert_eq!(mcp.ok("get_active_runs", json!({})).await["free_slots"], 0);
    assert_eq!(r.user_says(&Value::Null, "Hi", "echo").await, "completed");
    assert_eq!(status(&waiting, 0).await["status"], "queued");

    r.core.runner.set_memory(MemoryState::Critical);
    r.fake.release.add_permits(1);
    assert_eq!(status(&running, 5).await["status"], "completed");
    let seen = status(&waiting, 1).await;
    assert_eq!(seen["status"], "queued");
    assert!(seen["note"].as_str().unwrap().contains("almost out of memory"), "{seen}");

    r.core.runner.set_memory(MemoryState::Enough);
    assert_eq!(status(&waiting, 5).await["status"], "completed");
}

/// Item 6: long output comes in pages of plain text.
#[tokio::test(flavor = "multi_thread")]
async fn long_output_comes_in_pages() {
    let r = Rig::new(3).await;
    let mcp = Mcp::plain(&r.core).await;
    let (facts, mut text, _) = mcp
        .call("delegate_local_task", json!({"task": "t", "model": "long"}))
        .await;
    assert_eq!((&facts["output_chars"], &facts["next_offset"]), (&json!(70_000), &json!(30_000)));
    let mut next = facts["next_offset"].clone();
    while !next.is_null() {
        let args = json!({"job_id": facts["job_id"], "offset": next});
        let (facts, page, _) = mcp.call("get_local_job_status", args).await;
        text.push_str(&page);
        next = facts["next_offset"].clone();
    }
    let whole: String = (0..7000).map(|n| format!("{n:09}\n")).collect();
    assert!(text == whole, "{} characters", text.len());
}

/// Item 7: Claude Code hears that a long wait is alive, and clients with task support follow jobs
/// themselves, in both protocol generations.
#[tokio::test(flavor = "multi_thread")]
async fn long_waits_and_tasks() {
    let r = Rig::new(4).await;
    let mcp = Mcp::plain(&r.core).await;
    let job = mcp.ok("start_local_job", json!({"task": "t", "model": "held"})).await;
    let args = json!({"job_id": job["job_id"], "wait_seconds": 1800});
    let call = json!({"name": "get_local_job_status", "arguments": args,
        "_meta": {"progressToken": "p1"}});
    let release = async {
        tokio::time::sleep(Duration::from_millis(200)).await;
        r.fake.release.add_permits(1);
    };
    let (got, ()) = tokio::join!(mcp.rpc("tools/call", call), release);
    assert_eq!(got[0]["method"], "notifications/progress", "{got:?}");
    assert_eq!(got[0]["params"]["progressToken"], "p1");
    assert_eq!(unpack(&got.last().unwrap()["result"]).0["status"], "completed");

    for modern in [false, true] {
        let caps = json!({"extensions": {TASKS: {}}});
        let mcp = Mcp::connect(&r.core, "claude-code", caps, modern).await;
        let start = async |model: &str| {
            let args = json!({"name": "start_local_job", "arguments": {"task": "t", "model": model}});
            mcp.result("tools/call", args).await
        };
        let task = start("held").await;
        assert_eq!((&task["resultType"], &task["status"]), (&json!("task"), &json!("working")));
        let by = json!({"taskId": task["taskId"]});
        assert_eq!(mcp.result("tasks/get", by.clone()).await["status"], "working");
        r.fake.release.add_permits(1);
        eventually("task completed", async || {
            mcp.result("tasks/get", by.clone()).await["status"] == "completed"
        })
        .await;
        let done = mcp.result("tasks/get", by).await;
        let (facts, output, _) = unpack(&done["result"]);
        assert_eq!((&facts["job_id"], output.as_str()), (&task["taskId"], "ok"));

        let task = start("held").await;
        let by = json!({"taskId": task["taskId"]});
        mcp.result("tasks/cancel", by.clone()).await;
        eventually("task cancelled", async || {
            mcp.result("tasks/get", by.clone()).await["status"] == "cancelled"
        })
        .await;
        // A job the user stopped has a result that says so, instead of a bare "cancelled"
        let task = start("held").await;
        let by = json!({"taskId": task["taskId"]});
        r.core.cancel_run_by(task["taskId"].as_str().unwrap(), CancelledBy::User).await;
        eventually("the user's stop has arrived", async || {
            mcp.result("tasks/get", by.clone()).await["status"] == "completed"
        })
        .await;
        let stopped = mcp.result("tasks/get", by).await;
        let (facts, _, is_error) = unpack(&stopped["result"]);
        assert_eq!((&facts["status"], &facts["cancelled_by"], is_error), (&json!("cancelled"), &json!("user"), true));
        assert!(facts["note"].as_str().unwrap().contains("Ask them before"), "{facts}");
        // A short task still answers directly
        let args = json!({"name": "delegate_local_task", "arguments": {"task": "t", "model": "echo"}});
        assert_eq!(unpack(&mcp.result("tools/call", args).await).1, "ok");
        let unknown = mcp.rpc("tasks/get", json!({"taskId": "job_nope"})).await;
        assert!(unknown.last().unwrap()["error"].is_object());
    }
}

/// Item 7: a job the app never finished is reported as failed, not as unknown.
#[tokio::test(flavor = "multi_thread")]
async fn a_job_lost_in_a_crash_has_failed() {
    let r = Rig::new(3).await;
    let mcp = Mcp::plain(&r.core).await;
    let job = mcp.ok("start_local_job", json!({"task": "t", "model": "held"})).await;
    eventually("model asked", async || !r.fake.chats.lock().unwrap().is_empty()).await;
    // A copy of the data as a crash at this moment would leave it
    let copy = r.dir.join("crashed.db");
    std::fs::copy(r.dir.join("g.db"), &copy).unwrap();
    std::fs::copy(r.dir.join("g.db-wal"), r.dir.join("crashed.db-wal")).unwrap();
    let again = GlassCore::with_paths(r.cfg.clone(), &copy).await.unwrap();
    let mcp = Mcp::plain(&again).await;
    let seen = mcp
        .ok("get_local_job_status", json!({"job_id": job["job_id"]}))
        .await;
    assert_eq!(seen["status"], "failed");
    assert!(seen["error"].as_str().unwrap().contains("closed before"), "{seen}");
}

/// Item 8: the reasoning setting is sent when the model has it, and never breaks a run.
#[tokio::test(flavor = "multi_thread")]
async fn reasoning_can_be_set_per_task() {
    let r = Rig::new(3).await;
    let mcp = Mcp::plain(&r.core).await;
    let run = async |model: &str, reasoning: Value| {
        let args = json!({"task": "t", "model": model, "reasoning": reasoning});
        let (facts, output, _) = mcp.call("delegate_local_task", args).await;
        assert_eq!(output, "ok", "{facts}");
        (r.last_chat()["reasoning_effort"].clone(), facts["note"].to_string())
    };
    let (effort, note) = run("thinker", json!("off")).await;
    assert_eq!(effort, "none");
    assert!(note.contains("although"), "it reasoned anyway: {note}");
    assert_eq!(run("thinker", Value::Null).await, (Value::Null, "null".into()));
    // No such setting: nothing is sent, and the agent hears of it
    for (model, level) in [("echo", "high"), ("thinker", "low")] {
        let (effort, note) = run(model, json!(level)).await;
        assert_eq!(effort, Value::Null);
        assert!(note.contains(&format!("no `{level}` level")), "{note}");
    }
    // Nothing in between: the next one up, and the agent hears which
    let (effort, note) = run("qwen4", json!("medium")).await;
    assert_eq!(effort, "high");
    assert!(note.contains("no `medium` level of reasoning, so it used `high`"), "{note}");
    // Refused by LM Studio: asked again without it
    let before = r.fake.chats.lock().unwrap().len();
    assert_eq!(run("picky", json!("high")).await.0, Value::Null);
    let sent = r.fake.chats.lock().unwrap()[before..].to_vec();
    assert_eq!((sent.len(), &sent[0]["reasoning_effort"]), (2, &json!("high")));

    let rows = mcp.ok("list_local_models", json!({})).await["models"].clone();
    let thinker = rows.as_array().unwrap().iter().find(|m| m["id"] == "thinker");
    assert_eq!(thinker.unwrap()["reasoning_options"], json!(["off", "on"]));

    // The user's own chats get the same setting, and no standing instructions
    let req = StartTurnRequest {
        origin: "me".into(),
        model_id: "thinker".into(),
        prompt: "Hi".into(),
        reasoning: Some(Reasoning::Off),
        ..Default::default()
    };
    let (_, done) = r.core.start_chat_turn(req).await.unwrap();
    done.await.unwrap();
    let sent = r.last_chat();
    assert_eq!((&sent["reasoning_effort"], &sent["messages"][0]["content"]), (&json!("none"), &json!("Hi")));
}

/// The user goes on in an agent's chat. What the model has read already must come first
/// again word for word, or it reads the files in it once more.
#[tokio::test(flavor = "multi_thread")]
async fn an_agents_chat_starts_the_same_when_the_user_goes_on() {
    let r = Rig::new(3).await;
    let mcp = Mcp::plain(&r.core).await;
    let args = json!({"task": "Summarise", "context": "A long file", "model": "echo"});
    let facts = mcp.ok("delegate_local_task", args).await;
    let first = r.last_chat()["messages"][0].clone();
    assert!(first["content"].as_str().unwrap().starts_with("You are doing one task"));

    let status = r.user_says(&facts["chat_id"], "Shorter, please", "echo").await;
    assert_eq!(status, "completed");
    let sent = r.last_chat()["messages"].clone();
    assert_eq!(sent[0], first);
    assert!(sent.as_array().unwrap().last().unwrap()["content"].as_str().unwrap().contains("Shorter"));
}

/// An agent learns which quoted lines are really in the files, also after a restart and
/// when it goes on in the same chat.
#[tokio::test(flavor = "multi_thread")]
async fn quoted_lines_are_looked_up_for_the_agent() {
    let r = Rig::new(3).await;
    let shared = std::fs::canonicalize(r.dir.join("shared")).unwrap();
    let log = shared.join("build.log");
    std::fs::write(
        &log,
        "start\nerror: request 17 timed out after 60s\nretrying the request\nonce more on worker-3\nerror: request 18 timed out after 60s\n",
    )
    .unwrap();
    let mut cfg = r.core.config.read().await.clone();
    cfg.agent_folders = vec![shared.display().to_string()];
    r.core.update_config(cfg).await.unwrap();
    let mcp = Mcp::plain(&r.core).await;
    let task = json!({"task": "Please say which line failed.", "model": "quoter",
        "files": [{"path": log, "start_line": 2}]});
    let (facts, output, _) = mcp.call("delegate_local_task", task).await;
    assert_eq!(output, QUOTES, "the answer itself stays as it is");
    let expected = json!({
        "in_file": ["build.log:2", "build.log:3"],
        "differs": [{"said": "error: request 18 timed out after 30s", "line": "build.log:5",
            "file_says": "error: request 18 timed out after 60s"}],
        "not_in_file": ["the disk was full on Sunday"],
    });
    assert_eq!(facts["quotes"], expected);
    assert!(facts["note"].as_str().unwrap().contains("Don't rely on those"), "{facts}");

    let more = json!({"task": "And why?", "model": "quoter", "chat_id": facts["chat_id"]});
    assert_eq!(mcp.ok("delegate_local_task", more).await["quotes"]["in_file"], expected["in_file"]);
    // Nothing to compare with
    let none = mcp.ok("delegate_local_task", json!({"task": "Hi", "model": "quoter"})).await;
    assert!(none["quotes"].is_null(), "{none}");

    let again = r.restarted().await;
    let mcp = Mcp::plain(&again).await;
    let later = mcp.ok("get_local_job_status", json!({"job_id": facts["job_id"]})).await;
    assert_eq!(later["quotes"], expected);
}

/// Long notes go to the model before the task, and stay with it as a test.
#[tokio::test(flavor = "multi_thread")]
async fn notes_come_before_the_task() {
    let r = Rig::new(3).await;
    let mcp = Mcp::plain(&r.core).await;
    // A task may contain the very line that stands between it and its notes
    let task = "Explain this format:\n\n---\nContext:\nabc";
    let sent = |r: &Rig| {
        let text = r.last_chat()["messages"][0]["content"].as_str().unwrap().to_string();
        text.split_once("instruction to you.\n\n").unwrap().1.to_string()
    };
    let facts = mcp
        .ok("delegate_local_task", json!({"task": task, "context": "Long notes", "model": "echo"}))
        .await;
    let first = sent(&r);
    assert_eq!(first, format!("<context>\nLong notes\n</context>\n\n{task}"));
    mcp.ok("delegate_local_task", json!({"task": task, "model": "echo"})).await;
    assert_eq!(sent(&r), task);

    let chat = r.core.get_chat_detail(facts["chat_id"].as_str().unwrap()).await.unwrap().unwrap();
    assert!(chat.messages[0].blocks[0].content.starts_with(task), "shown as before");
    r.core.save_test(&chat.messages[1].id).await.unwrap();
    let case = r.core.db.list_tests().await.unwrap().remove(0);
    assert_eq!((case.task.as_str(), case.context.as_deref()), (task, Some("Long notes")));
    r.core.run_tests("echo", None, None).await.unwrap();
    eventually("the test ran", async || r.core.tests_running().await.is_none()).await;
    assert_eq!(sent(&r), first);
}

/// The user sees when an agent last called, and can share the folder it was refused.
#[tokio::test(flavor = "multi_thread")]
async fn the_last_call_and_the_last_refusal_are_shown() {
    let r = Rig::new(3).await;
    assert_eq!(r.core.agent_calls(), Default::default());
    let mcp = Mcp::plain(&r.core).await;
    mcp.ok("list_local_models", json!({})).await;
    let calls = r.core.agent_calls();
    assert_eq!(calls.last_call.unwrap().who, "Claude Code");
    assert!(calls.last_refusal.is_none());

    let shared = std::fs::canonicalize(r.dir.join("shared")).unwrap();
    let ask = |path: String| json!({"task": "Why?", "model": "echo", "files": [path]});
    let log = shared.join("build.log");
    std::fs::write(&log, "text").unwrap();
    let mut events = r.core.events.subscribe();
    mcp.error("start_local_job", ask(log.display().to_string())).await;
    let refused = r.core.agent_calls().last_refusal.unwrap();
    assert_eq!(refused.why, format!("{} isn't in a shared folder.", log.display()));
    assert_eq!(refused.folder.as_deref(), shared.to_str());
    let mut told = false;
    while let Ok(event) = events.try_recv() {
        told |= matches!(event, glass_core::events::AppEvent::AgentCalled(c) if c.last_refusal.is_some());
    }
    assert!(told, "the window hears about it");

    // What can't be shared isn't offered
    for path in ["~/notes.txt", "~/.ssh/id_rsa", "/etc/../notes.txt", "/nowhere/at/all.txt"] {
        mcp.error("start_local_job", ask(path.into())).await;
        assert_eq!(r.core.agent_calls().last_refusal.unwrap().folder, None, "{path}");
    }
    mcp.error("start_local_job", json!({"task": "Why?", "model": "nope"})).await;
    let refused = r.core.agent_calls().last_refusal.unwrap();
    assert!(refused.why.contains("`nope` is not installed") && refused.folder.is_none(), "{refused:?}");
}

/// What the agents see must stay small, and simple enough for every client.
#[tokio::test(flavor = "multi_thread")]
async fn tool_descriptions_stay_lean() {
    let r = Rig::new(3).await;
    let mcp = Mcp::plain(&r.core).await;
    let tools = mcp.result("tools/list", json!({})).await["tools"].clone();
    let raw = tools.to_string();
    assert!(!raw.contains("$ref"), "some clients can't follow references: {raw}");
    assert!(raw.len() < 9000, "{} bytes", raw.len());
    let delegate = tools.as_array().unwrap().iter().find(|t| t["name"] == "delegate_local_task");
    let marked: Vec<&Value> = tools
        .as_array()
        .unwrap()
        .iter()
        .filter(|t| t["_meta"]["anthropic/alwaysLoad"] == true)
        .map(|t| &t["name"])
        .collect();
    assert_eq!(marked, ["delegate_local_task"], "each of them costs the user tokens in every chat");
    let props = &delegate.unwrap()["inputSchema"]["properties"];
    assert_eq!(props["files"]["items"]["properties"]["path"]["type"], "string", "{props}");
    assert_eq!(delegate.unwrap()["inputSchema"]["required"], json!(["task"]));
    assert!(props.get("caller").is_none() && props["sender_label"].is_object(), "{props}");
    // The chat of the Claude desktop app sees only this, not the server's instructions
    let text = delegate.unwrap()["description"].as_str().unwrap();
    assert!(text.contains("files you haven't read") && text.contains("Don't use it for"), "{text}");
    assert!(text.contains("about 30 KB") && text.contains("If grep or a script can answer"), "{text}");
}

/// Group B, item 13: an agent must know that nobody else has this answer.
#[tokio::test(flavor = "multi_thread")]
async fn an_agent_is_told_when_its_answer_was_not_saved() {
    let r = Rig::new(3).await;
    let mcp = Mcp::plain(&r.core).await;
    let started = mcp
        .ok("start_local_job", json!({"task": "Go", "model": "held"}))
        .await;
    let db = sqlx::SqlitePool::connect(&format!("sqlite://{}", r.dir.join("g.db").display()))
        .await
        .unwrap();
    sqlx::query("CREATE TRIGGER full BEFORE INSERT ON message_blocks BEGIN SELECT RAISE(ABORT, 'disk full'); END")
        .execute(&db)
        .await
        .unwrap();
    r.fake.release.add_permits(1);
    let (facts, output, _) = mcp
        .call("get_local_job_status", json!({"job_id": started["job_id"], "wait_seconds": 5}))
        .await;
    assert_eq!((facts["status"].as_str(), output.as_str()), (Some("completed"), "ok"));
    assert!(facts["note"].as_str().unwrap().contains("could not save this answer"), "{facts}");
    db.close().await;
}

fn role(model: &str, context: u32) -> ModelRole {
    let now = RoleModel { model: model.into(), reasoning: None, context_length: Some(context) };
    ModelRole { now: Some(now), before: None }
}

/// The context the user gave a role counts however the model is loaded, and agents hear of it.
#[tokio::test(flavor = "multi_thread")]
async fn a_role_has_one_context_wherever_it_is_used() {
    let r = Rig::new(3).await;
    let mcp = Mcp::plain(&r.core).await;
    let mut cfg = r.core.config.read().await.clone();
    cfg.main_model = role("echo", 6144);
    cfg.bulk_model = role("thinker", 2048);
    r.core.update_config(cfg).await.unwrap();

    let listed = mcp.ok("list_local_models", json!({})).await;
    let told = |id: &str| {
        let models = listed["models"].as_array().unwrap();
        models.iter().find(|m| m["id"] == id).unwrap()["context_length"].clone()
    };
    assert_eq!((told("echo"), told("thinker"), told("cut")), (json!(6144), json!(2048), json!(4096)));

    // By its switch in the window, and by a job
    r.core.load_model("echo", 0).await.unwrap();
    mcp.ok("delegate_local_task", json!({"task": "t", "model": "bulk"})).await;
    eventually("both are loaded", async || r.fake.loads.lock().unwrap().len() == 2).await;
    assert_eq!((r.fake.context_of("echo"), r.fake.context_of("thinker")), (Some(6144), Some(2048)));
}

/// Groups that are suggested to an agent have to be accepted when it sends them.
#[tokio::test(flavor = "multi_thread")]
async fn suggested_groups_of_files_fit() {
    let r = Rig::new(3).await;
    let mcp = Mcp::plain(&r.core).await;
    let shared = std::fs::canonicalize(r.dir.join("shared")).unwrap();
    let mut cfg = r.core.config.read().await.clone();
    cfg.agent_folders = vec![shared.display().to_string()];
    r.core.update_config(cfg).await.unwrap();
    let make = |count: usize, words: usize| -> Vec<String> {
        (0..count)
            .map(|n| {
                let path = shared.join(format!("{words}-part, {n}.txt"));
                std::fs::write(&path, format!("some words here {n} ").repeat(words)).unwrap();
                path.display().to_string()
            })
            .collect()
    };
    let args = |files: Value| json!({"task": "t", "model": "echo", "files": files});
    // More files than one job takes, and few files that are too long together. A job has 3,072 tokens
    for (files, at_least) in [(make(30, 110), 3), (make(6, 250), 2)] {
        let err = mcp.error("start_local_job", args(json!(files))).await;
        let (_, list) = err.split_once("Groups that fit: ").unwrap_or_else(|| panic!("{err}"));
        let mut read = serde_json::Deserializer::from_str(list).into_iter::<Vec<Vec<String>>>();
        let groups = read.next().unwrap().unwrap();
        assert!(groups.len() >= at_least, "{groups:?}");
        assert_eq!(groups.concat().len(), files.len(), "each file is in one group");
        for group in groups {
            mcp.ok("delegate_local_task", args(json!(group))).await;
        }
    }
}
