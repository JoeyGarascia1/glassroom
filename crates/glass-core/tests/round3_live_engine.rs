//! Live-mode behaviour against a fake LM Studio server: slow loads, cancelling, the guardrail,
//! downloads, engine loss, and quitting without touching other apps' models.
mod common;

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum::routing::{get, post};
use axum::{Json, Router};
use glass_core::GlassCore;
use glass_core::config::{AppConfig, ProviderMode};
use glass_core::events::{AppEvent, DownloadStatus, EngineHealth};
use glass_core::provider::{ModelFamily, ModelState};
use glass_core::runner::StartTurnRequest;
use glass_core::shop::ShopModelItem;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const LOAD_TIME: Duration = Duration::from_millis(700);

#[derive(Default)]
struct Fake {
    loaded: Mutex<BTreeMap<String, u64>>,
    installed: Mutex<Vec<String>>,
    loading_now: Mutex<(usize, usize)>, // (current, highest seen)
    load_requests: Mutex<Vec<(String, u64)>>,
    unloads: Mutex<Vec<String>>,
    download_polls: Mutex<u32>,
    download_model: Mutex<String>,
}

async fn models(State(f): State<Arc<Fake>>) -> Json<Value> {
    let loaded = f.loaded.lock().unwrap().clone();
    let rows: Vec<Value> = f
        .installed
        .lock()
        .unwrap()
        .iter()
        .map(|id| {
            // Like the real API for MLX models: a loaded instance without its context length
            let instances = if loaded.contains_key(id) {
                json!([{ "id": id, "config": {} }])
            } else {
                json!([])
            };
            json!({
                "type": "llm", "key": id, "display_name": id, "architecture": "test",
                "quantization": {"name": "4bit"}, "size_bytes": 1_000_000, "params_string": "270M",
                "loaded_instances": instances, "max_context_length": 4096, "format": "mlx",
                "capabilities": {"reasoning": {"allowed_options": ["on"], "default": "on"}}
            })
        })
        .collect();
    Json(json!({ "models": rows }))
}

async fn load(State(f): State<Arc<Fake>>, Json(b): Json<Value>) -> Json<Value> {
    let id = b["model"].as_str().unwrap().to_string();
    let ctx = b["context_length"].as_u64().unwrap();
    f.load_requests.lock().unwrap().push((id.clone(), ctx));
    // LM Studio keeps loading even if the client hangs up
    let (tx, rx) = tokio::sync::oneshot::channel();
    tokio::spawn(async move {
        {
            let mut n = f.loading_now.lock().unwrap();
            n.0 += 1;
            n.1 = n.1.max(n.0);
        }
        tokio::time::sleep(LOAD_TIME).await;
        f.loading_now.lock().unwrap().0 -= 1;
        f.loaded.lock().unwrap().insert(id, ctx);
        let _ = tx.send(());
    });
    let _ = rx.await;
    Json(json!({ "status": "loaded" }))
}

async fn unload(State(f): State<Arc<Fake>>, Json(b): Json<Value>) -> Json<Value> {
    let id = b["instance_id"].as_str().unwrap().to_string();
    f.loaded.lock().unwrap().remove(&id);
    f.unloads.lock().unwrap().push(id);
    Json(json!({}))
}

async fn chat() -> impl IntoResponse {
    let sse = [
        r#"{"choices":[{"delta":{"content":"Easy one.</think>"}}]}"#,
        r#"{"choices":[{"delta":{"content":"Paris"},"finish_reason":"stop"}]}"#,
        "[DONE]",
    ]
    .map(|d| format!("data: {d}\n\n"))
    .concat();
    ([("content-type", "text/event-stream")], sse)
}

async fn download(State(f): State<Arc<Fake>>, Json(b): Json<Value>) -> Json<Value> {
    *f.download_model.lock().unwrap() = b["model"].as_str().unwrap().to_string();
    assert_eq!(b["quantization"], "Q4_K_M", "the file that was shown");
    Json(json!({ "job_id": "job_1", "status": "downloading", "total_size_bytes": 1000 }))
}

async fn download_status(
    State(f): State<Arc<Fake>>,
    Path(id): Path<String>,
) -> Result<Json<Value>, StatusCode> {
    if id != "job_1" {
        return Err(StatusCode::NOT_FOUND);
    }
    let mut polls = f.download_polls.lock().unwrap();
    *polls += 1;
    if *polls < 2 {
        return Ok(Json(
            json!({ "status": "downloading", "total_size_bytes": 1000, "downloaded_bytes": 400 }),
        ));
    }
    f.installed.lock().unwrap().push("new-model".into());
    Ok(Json(
        json!({ "status": "completed", "total_size_bytes": 1000, "downloaded_bytes": 1000 }),
    ))
}

