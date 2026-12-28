//! What a download goes through beside the download itself: the app closes and starts again, the Mac
//! would like to sleep, the disk is small, and the model hides its thinking setting (ADR-050 to 052).
//! A process of its own, because it moves the home folder where LM Studio keeps its models.
mod common;

use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use glass_core::GlassCore;
use glass_core::config::{AppConfig, ProviderMode};
use glass_core::events::{AppEvent, DownloadStatus};
use glass_core::shop::ShopModelItem;
use serde_json::{Value, json};
use std::path::Path;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::broadcast::Receiver;

const SIZE: usize = 1_000_000;

#[derive(Default)]
struct Fake {
    /// LM Studio was restarted and has forgotten its downloads
    forgot: Mutex<bool>,
    arrived: Mutex<bool>,
}

async fn models(State(f): State<Arc<Fake>>) -> Json<Value> {
    let mut ids = vec!["old"];
    if *f.arrived.lock().unwrap() {
        ids.push("new");
    }
    let rows: Vec<Value> = ids
        .iter()
        .map(|id| {
            json!({"type": "llm", "key": id, "display_name": id, "architecture": "test", "size_bytes": SIZE,
                "params_string": "270M", "format": "mlx", "max_context_length": 8192,
                "loaded_instances": [{"id": id, "config": {"context_length": 8192}}]})
        })
        .collect();
    Json(json!({ "models": rows }))
}

async fn status(State(f): State<Arc<Fake>>) -> Result<Json<Value>, StatusCode> {
    if *f.forgot.lock().unwrap() {
        // From here on LM Studio lists the model that arrived
        *f.arrived.lock().unwrap() = true;
        return Err(StatusCode::NOT_FOUND);
    }
    Ok(Json(json!({"status": "downloading", "total_size_bytes": 1000, "downloaded_bytes": 400})))
}

async fn chat() -> ([(&'static str, &'static str); 1], String) {
    let sse = json!({"choices": [{"delta": {"content": "ok"}, "finish_reason": "stop"}]});
    ([("content-type", "text/event-stream")], format!("data: {sse}\n\ndata: [DONE]\n\n"))
}

async fn until<T>(events: &mut Receiver<AppEvent>, wanted: impl Fn(AppEvent) -> Option<T>) -> T {
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            if let Some(found) = wanted(events.recv().await.unwrap()) {
                break found;
            }
        }
    })
    .await
    .expect("nothing of the kind was said")
}

fn notice(event: AppEvent) -> Option<String> {
    match event {
        AppEvent::Notice { message, .. } => Some(message),
        _ => None,
    }
}

/// The program this process started to keep the Mac awake.
fn stays_awake() -> bool {
    let me = std::process::id().to_string();
    std::process::Command::new("/usr/bin/pgrep").args(["-P", &me, "caffeinate"]).output().unwrap().status.success()
}

fn install(home: &Path, repository: &str, template: &str) {
    let folder = home.join(".lmstudio/models").join(repository);
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("model.safetensors"), vec![0; SIZE]).unwrap();
    std::fs::write(folder.join("config.json"), "{}").unwrap();
    std::fs::write(folder.join("chat_template.jinja"), template).unwrap();
}

