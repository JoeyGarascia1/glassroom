//! The chats' file, the memory sum and what the Mac app takes from the engine.
use glass_core::GlassCore;
use glass_core::config::{AppConfig, ProviderMode};
use glass_core::db::{Database, MessageBlockRecord};
use glass_core::events::AppEvent;
use glass_core::menu_bar::MenuBar;
use glass_core::provider::ModelInfo;
use glass_core::telemetry::sample_memory;
use serde_json::json;
use sqlx::Connection;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

const BIG_MAC: &str = "prod_m5max_128gb";

/// A folder that is gone after the test
struct Folder(PathBuf);

impl Folder {
    fn new() -> Self {
        let dir = std::env::temp_dir().join(format!("glassroom_r13_{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn db(&self) -> PathBuf {
        self.0.join("glassroom.db")
    }

    async fn core(&self) -> Arc<GlassCore> {
        GlassCore::with_paths(AppConfig::default(), &self.db()).await.unwrap()
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

// ---- The chats' file

async fn sql(db: &Path, statements: &[&str]) {
    let url = format!("sqlite://{}", db.display());
    let mut conn = sqlx::SqliteConnection::connect(&url).await.unwrap();
    for statement in statements {
        sqlx::query(statement).execute(&mut conn).await.unwrap();
    }
    conn.close().await.unwrap();
}

fn block(id: &str, message: &str, content: &str) -> MessageBlockRecord {
    MessageBlockRecord {
        id: id.into(),
        message_id: message.into(),
        seq_index: 0,
        block_type: "text".into(),
        content: content.into(),
        metadata_json: "{}".into(),
    }
}

/// A chat with one message
async fn chat(db: &Database, id: &str, title: &str, text: &str) {
    db.create_chat(id, title, "me", None, None, "m", "completed").await.unwrap();
    let message = format!("{id}-m");
    db.insert_message(&message, id, "user").await.unwrap();
    db.upsert_block(&block(&format!("{id}-0"), &message, text)).await.unwrap();
}

async fn found(db: &Database, query: &str) -> Vec<String> {
    db.search_chats(query).await.unwrap().into_iter().map(|c| c.id).collect()
}

/// The median time to save one more piece of an answer
async fn save_time(db: &Database, id: &str) -> Duration {
    chat(db, id, "Answer", "").await;
    let mut text = String::new();
    let mut times = Vec::new();
    for _ in 0..15 {
        text.push_str("one more piece of the answer ");
        let started = Instant::now();
        db.upsert_block(&block(&format!("{id}-t"), &format!("{id}-m"), &text)).await.unwrap();
        times.push(started.elapsed());
    }
    times.sort();
    times[times.len() / 2]
}

/// Search tables once made every save read the text of all chats, four times a second.
#[tokio::test]
async fn saving_an_answer_takes_no_longer_with_many_chats() {
    let folder = Folder::new();
    let db = Database::connect(&folder.db()).await.unwrap();
    let empty = save_time(&db, "first").await;
    // 20,000 pieces of text, 20 MB in all
    sql(&folder.db(), &[
        "INSERT INTO chats (id, title, origin, model_id, created_at, updated_at) VALUES ('old', 'Old', 'me', 'm', '2026', '2026')",
        "INSERT INTO messages (id, chat_id, role, created_at) VALUES ('old-m', 'old', 'user', '2026')",
        "INSERT INTO message_blocks (id, message_id, seq_index, block_type, content)
         WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 20000)
         SELECT 'old-' || i, 'old-m', i, 'text', hex(randomblob(500)) FROM n",
    ])
    .await;
    let full = save_time(&db, "second").await;
    db.shutdown().await;
    assert!(full < empty * 4 + Duration::from_millis(4), "{full:?} instead of {empty:?}");
}

/// The window relies on this: what isn't found has no longer text that is.
#[tokio::test]
async fn search_finds_any_part_of_a_word() {
    let folder = Folder::new();
    let db = Database::connect(&folder.db()).await.unwrap();
    chat(&db, "code", "Refactor", "let unfilledGb = loadModelNow(); // error E0425").await;
    chat(&db, "de", "Steuer", "Übersicht der Arbeitszimmerkosten").await;
    chat(&db, "zh", "旅行", "请帮我检查本地模型的内存使用情况").await;
    for (query, id) in [
        ("filled", "code"),
        ("ModelNow", "code"),
        ("0425", "code"),
        ("zimmer", "de"),
        ("arbeitszimmer", "de"),
        ("模型", "zh"),
    ] {
        assert_eq!(found(&db, query).await, [id], "{query}");
    }
    db.shutdown().await;
}

/// Everything that reads the details of a message guards against broken ones, so an upgrade must too.
/// Otherwise one row keeps every chat from opening.
#[tokio::test]
async fn one_broken_row_keeps_nobody_out() {
    let folder = Folder::new();
    let db = Database::connect(&folder.db()).await.unwrap();
    chat(&db, "c", "Budget", "numbers for May").await;
    db.shutdown().await;
    // As the version before this one left it, plus a row that a rescue can leave behind
    sql(&folder.db(), &[
        "DROP INDEX idx_blocks_job_id",
        "INSERT INTO message_blocks (id, message_id, seq_index, block_type, content, metadata_json)
         VALUES ('broken', 'c-m', 1, 'text', 'hello', '{broken')",
        "PRAGMA user_version = 8",
    ])
    .await;
    let db = Database::connect(&folder.db()).await.expect("the chats open");
    assert_eq!(found(&db, "numbers").await, ["c"]);
    assert_eq!(db.get_chat_detail("c").await.unwrap().unwrap().messages[0].blocks.len(), 2);
    // Saving goes on, also next to that row
    db.upsert_block(&block("c-1", "c-m", "figures for June")).await.unwrap();
    assert_eq!(std::fs::read_dir(db.backups_dir()).unwrap().count(), 1, "backed up before");
    db.shutdown().await;
}

// ---- The memory sum

/// A loaded MLX model with 65,536 tokens of context and three jobs at once
fn loaded(id: &str, size_gb: f64, per_token: u32, fixed: u64, pile: u32) -> ModelInfo {
    serde_json::from_value(json!({
        "id": id, "display_name": id, "family": "other", "architecture": "test", "quantization": "4bit",
        "format": "mlx", "size_gb": size_gb, "loaded_vram_gb": size_gb, "max_context_length": 262_144,
        "active_context_length": 65_536, "state": "loaded", "load_progress_pct": 100.0,
        "avg_tok_per_sec": 0.0, "avg_ttft_ms": 0, "total_runs": 0, "ttft_history_ms": [], "tok_history": [],
        "supports_tools": true, "supports_reasoning": true, "instance_ids": [id],
        "kv_bytes_per_token": per_token, "kv_fixed_bytes": fixed, "parallel_jobs": 3,
        "read_bytes_per_token": 0, "pile_bytes_per_token": pile, "layout_known": true,
        "work_bytes": 1_181_116_006u64,
    }))
    .unwrap()
}

/// The pair the 128 GB profile is made for. What the engine leaves behind is counted, and the two
/// still fit beside each other. If this fails, one of them is refused on such a Mac.
#[test]
fn the_planned_pair_fits_with_what_the_engine_leaves_behind() {
    let cfg = AppConfig { active_profile: BIG_MAC.into(), ..Default::default() };
    assert_eq!(cfg.provider_mode, ProviderMode::Mock, "so that this Mac's own memory plays no part");
    let muse = loaded("muse", 16.2, 13_312, 81_788_928, 0);
    let qwen4 = loaded("qwen4-6bit", 42.8, 23_680, 0, 23_040);
    let left_behind = |m: &ModelInfo| {
        let mut without = m.clone();
        without.format = "gguf".into();
        m.kv_cache_gb(65_536) - without.kv_cache_gb(65_536)
    };
    // One full context is 0.8 and 1.4 GB, and the engine keeps about 2.5 old copies of it
    assert!((1.9..2.2).contains(&left_behind(&muse)), "{}", left_behind(&muse));
    assert!((3.4..3.8).contains(&left_behind(&qwen4)), "{}", left_behind(&qwen4));

    let free = sample_memory(&cfg, &[muse, qwen4]).free_for_models_gb;
    assert!((3.0..6.0).contains(&free), "{free} GB of 96 left beside the pair");
}

/// What a fresh or moved settings file turns into on another Mac
#[test]
fn a_new_mac_gets_its_own_profile_and_keeps_what_was_chosen() {
    let mut saved = AppConfig {
        detected_host_gb: Some(8.0),
        provider_mode: ProviderMode::Live,
        mcp_port: 9555,
        agent_folders: vec!["/Users/me/work".into()],
        ..Default::default()
    };
    saved.profiles.get_mut(BIG_MAC).unwrap().metal_budget_gb = 90.0;

    let mut big = saved.clone();
    assert!(big.adopt_host(128.0, true));
    let p = big.current_profile();
    assert_eq!(big.active_profile, BIG_MAC);
    assert_eq!(
        (p.max_concurrent_models, p.max_concurrent_streams, p.default_context_length),
        (2, 3, 65_536)
    );
    assert_eq!(p.metal_budget_gb, 90.0, "chosen by the user");
    assert_eq!((big.mcp_port, big.agent_folders.len()), (9555, 1));
    assert!(!big.adopt_host(128.0, true), "only once");

    let mut middle = saved.clone();
    assert!(middle.adopt_host(64.0, true));
    assert_eq!(middle.active_profile, "auto_host");
    let p = middle.current_profile();
    assert_eq!((p.max_concurrent_models, p.default_context_length), (2, 32_768));

    // A file from before the Mac's memory was written down
    saved.detected_host_gb = None;
    assert!(saved.adopt_host(128.0, true));
    assert_eq!(saved.active_profile, BIG_MAC);
}

// ---- What the Mac app takes from the engine

/// Claude or a second start can ask for the window many times in a row. That is one request, and
/// the next one must still be heard.
#[tokio::test]
async fn the_window_still_comes_forward_after_a_burst_of_requests() {
    let folder = Folder::new();
    let core = folder.core().await;
    for _ in 0..50 {
        core.request_focus();
    }
    let wait = Duration::from_millis(200);
    tokio::time::timeout(wait, core.focus_requested()).await.expect("the burst was heard");
    assert!(tokio::time::timeout(wait, core.focus_requested()).await.is_err(), "once is enough");
    core.request_focus();
    tokio::time::timeout(wait, core.focus_requested()).await.expect("so was the next one");
}

/// Who may bring the window to the front
#[tokio::test]
async fn a_web_page_cannot_open_the_window() {
    let folder = Folder::new();
    let core = folder.core().await;
    let url = core.start_mcp(0).await.unwrap().replace("/mcp", "/app/focus");
    let client = reqwest::Client::new();
    for (origin, heard) in [(None, true), (Some("https://example.com"), false)] {
        let mut ask = client.post(&url);
        if let Some(origin) = origin {
            ask = ask.header("Origin", origin);
        }
        let got = ask.send().await.unwrap().status().is_success();
        assert_eq!(got, heard, "{origin:?}");
    }
}

#[test]
fn a_tenth_of_a_gb_does_not_rebuild_the_menu() {
    let mut bar = MenuBar::default();
    let mut snap = sample_memory(&AppConfig::default(), &[]);
    let mut show = |free: f64| {
        snap.free_for_models_gb = free;
        bar.apply(&AppEvent::MemoryUpdated(snap.clone()), true);
        bar.view()
    };
    let first = show(60.45);
    for free in [60.55, 60.45, 60.6, 60.3] {
        assert!(show(free) == first, "{free}");
    }
    assert!(show(58.2) != first, "a real change is shown");
}

/// The window, the menu bar and the engine each change settings. Nobody may undo what the others
/// did, so a change holds only what is new.
#[tokio::test]
async fn a_change_in_the_settings_leaves_the_others_alone() {
    let folder = Folder::new();
    let core = folder.core().await;
    core.change_config(json!({"always_on_top": true})).await.unwrap();
    core.change_config(json!({"voice_announce_orchestrator": true})).await.unwrap();
    let cfg = core.config.read().await.clone();
    assert!(cfg.always_on_top && cfg.voice_announce_orchestrator);

    let saved = std::fs::read_to_string(folder.0.join("config.json")).unwrap();
    let saved: serde_json::Value = serde_json::from_str(&saved).unwrap();
    assert_eq!((&saved["always_on_top"], &saved["voice_announce_orchestrator"]), (&json!(true), &json!(true)));

    // A name that doesn't exist or a value of the wrong kind changes nothing
    for wrong in [json!({"allways_on_top": false}), json!({"mcp_port": "x"}), json!([1])] {
        assert!(core.change_config(wrong.clone()).await.is_err(), "{wrong}");
    }
    assert!(core.config.read().await.always_on_top);
}