struct Rig {
    core: Arc<GlassCore>,
    fake: Arc<Fake>,
    server: tokio::task::JoinHandle<()>,
    dir: std::path::PathBuf,
}

async fn rig(max_models: usize, auto_unload: bool) -> Rig {
    let fake = Arc::new(Fake::default());
    *fake.installed.lock().unwrap() = vec!["alpha".into(), "beta".into(), "gamma".into()];
    let app = Router::new()
        .route("/api/v1/models", get(models))
        .route("/api/v1/models/load", post(load))
        .route("/api/v1/models/unload", post(unload))
        .route("/api/v1/models/download", post(download))
        .route("/api/v1/models/download/status/{id}", get(download_status))
        .route("/v1/chat/completions", post(chat))
        .with_state(Arc::clone(&fake));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move { axum::serve(listener, common::both_addresses(app, addr)).await.unwrap() });

    let dir = std::env::temp_dir().join(format!("glassroom_r3_{}", uuid::Uuid::new_v4()));
    let mut cfg = AppConfig::default();
    cfg.provider_mode = ProviderMode::Live;
    cfg.lm_studio_base_url = format!("http://{addr}");
    cfg.mcp_port = 0;
    let p = cfg.profiles.get_mut("dev_m1_8gb").unwrap();
    p.max_concurrent_models = max_models;
    p.auto_unload_on_switch = auto_unload;
    p.max_concurrent_streams = 4;
    p.default_context_length = 2048;
    let core = GlassCore::with_paths(cfg, &dir.join("glassroom.db"))
        .await
        .unwrap();
    Rig {
        core,
        fake,
        server,
        dir,
    }
}

fn ask(model: &str) -> StartTurnRequest {
    StartTurnRequest {
        chat_id: None,
        title: None,
        origin: "me".into(),
        sender_label: None,
        model_id: model.into(),
        prompt: "Capital of France?".into(),
        context: None,
        folder_id: None,
        tools_enabled: false,
        simulate_error: false,
        ..Default::default()
    }
}

#[tokio::test]
async fn a_send_returns_at_once_and_loads_inside_the_run() {
    let r = rig(1, true).await;
    let t = Instant::now();
    let (started, done) = r.core.start_chat_turn(ask("alpha")).await.unwrap();
    assert!(t.elapsed() < LOAD_TIME / 2, "took {:?}", t.elapsed());
    assert_eq!(started.chat.status, "loading");

    // A second send into the same chat is refused while the model is still loading
    let mut again = ask("alpha");
    again.chat_id = Some(started.chat.id.clone());
    assert!(r.core.start_chat_turn(again).await.is_err());

    let out = done.await.unwrap();
    assert_eq!(out.status, "completed", "{:?}", out.error);
    // The template opened <think>, so only the closing tag is in the output
    assert_eq!(
        (out.thought_text.as_str(), out.output_text.as_str()),
        ("Easy one.", "Paris")
    );
    // LM Studio didn't report the context length; the one we asked for is tracked
    let m = r.core.list_models().await.unwrap();
    assert_eq!(
        m.iter()
            .find(|m| m.id == "alpha")
            .unwrap()
            .active_context_length,
        2048
    );
    let _ = std::fs::remove_dir_all(&r.dir);
}

#[tokio::test]
async fn cancelling_mid_load_keeps_other_loads_waiting() {
    let r = rig(2, false).await;
    let (first, first_done) = r.core.start_chat_turn(ask("alpha")).await.unwrap();
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(r.core.cancel_run(&first.chat.id).await);
    assert_eq!(first_done.await.unwrap().status, "cancelled");

    let (_, second_done) = r.core.start_chat_turn(ask("beta")).await.unwrap();
    assert_eq!(second_done.await.unwrap().status, "completed");
    assert_eq!(
        r.fake.loading_now.lock().unwrap().1,
        1,
        "two models were loading at once"
    );
    let _ = std::fs::remove_dir_all(&r.dir);
}