/// One call of an agent's tool, as text.
async fn call(core: &Arc<GlassCore>, tool: &str, args: Value) -> String {
    let (http, url) = (reqwest::Client::new(), core.start_mcp(0).await.unwrap());
    let post = |body: Value| http.post(&url).header("Accept", "application/json, text/event-stream").json(&body);
    let hello = json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2025-06-18",
        "capabilities": {}, "clientInfo": {"name": "claude-code", "version": "1"}}});
    let hello = post(hello).send().await.unwrap();
    let session = hello.headers()["mcp-session-id"].to_str().unwrap().to_string();
    let _ = hello.text().await;
    let ready = json!({"jsonrpc": "2.0", "method": "notifications/initialized"});
    post(ready).header("mcp-session-id", &session).send().await.unwrap();
    let ask = json!({"jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": {"name": tool, "arguments": args}});
    post(ask).header("mcp-session-id", &session).send().await.unwrap().text().await.unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_download_goes_on_whatever_the_app_does() {
    let home = std::env::temp_dir().join(format!("glassroom_r18_{}", uuid::Uuid::new_v4()));
    install(&home, "test/old", "{{ messages }}");
    // Stands in for LM Studio's program and notes what it is told
    let (lms, told) = (home.join("lms"), home.join("told"));
    std::fs::write(&lms, format!("#!/bin/sh\necho \"$@\" >> '{}'\n", told.display())).unwrap();
    std::fs::set_permissions(&lms, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    unsafe {
        std::env::set_var("HOME", &home);
        std::env::set_var("GLASSROOM_LMS_PATH", &lms);
    }
    let was_told = |what: &str| std::fs::read_to_string(&told).unwrap_or_default().contains(what);

    let fake = Arc::new(Fake::default());
    let app = Router::new()
        .route("/api/v1/models", get(models))
        .route("/api/v1/models/download/status/{id}", get(status))
        .route("/v1/chat/completions", post(chat))
        .with_state(Arc::clone(&fake));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, common::both_addresses(app, addr)).await.unwrap() });
    let cfg = AppConfig {
        provider_mode: ProviderMode::Live,
        lm_studio_base_url: format!("http://{addr}"),
        mcp_port: 0,
        ..Default::default()
    };
    let start = async || GlassCore::with_paths(cfg.clone(), &home.join("g.db")).await.unwrap();
    let item: ShopModelItem = serde_json::from_value(json!({"id": "test/new", "display_name": "New", "author": "test",
        "source": "huggingface", "family": "other", "quantization": "4bit", "format": "mlx", "estimated_size_gb": 1.0,
        "max_context_length": 4096, "downloads": 0, "likes": 0, "url": "", "summary": ""})).unwrap();

    // The app was closed while LM Studio was downloading. It follows the download again by itself
    let core = start().await;
    core.db.set_ui_state("download:test/new", &json!({"item": item, "job": "job_1"})).await.unwrap();
    let mut events = core.events.subscribe();
    assert!(!stays_awake());
    core.startup().await;
    let done = until(&mut events, |e| match e {
        AppEvent::DownloadProgress { status: DownloadStatus::Downloading, downloaded_bytes, .. } => Some(downloaded_bytes),
        _ => None,
    });
    assert_eq!(done.await, 400);
    assert!(stays_awake(), "the Mac may fall asleep during the download");

    // Closed again, it leaves LM Studio open for that
    core.lifecycle.managed_server_started.store(true, Ordering::SeqCst);
    core.shutdown().await;
    assert!(!was_told("server stop"), "the download was cut off");
    drop(core);

    // Meanwhile it arrived, and LM Studio was restarted. The files say that it is complete
    install(&home, "test/new", "{% if enable_thinking %}");
    *fake.forgot.lock().unwrap() = true;
    let core = start().await;
    let mut events = core.events.subscribe();
    core.startup().await;
    assert_eq!(until(&mut events, notice).await, "New has finished downloading.");
    let hint = until(&mut events, notice).await;
    assert!(hint.contains("doesn't offer the thinking setting of new"), "{hint}");

    // An agent is told that such a model thinks as it likes, and by which way that changes
    let said = call(&core, "delegate_local_task", json!({"task": "Sort", "model": "new", "reasoning": "low"})).await;
    assert!(said.contains("doesn't offer this model's setting for reasoning"), "{said}");
    let said = call(&core, "list_local_models", json!({})).await;
    assert!(said.contains("so `reasoning` changes nothing"), "{said}");

    // Too large for the disk: said before it starts, not when it stops
    let mut large = item.clone();
    (large.id, large.estimated_size_gb) = ("test/large".into(), 1e9);
    core.download_shop_model(large).await.unwrap();
    let said = until(&mut events, |e| notice(e).filter(|m| m.contains("free"))).await;
    assert!(said.contains("may stop halfway"), "{said}");

    // Nothing is being fetched any more, so LM Studio is closed again by whoever opened it
    tokio::time::sleep(Duration::from_millis(500)).await;
    core.lifecycle.managed_server_started.store(true, Ordering::SeqCst);
    core.shutdown().await;
    assert!(was_told("server stop"));
    let _ = std::fs::remove_dir_all(&home);
}
