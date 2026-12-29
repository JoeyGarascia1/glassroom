//! Replacing a message, who wrote an answer, and settings that change once.
use async_trait::async_trait;
use glass_core::config::AppConfig;
use glass_core::db::{ChatDetail, Database, MessageRecord};
use glass_core::events::{AppEvent, EventBus};
use glass_core::files::AttachedFile;
use glass_core::provider::{
    ChatStreamRequest, InferenceProvider, ModelInfo, ProgressStream, RunStats, StreamBlock,
    StreamBlockReceiver,
};
use glass_core::runner::{CancelledBy, PrepareModel, StartTurnRequest, StreamRunner};
use serde_json::json;
use sqlx::Connection;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::Semaphore;

fn tmp() -> PathBuf {
    let dir = std::env::temp_dir().join(format!("glassroom_r5c_{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// Answers "answer 1", "answer 2" and so on, one per permit, and keeps what it was sent.
struct Scripted {
    sent: Mutex<Vec<Vec<String>>>,
    release: Arc<Semaphore>,
}

#[async_trait]
impl InferenceProvider for Scripted {
    async fn list_models(&self) -> anyhow::Result<Vec<ModelInfo>> {
        Ok(Vec::new())
    }
    async fn load_model(&self, _: &str, _: u32) -> anyhow::Result<ProgressStream> {
        unreachable!()
    }
    async fn unload_model(&self, _: &str) -> anyhow::Result<()> {
        unreachable!()
    }
    async fn stream_chat(&self, req: ChatStreamRequest) -> anyhow::Result<StreamBlockReceiver> {
        let n = {
            let mut sent = self.sent.lock().unwrap();
            sent.push(req.messages.into_iter().map(|m| m.content).collect());
            sent.len()
        };
        let (tx, rx) = tokio::sync::mpsc::channel(4);
        let release = Arc::clone(&self.release);
        tokio::spawn(async move {
            let _ = tx.send(StreamBlock::PromptEval { pct: 50.0, expected_ms: None }).await;
            tokio::select! {
                _ = tx.closed() => return,
                permit = release.acquire() => permit.unwrap().forget(),
            }
            let _ = tx.send(StreamBlock::TextDelta(format!("answer {n}"))).await;
            let stats = RunStats {
                tok_per_sec: 10.0,
                ttft_ms: 5,
                prompt_tokens: 3,
                output_tokens: 2,
                total_ms: 9,
                response_id: None,
                truncated: false,
            };
            let _ = tx.send(StreamBlock::RunStats(stats)).await;
        });
        Ok(rx)
    }
}

struct Rig {
    db: Arc<Database>,
    runner: StreamRunner,
    engine: Arc<Scripted>,
    events: EventBus,
    dir: PathBuf,
}

impl Drop for Rig {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

async fn rig() -> Rig {
    let dir = tmp();
    let db = Arc::new(Database::connect(&dir.join("g.db")).await.unwrap());
    let events = EventBus::new(256);
    Rig {
        runner: StreamRunner::new(Arc::clone(&db), events.clone(), 2),
        engine: Arc::new(Scripted { sent: Mutex::default(), release: Arc::new(Semaphore::new(100)) }),
        db,
        events,
        dir,
    }
}

fn ask(chat: Option<&str>, model: &str, prompt: &str) -> StartTurnRequest {
    StartTurnRequest {
        chat_id: chat.map(ToString::to_string),
        model_id: model.into(),
        origin: "me".into(),
        prompt: prompt.into(),
        ..Default::default()
    }
}

impl Rig {
    /// Runs one turn to its end and returns the chat after it.
    async fn turn(&self, req: StartTurnRequest) -> ChatDetail {
        let engine: Arc<dyn InferenceProvider> = self.engine.clone();
        let (run, _done) = self.runner.start_turn(engine, req, 4096).await.unwrap();
        self.runner.wait_for_job(&run.job_id, Duration::from_secs(5)).await.unwrap();
        self.detail(&run.chat.id).await
    }

    /// The same, but the model doesn't load.
    async fn failed_turn(&self, req: StartTurnRequest) -> ChatDetail {
        let permit = self.runner.admit(req.chat_id.as_deref(), &req.origin, &req.model_id).unwrap();
        let no_room: PrepareModel =
            Box::new(|| Box::pin(async { Err(anyhow::anyhow!("not enough memory")) }));
        let engine: Arc<dyn InferenceProvider> = self.engine.clone();
        let (run, _done) =
            self.runner.start_turn_async_load(engine, req, permit, no_room).await.unwrap();
        self.runner.wait_for_job(&run.job_id, Duration::from_secs(5)).await.unwrap();
        self.detail(&run.chat.id).await
    }

    async fn detail(&self, chat: &str) -> ChatDetail {
        self.db.get_chat_detail(chat).await.unwrap().unwrap()
    }

    fn last_sent(&self) -> Vec<String> {
        self.engine.sent.lock().unwrap().last().unwrap().clone()
    }
}

/// Every message as its text, files as their path.
fn read(detail: &ChatDetail) -> Vec<String> {
    let text = |m: &MessageRecord| {
        let parts = m.blocks.iter().map(|b| {
            let meta: serde_json::Value = serde_json::from_str(&b.metadata_json).unwrap();
            meta["file"]["path"].as_str().unwrap_or(&b.content).to_string()
        });
        parts.collect::<Vec<_>>().join("|")
    };
    detail.messages.iter().map(text).collect()
}

fn file(name: &str) -> AttachedFile {
    AttachedFile { path: name.into(), lines: None, text: format!("text of {name}"), tokens: 4, part_of: None }
}

#[tokio::test]
async fn a_retry_or_an_edit_takes_the_place_of_the_last_turn() {
    let r = rig().await;
    let chat = r.turn(ask(None, "small", "first")).await;
    let id = chat.chat.id.clone();
    let mut with_files = ask(Some(&id), "small", "second");
    with_files.files = vec![file("a.txt"), file("b.txt")];
    let chat = r.turn(with_files).await;
    assert_eq!(read(&chat), ["first", "answer 1", "second|a.txt|b.txt", "answer 2"]);

    // Edited, with one of the two files, and answered by another model
    let old = &chat.messages[2];
    let mut edit = ask(Some(&id), "large", "second, edited");
    edit.replaces = Some(old.id.clone());
    edit.keep_files = vec![old.blocks[2].id.clone()];
    edit.files = vec![file("c.txt")];
    let mut rx = r.events.subscribe();
    let chat = r.turn(edit).await;
    assert_eq!(read(&chat), ["first", "answer 1", "second, edited|b.txt|c.txt", "answer 3"]);
    let sent = r.last_sent();
    assert_eq!(sent.len(), 3, "the replaced turn isn't sent: {sent:?}");
    assert!(sent[2].contains("text of b.txt") && !sent[2].contains("text of a.txt"));
    let gone = std::iter::from_fn(|| rx.try_recv().ok()).find_map(|e| match e {
        AppEvent::MessagesRemoved { message_ids, .. } => Some(message_ids),
        _ => None,
    });
    assert_eq!(gone.unwrap().len(), 2);

    // Every answer keeps the name of its own model
    let models: Vec<Option<&str>> = chat.messages.iter().map(|m| m.model_id.as_deref()).collect();
    assert_eq!(models, [None, Some("small"), None, Some("large")]);
    assert!(chat.messages.iter().all(|m| (m.role == "user") == m.outcome.is_none()));

    // Only the last message, and only the user's own
    for (message, why) in [(0, "gone on since"), (3, "no longer in this chat")] {
        let mut req = ask(Some(&id), "small", "x");
        req.replaces = Some(chat.messages[message].id.clone());
        let engine: Arc<dyn InferenceProvider> = r.engine.clone();
        let refused = r.runner.start_turn(engine, req, 4096).await;
        assert!(refused.err().unwrap().to_string().contains(why));
    }
    assert_eq!(read(&r.detail(&id).await), read(&chat), "a refusal changes nothing");
    assert_eq!(r.detail(&id).await.chat.model_id, "large");
}

#[tokio::test]
async fn an_answer_is_not_lost_when_its_retry_never_starts() {
    let r = rig().await;
    let chat = r.turn(ask(None, "small", "question")).await;
    let id = chat.chat.id.clone();
    let retry = |of: &MessageRecord, model: &str| {
        let mut req = ask(Some(&id), model, "question");
        req.replaces = Some(of.id.clone());
        req
    };

    let chat = r.failed_turn(retry(&chat.messages[0], "too-large")).await;
    assert_eq!(
        read(&chat),
        ["question", "answer 1", "question", "**Error:** not enough memory"]
    );
    assert_eq!(chat.messages[3].outcome.as_deref(), Some("failed"));

    // Stopped before the first word: still there
    r.engine.release.forget_permits(100);
    let engine: Arc<dyn InferenceProvider> = r.engine.clone();
    let (run, _done) =
        r.runner.start_turn(engine, retry(&chat.messages[2], "small"), 4096).await.unwrap();
    while r.engine.sent.lock().unwrap().len() < 2 {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(r.runner.cancel_run(&id, CancelledBy::User).await);
    r.runner.wait_for_job(&run.job_id, Duration::from_secs(5)).await.unwrap();
    let chat = r.detail(&id).await;
    assert_eq!(chat.messages.len(), 6);
    assert_eq!(chat.messages[5].outcome.as_deref(), Some("cancelled"));

    // The first retry that answers clears away every attempt before it
    r.engine.release.add_permits(1);
    let chat = r.turn(retry(&chat.messages[4], "small")).await;
    assert_eq!(read(&chat), ["question", "answer 3"]);
    assert_eq!(r.last_sent(), ["question"]);
}

async fn sql(db: &Path, statements: &[&str]) {
    let url = format!("sqlite://{}?mode=rwc", db.display());
    let mut conn = sqlx::SqliteConnection::connect(&url).await.unwrap();
    for statement in statements {
        sqlx::query(statement).execute(&mut conn).await.unwrap();
    }
    conn.close().await.unwrap();
}

#[tokio::test]
async fn answers_from_older_versions_have_no_model_and_interrupted_ones_failed() {
    let dir = tmp();
    let path = dir.join("g.db");
    drop(Database::connect(&path).await.unwrap());
    // Back to version 4, with one finished chat and one that was running when the app stopped
    sql(&path, &[
        "ALTER TABLE messages DROP COLUMN model_id",
        "ALTER TABLE messages DROP COLUMN outcome",
        "PRAGMA user_version = 4",
        "INSERT INTO chats (id, title, origin, model_id, status, created_at, updated_at) VALUES
            ('done', 't', 'me', 'm', 'completed', '1', '1'), ('cut', 't', 'me', 'm', 'streaming', '1', '1')",
        "INSERT INTO messages (id, chat_id, role, created_at) VALUES
            ('p1', 'done', 'user', '1'), ('a1', 'done', 'assistant', '2'),
            ('p2', 'cut', 'user', '1'), ('a2', 'cut', 'assistant', '2')",
    ])
    .await;
    let db = Database::connect(&path).await.unwrap();
    assert_eq!(db.reconcile_stale_statuses().await.unwrap(), 1);
    for (chat, outcome) in [("done", None), ("cut", Some("failed"))] {
        let detail = db.get_chat_detail(chat).await.unwrap().unwrap();
        assert_eq!(detail.messages.len(), 2);
        assert_eq!(detail.messages[0].outcome, None);
        assert_eq!(detail.messages[1].outcome.as_deref(), outcome);
        assert_eq!(detail.messages[1].model_id, None);
    }
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn speaking_is_turned_off_once_and_then_stays_as_the_user_sets_it() {
    let dir = tmp();
    let path = dir.join("config.json");
    let mut old = serde_json::to_value(AppConfig {
        voice_shortcut: "Control+Alt+V".into(),
        ..Default::default()
    })
    .unwrap();
    old["voice_announce_orchestrator"] = json!(true);
    for field in ["settings_version", "summon_shortcut", "menu_bar_icon"] {
        assert!(old.as_object_mut().unwrap().remove(field).is_some());
    }
    std::fs::write(&path, old.to_string()).unwrap();
    let mut cfg = AppConfig::load_or_create_at(&path).unwrap();
    assert!(!cfg.voice_announce_orchestrator && cfg.menu_bar_icon);
    assert_eq!((cfg.voice_shortcut.as_str(), cfg.summon_shortcut.as_str()), ("Control+Alt+V", "Control+Alt+G"));

    cfg.voice_announce_orchestrator = true;
    cfg.save_to(&path).unwrap();
    assert!(AppConfig::load_or_create_at(&path).unwrap().voice_announce_orchestrator);

    // A damaged old file is upgraded too
    old["mcp_port"] = json!("a lot");
    std::fs::write(&path, old.to_string()).unwrap();
    let cfg = AppConfig::load_or_create_at(&path).unwrap();
    assert!(!cfg.voice_announce_orchestrator && cfg.voice_shortcut == "Control+Alt+V");
    let _ = std::fs::remove_dir_all(dir);
}