#[tokio::test]
async fn a_cancelled_run_that_was_only_queued_never_loads_its_model() {
    let r = rig(3, false).await;
    let (_, first_done) = r.core.start_chat_turn(ask("alpha")).await.unwrap();
    tokio::time::sleep(Duration::from_millis(100)).await;
    let (queued, queued_done) = r.core.start_chat_turn(ask("beta")).await.unwrap();
    tokio::time::sleep(Duration::from_millis(100)).await;
    r.core.cancel_run(&queued.chat.id).await;
    assert_eq!(queued_done.await.unwrap().status, "cancelled");
    assert_eq!(first_done.await.unwrap().status, "completed");
    tokio::time::sleep(Duration::from_millis(200)).await;
    let asked: Vec<String> = r
        .fake
        .load_requests
        .lock()
        .unwrap()
        .iter()
        .map(|l| l.0.clone())
        .collect();
    assert_eq!(asked, ["alpha"]);
    let _ = std::fs::remove_dir_all(&r.dir);
}

#[tokio::test]
async fn ui_load_uses_the_profile_context_and_the_model_limit() {
    let r = rig(1, false).await;
    let shown = r.core.load_model("alpha", 0).await.unwrap();
    assert_eq!(
        shown.iter().find(|m| m.id == "alpha").unwrap().state,
        ModelState::Loading
    );
    // The second load waits for the first, then is refused: this profile keeps one model loaded
    let err = r.core.load_model("beta", 0).await.unwrap_err().to_string();
    assert!(err.contains("alpha") && err.contains("your limit is 1"), "{err}");
    assert_eq!(
        *r.fake.load_requests.lock().unwrap(),
        [("alpha".to_string(), 2048)]
    );
    let _ = std::fs::remove_dir_all(&r.dir);
}

#[tokio::test]
async fn quitting_unloads_only_our_own_models() {
    let r = rig(3, false).await;
    r.fake.loaded.lock().unwrap().insert("gamma".into(), 4096); // loaded by someone else
    let (_, done) = r.core.start_chat_turn(ask("alpha")).await.unwrap();
    done.await.unwrap();
    r.core.shutdown().await;
    assert_eq!(*r.fake.unloads.lock().unwrap(), ["alpha"]);
    let _ = std::fs::remove_dir_all(&r.dir);
}

#[tokio::test]
async fn model_names_resolve_or_list_what_is_installed() {
    let r = rig(2, true).await;
    assert_eq!(r.core.resolve_model(Some("ALPHA"), None).await.unwrap().model.id, "alpha");
    assert_eq!(r.core.resolve_model(Some("gam"), None).await.unwrap().model.id, "gamma");
    let err = r
        .core
        .resolve_model(Some("mistral-5-nano-mlx"), None)
        .await
        .unwrap_err()
        .to_string();
    assert!(err.contains("alpha, beta, gamma"), "{err}");
    assert!(
        r.core.resolve_model(Some("a"), None).await.is_err(),
        "ambiguous names must not guess"
    );
    assert!(r.core.resolve_model(None, None).await.is_err());
    r.fake.loaded.lock().unwrap().insert("beta".into(), 2048);
    assert_eq!(r.core.resolve_model(None, None).await.unwrap().model.id, "beta");
    let mut cfg = r.core.config.read().await.clone();
    cfg.main_model = glass_core::roles::ModelRole::of("gamma");
    r.core.update_config(cfg).await.unwrap();
    assert_eq!(r.core.resolve_model(None, None).await.unwrap().model.id, "gamma");
    assert!(
        r.dir.join("config.json").exists(),
        "settings are saved beside this database"
    );
    let _ = std::fs::remove_dir_all(&r.dir);
}

fn new_model() -> ShopModelItem {
    ShopModelItem {
        id: "lmstudio-community/New-Model".into(),
        display_name: "New Model".into(),
        author: "lmstudio-community".into(),
        source: "lmstudio-community".into(),
        family: ModelFamily::Other,
        quantization: "4bit".into(),
        format: "mlx".into(),
        estimated_size_gb: 1.0,
        size_is_exact: false,
        max_context_length: 4096,
        downloads: 0,
        likes: 0,
        url: "https://huggingface.co/lmstudio-community/New-Model".into(),
        summary: String::new(),
        needed_gb: 0.0,
        fits_with: None,
        installed: false,
        gguf_file: Some("Q4_K_M".into()),
    }
}

