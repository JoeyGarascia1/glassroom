//! What the app does when something goes wrong, against a fake LM Studio.
mod common;

use async_trait::async_trait;
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use glass_core::GlassCore;
use glass_core::config::{AppConfig, ProviderMode};
use glass_core::db::test_set::Mark;
use glass_core::db::{Database, INTERRUPTED, MessageBlockRecord, NEVER_BEGAN};
use glass_core::events::{AppEvent, EngineHealth, EventBus};
use glass_core::provider::{
    ChatMessageInput, ChatStreamRequest, InferenceProvider, ModelInfo, ModelState, ProgressStream,
    StreamBlock, StreamBlockReceiver,
};
use glass_core::runner::{StartTurnRequest, StreamRunner, sanitize_history_messages};
use glass_core::telemetry::{PressureStep, PressureWatch};
use serde_json::{Value, json};
use sqlx::Connection;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, Once};
use std::time::Duration;
use tokio::sync::Semaphore;

fn tmp() -> PathBuf {
    let dir = std::env::temp_dir().join(format!("glassroom_r5b_{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

struct Fake {
    /// What the model list answers
    list: Mutex<(u16, Value)>,
    unloaded: Mutex<Vec<String>>,
    /// Chats answer once per permit
    release: Semaphore,
}

/// A tiny model, so the guardrail lets it load however little memory this Mac has free.
fn model(key: &str, copies: &[&str]) -> Value {
    let copies: Vec<Value> = copies
        .iter()
        .map(|id| json!({"id": id, "config": {"context_length": 4096}}))
        .collect();
    json!({"type": "llm", "key": key, "display_name": key, "architecture": "test",
        "size_bytes": 1_000_000, "params_string": "270M", "format": "gguf",
        "loaded_instances": copies, "max_context_length": 8192})
}

fn large(key: &str, copies: &[&str], gib: u64) -> Value {
    let mut m = model(key, copies);
    m["size_bytes"] = json!(gib << 30);
    m["params_string"] = json!("26B-A4B");
    m
}

impl Fake {
    fn answer(&self, status: u16, body: Value) {
        *self.list.lock().unwrap() = (status, body);
    }

    fn models(&self, models: &[Value]) {
        self.answer(200, json!({ "models": models }));
    }

    fn take_unloaded(&self) -> Vec<String> {
        std::mem::take(&mut self.unloaded.lock().unwrap())
    }
}

async fn list(State(f): State<Arc<Fake>>) -> Response {
    let (status, body) = f.list.lock().unwrap().clone();
    (StatusCode::from_u16(status).unwrap(), Json(body)).into_response()
}

/// Loading adds a copy with a number, like LM Studio does.
async fn load(State(f): State<Arc<Fake>>, Json(b): Json<Value>) -> Json<Value> {
    let key = b["model"].as_str().unwrap();
    let mut list = f.list.lock().unwrap();
    let row = list.1["models"].as_array_mut().unwrap();
    let row = row.iter_mut().find(|m| m["key"] == key).unwrap();
    let copies = row["loaded_instances"].as_array_mut().unwrap();
    let id = format!("{key}:{}", copies.len() + 1);
    copies.push(json!({"id": id, "config": {"context_length": 4096}}));
    Json(json!({"status": "loaded", "instance_id": id, "load_config": {"context_length": 4096}}))
}

async fn unload(State(f): State<Arc<Fake>>, Json(b): Json<Value>) -> Json<Value> {
    let id = b["instance_id"].as_str().unwrap().to_string();
    let mut list = f.list.lock().unwrap();
    for m in list.1["models"].as_array_mut().unwrap() {
        m["loaded_instances"].as_array_mut().unwrap().retain(|c| c["id"] != id.as_str());
    }
    f.unloaded.lock().unwrap().push(id);
    Json(json!({}))
}

async fn chat(State(f): State<Arc<Fake>>) -> Response {
    f.release.acquire().await.unwrap().forget();
    let sse = format!(
        "data: {}\n\ndata: {}\n\ndata: [DONE]\n\n",
        json!({"choices": [{"delta": {"content": "ok"}}]}),
        json!({"choices": [{"delta": {}, "finish_reason": "stop"}]}),
    );
    ([("content-type", "text/event-stream")], sse).into_response()
}

async fn rig(models: &[Value]) -> (Arc<GlassCore>, Arc<Fake>, PathBuf) {
    // These tests must never start or stop the LM Studio on this Mac
    static NO_LMS: Once = Once::new();
    NO_LMS.call_once(|| unsafe { std::env::set_var("GLASSROOM_LMS_PATH", "/nonexistent/lms") });
    let fake = Arc::new(Fake {
        list: Mutex::new((200, json!({ "models": models }))),
        unloaded: Mutex::default(),
        release: Semaphore::new(0),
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
    let dir = tmp();
    let mut cfg = AppConfig {
        provider_mode: ProviderMode::Live,
        lm_studio_base_url: format!("http://{addr}"),
        ..Default::default()
    };
    let p = cfg.profiles.get_mut("dev_m1_8gb").unwrap();
    p.metal_budget_gb = 1000.0;
    p.max_concurrent_models = 8;
    p.auto_unload_on_switch = false;
    p.default_context_length = 4096;
    let core = GlassCore::with_paths(cfg, &dir.join("g.db")).await.unwrap();
    (core, fake, dir)
}

fn ask(model: &str, origin: &str) -> StartTurnRequest {
    StartTurnRequest {
        model_id: model.into(),
        origin: origin.into(),
        prompt: "Hello".into(),
        ..Default::default()
    }
}

/// Runs SQL on the app's database from outside it.
async fn sql(db: &Path, statement: &str) {
    let mut conn = sqlx::SqliteConnection::connect(&format!("sqlite://{}", db.display()))
        .await
        .unwrap();
    sqlx::query(statement).execute(&mut conn).await.unwrap();
    conn.close().await.unwrap();
}

fn notices(rx: &mut tokio::sync::broadcast::Receiver<AppEvent>) -> Vec<(String, bool, Option<String>)> {
    std::iter::from_fn(|| rx.try_recv().ok())
        .filter_map(|e| match e {
            AppEvent::Notice { message, lasting, unload_model } => Some((message, lasting, unload_model)),
            _ => None,
        })
        .collect()
}

#[tokio::test]
async fn a_changed_or_locked_lm_studio_is_named_as_the_reason() {
    let (core, fake, dir) = rig(&[model("a", &[])]).await;
    assert_eq!(core.list_models().await.unwrap().len(), 1);

    let mut no_size = model("a", &[]);
    no_size["size_bytes"] = Value::Null;
    let mut no_type = model("a", &[]);
    no_type.as_object_mut().unwrap().remove("type");
    for (body, expected) in [
        (json!({}), "`models` is missing"),
        (json!({"data": [{"id": "a"}]}), "`models` is missing"),
        (json!({"models": [{"id": "a", "type": "llm"}]}), "a model has no `key`"),
        (json!({"models": [no_size]}), "`size_bytes` is missing for a"),
        (json!({"models": [no_type]}), "`type` is missing for a"),
    ] {
        fake.answer(200, body);
        let err = core.resolve_model(None, None).await.unwrap_err().to_string();
        assert!(err.contains("model list has changed") && err.contains(expected), "{err}");
    }

    // A refusal is not a stopped LM Studio, so nothing tries to start it
    fake.answer(401, json!({"error": "unauthorized"}));
    let err = core.resolve_model(None, None).await.unwrap_err().to_string();
    assert!(err.contains("requires an API token"), "{err}");
    let mut rx = core.events.subscribe();
    assert_eq!(core.wake_engine().await, EngineHealth::Offline);
    let shown = std::iter::from_fn(|| rx.try_recv().ok()).filter_map(|e| match e {
        AppEvent::EngineHealthChanged { detail, .. } => Some(detail),
        _ => None,
    });
    assert!(shown.last().unwrap().contains("requires an API token"));

    fake.answer(404, json!({}));
    let err = core.resolve_model(None, None).await.unwrap_err().to_string();
    assert!(err.contains("isn't LM Studio 0.4 or newer"), "{err}");

    // Embedding models are left out without any fuss
    let mut embed = model("e", &[]);
    embed["type"] = json!("embedding");
    embed["size_bytes"] = Value::Null;
    fake.models(&[embed, model("a", &[])]);
    let models = core.list_models().await.unwrap();
    assert_eq!(models.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(), ["a"]);
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn every_copy_of_a_model_is_counted_and_unloaded() {
    let (core, fake, dir) = rig(&[
        large("twice", &["twice", "twice:2"], 1),
        large("once", &["once"], 1),
        model("mine", &[]),
    ])
    .await;
    let models = core.list_models().await.unwrap();
    assert_eq!((models[0].loaded_vram_gb, models[1].loaded_vram_gb), (2.0, 1.0));
    assert!(models[0].loaded_total_gb() > 1.9 * models[1].loaded_total_gb());
    // "26B-A4B": 26 billion in total, 4 billion of them per token
    assert!((models[0].active_param_ratio - 4.0 / 26.0).abs() < 0.001);
    assert_eq!(models[0].kv_bytes_per_token, 98_304, "the size class of a 26B mixture");

    let after = core.unload_model("twice").await.unwrap();
    assert_eq!(after[0].state, ModelState::Unloaded);
    assert_eq!(fake.take_unloaded(), ["twice", "twice:2"]);

    // Quitting only takes back the copy this app loaded
    fake.release.add_permits(1);
    let (_, done) = core.start_chat_turn(ask("mine", "me")).await.unwrap();
    assert_eq!(done.await.unwrap().status, "completed");
    {
        let mut list = fake.list.lock().unwrap();
        let copies = list.1["models"][2]["loaded_instances"].as_array_mut().unwrap();
        copies.insert(0, json!({"id": "the-users-own", "config": {"context_length": 4096}}));
    }
    core.shutdown().await;
    assert_eq!(fake.take_unloaded(), ["mine:1"]);
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn critical_memory_pressure_unloads_only_what_is_idle_and_ours() {
    let users = large("users-big", &["users-big"], 3);
    let (core, fake, dir) = rig(&[users, model("ours", &[]), model("busy", &[])]).await;
    fake.release.add_permits(1);
    let (_, done) = core.start_chat_turn(ask("ours", "me")).await.unwrap();
    assert_eq!(done.await.unwrap().status, "completed");
    let (running, done) = core.start_chat_turn(ask("busy", "me")).await.unwrap();
    for _ in 0..100 {
        if core.get_job_status(&running.job_id).await.unwrap().phase == "thinking" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }

    let mut rx = core.events.subscribe();
    let mut watch = PressureWatch::default();
    core.relieve_pressure(&mut watch, PressureStep::Nothing).await;
    assert!(notices(&mut rx).is_empty() && !watch.told);

    // Lasting pressure: the largest idle model is offered, nothing is unloaded
    core.relieve_pressure(&mut watch, PressureStep::Warn).await;
    let shown = notices(&mut rx);
    assert_eq!(shown.len(), 1);
    assert!(shown[0].0.contains("users-big is idle and holds 3 GB"), "{shown:?}");
    assert_eq!((shown[0].1, shown[0].2.as_deref()), (true, Some("users-big")));
    assert!(watch.told && fake.take_unloaded().is_empty());

    core.relieve_pressure(&mut watch, PressureStep::Unload).await;
    assert_eq!(fake.take_unloaded(), ["ours:1"], "not the user's model, not the busy one");
    assert!(notices(&mut rx)[0].0.contains("unloaded ours"));
    // Nothing left to free, and the user was told already
    core.relieve_pressure(&mut watch, PressureStep::Unload).await;
    assert!(fake.take_unloaded().is_empty() && notices(&mut rx).is_empty());

    fake.release.add_permits(1);
    assert_eq!(done.await.unwrap().status, "completed");
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn an_answer_that_cannot_be_saved_is_reported() {
    let (core, fake, dir) = rig(&[model("a", &["a"])]).await;
    let db = dir.join("g.db");
    let (run, done) = core.start_chat_turn(ask("a", "claude")).await.unwrap();
    // From here on the database takes no more text, as on a full disk
    sql(&db, "CREATE TRIGGER full BEFORE INSERT ON message_blocks BEGIN SELECT RAISE(ABORT, 'disk full'); END").await;
    let mut rx = core.events.subscribe();
    fake.release.add_permits(1);
    let out = done.await.unwrap();
    assert_eq!((out.status.as_str(), out.output_text.as_str()), ("completed", "ok"));
    let shown = notices(&mut rx);
    assert!(shown.iter().any(|n| n.0.contains("could not be saved") && n.1), "{shown:?}");
    let job = core.get_job_status(&run.job_id).await.unwrap();
    assert!(job.not_saved && job.output_text.as_deref() == Some("ok"));

    // Not even the status: the window still learns how it ended
    sql(&db, "CREATE TRIGGER stuck BEFORE UPDATE ON chats BEGIN SELECT RAISE(ABORT, 'disk full'); END").await;
    sql(&db, "DROP TRIGGER full").await;
    let chats = core.list_chats().await.unwrap();
    assert_eq!(chats.len(), 1);
    sql(&db, "DROP TRIGGER stuck").await;

    // Deleting a chat while it answers is no failure
    let (run, done) = core.start_chat_turn(ask("a", "me")).await.unwrap();
    let mut rx = core.events.subscribe();
    core.delete_chat(&run.chat.id).await.unwrap();
    let _ = done.await;
    assert!(notices(&mut rx).is_empty());
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn the_window_learns_the_end_even_if_the_status_cannot_be_saved() {
    let (core, fake, dir) = rig(&[model("a", &["a"])]).await;
    let (run, done) = core.start_chat_turn(ask("a", "me")).await.unwrap();
    for _ in 0..100 {
        if core.get_job_status(&run.job_id).await.unwrap().phase == "thinking" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    sql(&dir.join("g.db"), "CREATE TRIGGER stuck BEFORE UPDATE ON chats BEGIN SELECT RAISE(ABORT, 'disk full'); END").await;
    let mut rx = core.events.subscribe();
    fake.release.add_permits(1);
    done.await.unwrap();
    let last = std::iter::from_fn(|| rx.try_recv().ok())
        .filter_map(|e| match e {
            AppEvent::ChatUpdated(c) => Some(c.status),
            _ => None,
        })
        .last();
    assert_eq!(last.as_deref(), Some("completed"));
    assert!(core.get_job_status(&run.job_id).await.unwrap().not_saved);
    let _ = std::fs::remove_dir_all(dir);
}

/// An engine that breaks in the middle of an answer.
struct Broken {
    panics: bool,
}

#[async_trait]
impl InferenceProvider for Broken {
    async fn list_models(&self) -> anyhow::Result<Vec<ModelInfo>> {
        Ok(Vec::new())
    }
    async fn load_model(&self, _: &str, _: u32) -> anyhow::Result<ProgressStream> {
        unreachable!()
    }
    async fn unload_model(&self, _: &str) -> anyhow::Result<()> {
        unreachable!()
    }
    async fn stream_chat(&self, _: ChatStreamRequest) -> anyhow::Result<StreamBlockReceiver> {
        assert!(!self.panics, "a bug in the engine code");
        let (tx, rx) = tokio::sync::mpsc::channel(4);
        tx.send(StreamBlock::TextDelta("Half an".into())).await?;
        // Ends without statistics or an error
        Ok(rx)
    }
}

#[tokio::test]
async fn an_answer_that_just_stops_is_a_failure_and_never_blocks_the_chat() {
    let dir = tmp();
    let db = Arc::new(Database::connect(&dir.join("g.db")).await.unwrap());
    let runner = StreamRunner::new(Arc::clone(&db), EventBus::new(64), 1);
    for (panics, expected) in [(false, "stopped before the answer was finished"), (true, "internal error")] {
        let (run, _done) = runner
            .start_turn(Arc::new(Broken { panics }), ask("x", "claude"), 4096)
            .await
            .unwrap();
        let job = runner.wait_for_job(&run.job_id, Duration::from_secs(5)).await.unwrap();
        assert_eq!(job.phase, "failed");
        assert!(job.error.as_deref().unwrap().contains(expected), "{job:?}");
        assert!(runner.active_runs().await.is_empty());
        let saved = db.get_chat_detail(&run.chat.id).await.unwrap().unwrap();
        assert_eq!(saved.chat.status, "failed");
        let last = saved.messages.last().unwrap().blocks.last().unwrap();
        assert!(last.content.contains(expected), "{last:?}");
        // The slot and the chat are free again
        let mut again = ask("x", "me");
        again.chat_id = Some(run.chat.id.clone());
        let (run, _done) = runner
            .start_turn(Arc::new(Broken { panics: false }), again, 4096)
            .await
            .unwrap();
        runner.wait_for_job(&run.job_id, Duration::from_secs(5)).await.unwrap();
    }
    let _ = std::fs::remove_dir_all(dir);
}

/// The Mac's clock was ahead when a chat began, and is put right before the next question.
#[tokio::test]
async fn a_chat_keeps_its_order_when_the_clock_is_set_back() {
    let dir = tmp();
    let path = dir.join("g.db");
    let db = Database::connect(&path).await.unwrap();
    db.create_chat("c", "c", "me", None, None, "m", "completed").await.unwrap();
    db.insert_message("q1", "c", "user").await.unwrap();
    sql(&path, "UPDATE messages SET created_at = '2099-01-01T00:00:00.000000+00:00'").await;
    for (id, role) in [("a1", "assistant"), ("q2", "user"), ("a2", "assistant")] {
        db.insert_message(id, "c", role).await.unwrap();
    }
    let detail = db.get_chat_detail("c").await.unwrap().unwrap();
    assert_eq!(detail.messages.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(), ["q1", "a1", "q2", "a2"]);
    db.shutdown().await;
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn an_interrupted_chat_says_why() {
    let dir = tmp();
    let path = dir.join("g.db");
    let db = Database::connect(&path).await.unwrap();
    for (id, status) in [("cut", "streaming"), ("waiting", "queued"), ("fine", "completed")] {
        db.create_chat(id, id, "claude", None, None, "m", status).await.unwrap();
        for role in ["orchestrator", "assistant"] {
            let message = format!("{id}_{role}");
            db.insert_message(&message, id, role).await.unwrap();
            if id != "waiting" || role == "orchestrator" {
                db.upsert_block(&MessageBlockRecord {
                    id: format!("{message}_0"),
                    message_id: message,
                    seq_index: 0,
                    block_type: "text".into(),
                    content: "Half an".into(),
                    metadata_json: json!({ "job_id": id }).to_string(),
                })
                .await
                .unwrap();
            }
        }
    }
    db.shutdown().await;

    let cfg = AppConfig { provider_mode: ProviderMode::Mock, ..Default::default() };
    let core = GlassCore::with_paths(cfg.clone(), &path).await.unwrap();
    for (id, blocks, why) in [("cut", 2, INTERRUPTED), ("waiting", 1, NEVER_BEGAN)] {
        let detail = core.get_chat_detail(id).await.unwrap().unwrap();
        assert_eq!(detail.chat.status, "failed");
        let answer = &detail.messages[1].blocks;
        assert_eq!(answer.len(), blocks);
        assert_eq!(answer[blocks - 1].content, format!("**Error:** {why}"));
        // What an agent reads about its lost job
        let job = core.runner.find_delegated_job(Some(id), None).await.unwrap().unwrap();
        assert_eq!((job.phase.as_str(), job.error.as_deref()), ("failed", Some(why)));
    }
    assert_eq!(core.get_chat_detail("fine").await.unwrap().unwrap().messages[1].blocks.len(), 1);
    drop(core);

    // Said once, not at every launch
    let core = GlassCore::with_paths(cfg, &path).await.unwrap();
    assert_eq!(core.get_chat_detail("cut").await.unwrap().unwrap().messages[1].blocks.len(), 2);
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn the_chats_are_backed_up_daily_and_before_an_upgrade() {
    let dir = tmp();
    let path = dir.join("g.db");
    let db = Database::connect(&path).await.unwrap();
    let day = |d: u32| chrono::NaiveDate::from_ymd_opt(2026, 12, d).unwrap();
    db.create_chat("c1", "First", "me", None, None, "m", "completed").await.unwrap();
    assert!(!db.backups_dir().exists(), "a new database needs no backup");

    let first = db.back_up(day(1)).await.unwrap().expect("made today");
    db.create_chat("c2", "Second", "me", None, None, "m", "completed").await.unwrap();
    assert_eq!(db.back_up(day(1)).await.unwrap(), None, "one a day");
    let second = db.back_up(day(2)).await.unwrap().unwrap();
    db.shutdown().await;
    for (backup, chats) in [(&first, 1), (&second, 2)] {
        let copy = Database::connect(backup).await.unwrap();
        assert_eq!(copy.list_chats().await.unwrap().len(), chats);
        copy.shutdown().await;
    }

    // The version before marks and tests, with its chats
    sql(&path, "ALTER TABLE messages DROP COLUMN mark").await;
    sql(&path, "DROP TABLE test_runs").await;
    sql(&path, "DROP TABLE test_cases").await;
    sql(&path, "PRAGMA user_version = 5").await;
    let db = Database::connect(&path).await.unwrap();
    assert_eq!(db.list_chats().await.unwrap().len(), 2);
    db.insert_message("a1", "c1", "assistant").await.unwrap();
    db.mark_answer("a1", Some(Mark::Right)).await.unwrap();
    assert_eq!(db.get_chat_detail("c1").await.unwrap().unwrap().messages[0].mark.as_deref(), Some("right"));
    assert!(db.list_tests().await.unwrap().is_empty());
    db.shutdown().await;
    std::fs::remove_dir_all(dir.join("backups")).unwrap();

    // An older version is copied before anything in it changes
    sql(&path, "PRAGMA user_version = 3").await;
    Database::connect(&path).await.unwrap().shutdown().await;
    let kept: Vec<PathBuf> = std::fs::read_dir(dir.join("backups"))
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.to_string_lossy().ends_with("-before-v11.db"))
        .collect();
    assert_eq!(kept.len(), 1);
    let mut conn = sqlx::SqliteConnection::connect(&format!("sqlite://{}", kept[0].display()))
        .await
        .unwrap();
    let version: i64 = sqlx::query_scalar("PRAGMA user_version").fetch_one(&mut conn).await.unwrap();
    assert_eq!(version, 3);
    conn.close().await.unwrap();

    // A damaged file is left as it is, and the message leads to the backup
    std::fs::write(&path, vec![7u8; 9000]).unwrap();
    let cfg = AppConfig { provider_mode: ProviderMode::Mock, ..Default::default() };
    let err = GlassCore::with_paths(cfg.clone(), &path).await.err().unwrap();
    let shown = err.downcast_ref::<glass_core::db::backup::ChatsUnreadable>().unwrap();
    assert_eq!(shown.newest_backup.as_ref(), Some(&kept[0]));
    let err = err.to_string();
    assert!(err.contains("can't be opened") && err.contains("-before-v11.db"), "{err}");
    assert!(err.contains("the file is damaged") && err.contains("came after it"), "{err}");
    assert!(err.contains("glassroom.db-wal"), "{err}");
    assert_eq!(std::fs::read(&path).unwrap(), vec![7u8; 9000]);

    // A missing or empty file next to backups is no first start, and no backup is made of it
    for empty in [false, true] {
        let _ = std::fs::remove_file(&path);
        if empty {
            std::fs::write(&path, "").unwrap();
        }
        let err = GlassCore::with_paths(cfg.clone(), &path).await.err().unwrap().to_string();
        assert!(err.contains("missing or empty") && err.contains("-before-v11.db"), "{err}");
        assert!(!err.contains("glassroom.db-wal"), "nothing to move away: {err}");
        assert_eq!(std::fs::metadata(&path).map_or(0, |m| m.len()), 0);
    }
    assert_eq!(std::fs::read_dir(dir.join("backups")).unwrap().count(), 1);

    // The steps in the message work, and so does its other way: starting without any chats
    std::fs::copy(&kept[0], &path).unwrap();
    Database::connect(&path).await.unwrap().shutdown().await;
    std::fs::remove_file(&path).unwrap();
    std::fs::rename(dir.join("backups"), dir.join("old backups")).unwrap();
    Database::connect(&path).await.unwrap().shutdown().await;
    let _ = std::fs::remove_dir_all(dir);
}

/// A large file is checked after the window opened. Damage is found all the same, and no copy of it
/// takes the place of a good backup.
#[tokio::test]
async fn a_large_file_is_checked_while_the_app_opens() {
    let dir = tmp();
    let path = dir.join("glassroom.db");
    let db = Database::connect(&path).await.unwrap();
    for n in 0..300 {
        db.create_chat(&format!("c{n}"), &"Harbour ".repeat(200), "me", None, None, "m", "completed")
            .await
            .unwrap();
    }
    db.shutdown().await;
    let day = chrono::NaiveDate::from_ymd_opt(2026, 12, 1).unwrap();

    let db = Database::open(&path, 0).await.unwrap();
    db.is_sound().await.unwrap();
    assert!(db.back_up(day).await.unwrap().is_some());
    db.shutdown().await;

    let mut bytes = std::fs::read(&path).unwrap();
    let middle = bytes.len() / 2 / 4096 * 4096;
    bytes[middle..middle + 3 * 4096].fill(7);
    std::fs::write(&path, &bytes).unwrap();
    // Checked first, it never opens
    assert!(Database::open(&path, bytes.len() as u64).await.is_err());
    let db = Database::open(&path, 0).await.unwrap();
    let err = db.is_sound().await.unwrap_err();
    assert!(err.newest_backup.is_some());
    let said = err.to_string();
    assert!(said.contains("closes now") && said.contains("the file is damaged"), "{said}");
    assert!(!said.contains("Nothing was changed"), "{said}");
    assert!(db.back_up(day.succ_opt().unwrap()).await.is_err());
    assert_eq!(std::fs::read_dir(db.backups_dir()).unwrap().count(), 1);
    db.shutdown().await;
    let _ = std::fs::remove_dir_all(dir);
}

/// The window holds the latest 200 chats. A folder has all of them.
#[tokio::test]
async fn folders_know_all_their_chats() {
    let dir = tmp();
    let db = Database::connect(&dir.join("g.db")).await.unwrap();
    for n in 0..450 {
        // "gone" is a folder the window doesn't know any more
        let folder = [Some("coding"), Some("gone"), None][n % 3];
        db.create_chat(&format!("c{n:03}"), "t", "me", None, folder, "m", "completed").await.unwrap();
    }
    let mut counts = db.folder_counts().await.unwrap();
    counts.sort();
    assert_eq!(counts, [(None, 150), (Some("coding".into()), 150), (Some("gone".into()), 150)]);

    let known = ["coding".to_string(), "writing".to_string()];
    let ids = async |folder: Option<&str>, offset: u32| -> Vec<String> {
        let page = db.list_folder_page(folder, &known, offset).await.unwrap();
        page.into_iter().map(|c| c.id).collect()
    };
    let coding = ids(Some("coding"), 0).await;
    assert_eq!((coding.len(), coding[0].as_str(), coding[149].as_str()), (150, "c447", "c000"));
    assert!(ids(Some("writing"), 0).await.is_empty());
    let first = ids(None, 0).await;
    let rest = ids(None, 200).await;
    assert_eq!((first.len(), rest.len()), (200, 100));
    assert!(first.iter().chain(&rest).all(|id| !coding.contains(id)));

    db.update_chat_folder("c000", Some("writing")).await.unwrap();
    assert_eq!(ids(Some("writing"), 0).await, ["c000"]);
    db.shutdown().await;
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_long_chat_keeps_the_same_start_for_many_turns() {
    // One such message counts as about 200 tokens. A context of 8,192 leaves 6,144 for the chat
    let say = |role: &str, n: usize| ChatMessageInput {
        role: role.into(),
        content: format!("{n:04} {}", "x".repeat(820)),
    };
    let mut chat: Vec<ChatMessageInput> = Vec::new();
    let (mut starts, mut last_start) = (0, String::new());
    for turn in 0..60 {
        chat.push(say("user", turn));
        let (sent, left_out) = sanitize_history_messages(chat.clone(), 8192);
        assert_eq!(sent.len() + left_out, chat.len());
        assert_eq!(sent[0].role, "user");
        assert_eq!(sent.last().unwrap().content, chat.last().unwrap().content);
        assert!(sent.len() * 200 <= 6144, "turn {turn}: {} messages", sent.len());
        if left_out > 0 {
            assert!(sent.len() * 200 >= 6144 / 2, "too much was dropped at turn {turn}");
        }
        if sent[0].content != last_start {
            starts += 1;
            last_start = sent[0].content.clone();
        }
        chat.push(say("assistant", turn));
    }
    // 45 turns past the limit used to mean 45 new starts
    assert!((10..=14).contains(&starts), "{starts} different starts");
}