#[tokio::test]
async fn a_download_is_found_again_after_a_restart() {
    let r = rig(1, true).await;
    let key = "download:lmstudio-community/New-Model";
    let kept = |job: &str| json!({ "item": new_model(), "job": job });
    let mut rx = r.core.events.subscribe();
    let mut told = async || {
        tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                if let AppEvent::Notice { message, .. } = rx.recv().await.unwrap() {
                    break message;
                }
            }
        })
        .await
        .expect("nothing was said about the download")
    };
    r.core.db.set_ui_state(key, &kept("job_1")).await.unwrap();
    r.core.resume_downloads().await;
    assert_eq!(told().await, "New Model has finished downloading.");
    assert_eq!(*r.fake.download_model.lock().unwrap(), "", "it was followed, not started again");
    assert!(!r.core.db.get_all_ui_state().await.unwrap().contains_key(key));

    // LM Studio was restarted meanwhile and has forgotten it
    tokio::time::sleep(Duration::from_millis(300)).await;
    r.core.db.set_ui_state(key, &kept("job_gone")).await.unwrap();
    r.core.resume_downloads().await;
    assert!(told().await.contains("Start it again"));
    tokio::time::sleep(Duration::from_millis(300)).await;
    // The button starts it anew, whatever was kept
    r.core.db.set_ui_state(key, &kept("job_gone")).await.unwrap();
    r.core.download_shop_model(new_model()).await.unwrap();
    tokio::time::timeout(Duration::from_secs(5), async {
        while r.fake.download_model.lock().unwrap().is_empty() {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        let ui = r.core.db.get_all_ui_state().await.unwrap();
        assert!(ui.get(key).is_none_or(|kept| kept["job"] == "job_1"));
    })
    .await
    .expect("it was not started again");
    r.server.abort();
    let _ = std::fs::remove_dir_all(&r.dir);
}

#[tokio::test]
async fn downloads_report_progress_and_completion() {
    let r = rig(1, true).await;
    let mut rx = r.core.events.subscribe();
    let item = new_model();
    r.core.download_shop_model(item.clone()).await.unwrap();
    assert!(
        r.core.download_shop_model(item).await.is_err(),
        "no duplicate downloads"
    );
    let (mut progressed, mut listed) = (false, false);
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            match rx.recv().await.unwrap() {
                AppEvent::ModelsUpdated(m) => listed |= m.iter().any(|m| m.id == "new-model"),
                AppEvent::DownloadProgress {
                    status,
                    downloaded_bytes,
                    error,
                    ..
                } => match status {
                    DownloadStatus::Completed => break,
                    DownloadStatus::Failed => panic!("{error:?}"),
                    _ => progressed |= downloaded_bytes == 400,
                },
                _ => {}
            }
        }
    })
    .await
    .expect("download never completed");
    assert!(progressed && listed);
    // Shop items are Hugging Face repos, which the API only accepts as full links
    assert!(
        r.fake
            .download_model
            .lock()
            .unwrap()
            .starts_with("https://huggingface.co/")
    );
    let _ = std::fs::remove_dir_all(&r.dir);
}

#[tokio::test]
async fn losing_the_engine_is_noticed_while_running() {
    let r = rig(1, true).await;
    let mut rx = r.core.events.subscribe();
    r.core.startup().await;
    r.server.abort();
    let offline = tokio::time::timeout(Duration::from_secs(20), async {
        loop {
            if let AppEvent::EngineHealthChanged { health, .. } = rx.recv().await.unwrap() {
                if health == EngineHealth::Offline {
                    break;
                }
            }
        }
    })
    .await;
    assert!(
        offline.is_ok(),
        "health stayed green after LM Studio went away"
    );
    let _ = std::fs::remove_dir_all(&r.dir);
}

/// Something else than LM Studio answers on its port, with a page and status 200.
#[tokio::test]
async fn a_page_instead_of_a_download_state_is_not_asked_without_a_pause() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let r = rig(1, true).await;
    let asked = Arc::new(AtomicUsize::new(0));
    let count = Arc::clone(&asked);
    let app = Router::new().fallback(move || {
        count.fetch_add(1, Ordering::SeqCst);
        async { "<html>not LM Studio</html>" }
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let other = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let mut cfg = r.core.config.read().await.clone();
    cfg.lm_studio_base_url = format!("http://{addr}");
    *r.core.config.write().await = cfg;
    let kept = json!({ "item": new_model(), "job": "job_1" });
    r.core.db.set_ui_state("download:lmstudio-community/New-Model", &kept).await.unwrap();
    r.core.resume_downloads().await;
    tokio::time::sleep(Duration::from_secs(3)).await;
    let n = asked.load(Ordering::SeqCst);
    assert!(n < 10, "asked {n} times in 3 seconds");
    other.abort();
    r.server.abort();
    let _ = std::fs::remove_dir_all(&r.dir);
}
