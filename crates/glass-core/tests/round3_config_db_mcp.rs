//! Config that survives upgrades and a new Mac, the 'agent' origin migration, chat paging and
//! search, and the MCP interface a frontier client sees.
use glass_core::GlassCore;
use glass_core::config::{AppConfig, ProviderMode};
use glass_core::db::{Database, MessageBlockRecord};
use glass_core::provider::ModelState;
use serde_json::{Value, json};
use std::path::PathBuf;
use std::sync::Arc;

fn tmp(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("glassroom_{name}_{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn moving_to_a_bigger_mac_switches_profile_and_goes_live() {
    // The config saved on the 8 GB dev machine, carried over by Migration Assistant
    let mut cfg = AppConfig::default();
    assert!(cfg.adopt_host(8.0, false), "first run records the machine");
    assert_eq!(
        (cfg.provider_mode, cfg.active_profile.as_str()),
        (ProviderMode::Mock, "dev_m1_8gb")
    );
    cfg.mcp_port = 9555;
    assert!(cfg.adopt_host(128.0, true));
    assert_eq!(
        (cfg.provider_mode, cfg.active_profile.as_str()),
        (ProviderMode::Live, "prod_m5max_128gb")
    );
    assert_eq!(cfg.current_profile().metal_budget_gb, 96.0);
    assert_eq!(cfg.mcp_port, 9555, "other settings are kept");
    // On the same Mac the user's own choice stands
    cfg.provider_mode = ProviderMode::Mock;
    assert!(!cfg.adopt_host(128.0, true));
    assert_eq!(cfg.provider_mode, ProviderMode::Mock);

    cfg.apply_host(48.0, true);
    assert_eq!(cfg.active_profile, "auto_host");
    assert!((30.0..40.0).contains(&cfg.current_profile().metal_budget_gb));
}

#[test]
fn old_or_partly_invalid_config_files_keep_what_they_can() {
    let dir = tmp("cfg");
    let path = dir.join("config.json");
    // A file from before this version, with fields missing
    std::fs::write(
        &path,
        r#"{"provider_mode":"mock","close_action":"quit","mcp_port":8000}"#,
    )
    .unwrap();
    let cfg = AppConfig::load_or_create_at(&path).unwrap();
    assert_eq!(
        (cfg.provider_mode, cfg.mcp_port),
        (ProviderMode::Mock, 8000)
    );
    assert!(cfg.detected_host_gb.is_some());
    // One bad value doesn't cost the others
    std::fs::write(
        &path,
        r#"{"mcp_port":"oops","always_on_top":true,"lm_studio_base_url":"http://127.0.0.1:4321"}"#,
    )
    .unwrap();
    let cfg = AppConfig::load_or_create_at(&path).unwrap();
    assert_eq!((cfg.mcp_port, cfg.always_on_top), (8420, true));
    assert_eq!(cfg.lm_studio_base_url, "http://127.0.0.1:4321");
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn upgrading_the_database_keeps_every_message() {
    upgrade_from(2, "'me', 'voice', 'neon', 'claude'").await;
    upgrade_from(3, "'me', 'voice', 'neon', 'claude', 'agent'").await;
}

async fn upgrade_from(version: u32, origins: &str) {
    let dir = tmp("mig");
    let path = dir.join("g.db");
    let db = Database::connect(&path).await.unwrap();
    db.shutdown().await;
    {
        // Put the older table back, with a chat and a message in it
        let pool = sqlx::SqlitePool::connect(&format!("sqlite://{}", path.display()))
            .await
            .unwrap();
        let mut c = pool.acquire().await.unwrap();
        for stmt in [
            "PRAGMA foreign_keys = OFF",
            "DROP TABLE chats",
            &format!("CREATE TABLE chats (id TEXT PRIMARY KEY NOT NULL, title TEXT NOT NULL, origin TEXT NOT NULL CHECK (origin IN ({origins})), sender_label TEXT, folder_id TEXT, model_id TEXT NOT NULL, lm_response_id TEXT, status TEXT NOT NULL DEFAULT 'idle' CHECK (status IN ('idle', 'loading', 'thinking', 'tool_running', 'streaming', 'completed', 'failed', 'cancelled')), created_at TEXT NOT NULL, updated_at TEXT NOT NULL)"),
            "INSERT INTO chats VALUES ('c1','Old','neon','Neon 4 High',NULL,'m',NULL,'completed','2026-01-01','2026-01-01')",
            "INSERT INTO messages (id, chat_id, role, created_at) VALUES ('m1','c1','user','2026-01-01')",
            "INSERT INTO message_blocks VALUES ('b1','m1',0,'text','hello','{}')",
            &format!("PRAGMA user_version = {version}"),
        ] {
            sqlx::query(stmt).execute(&mut *c).await.unwrap();
        }
        drop(c);
        pool.close().await;
    }
    let db = Database::connect(&path).await.unwrap();
    let old = db.get_chat_detail("c1").await.unwrap().unwrap();
    assert_eq!(old.messages[0].blocks[0].content, "hello");
    db.create_chat(
        "c2",
        "Codex",
        "agent",
        Some("codex"),
        None,
        "m",
        "queued",
    )
    .await
    .unwrap();
    // A job that was waiting when the app closed won't start any more
    assert_eq!(db.reconcile_stale_statuses().await.unwrap(), 1);
    // Foreign keys are back on: deleting a chat removes its messages
    db.delete_chat("c1").await.unwrap();
    assert!(db.search_chats("hello").await.unwrap().is_empty());
    db.shutdown().await;
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn older_chats_stay_reachable() {
    let dir = tmp("page");
    let db = Database::connect(&dir.join("g.db")).await.unwrap();
    for i in 0..205 {
        db.create_chat(
            &format!("c{i}"),
            &format!("Chat {i}"),
            "me",
            None,
            None,
            "m",
            "completed",
        )
        .await
        .unwrap();
    }
    db.insert_message("m", "c0", "user").await.unwrap();
    db.upsert_block(&MessageBlockRecord {
        id: "b".into(),
        message_id: "m".into(),
        seq_index: 0,
        block_type: "text".into(),
        content: "the 100% needle".into(),
        metadata_json: "{}".into(),
    })
    .await
    .unwrap();
    assert_eq!(db.list_chats().await.unwrap().len(), 200);
    assert_eq!(db.list_chats_page(200).await.unwrap().len(), 5);
    let hits = db.search_chats("100% NEEDLE").await.unwrap();
    assert_eq!(
        hits.iter().map(|c| c.id.as_str()).collect::<Vec<_>>(),
        ["c0"]
    );
    assert!(
        db.search_chats("100_ needle").await.unwrap().is_empty(),
        "wildcards are literal"
    );
    db.shutdown().await;
    let _ = std::fs::remove_dir_all(&dir);
}

struct Mcp {
    http: reqwest::Client,
    url: String,
    session: String,
    init: Value,
}

fn body(raw: &str) -> Value {
    let line = raw
        .lines()
        .filter_map(|l| l.strip_prefix("data:"))
        .find(|d| d.trim().starts_with('{'));
    serde_json::from_str(line.unwrap_or(raw).trim()).unwrap_or_else(|e| panic!("{e}: {raw}"))
}

impl Mcp {
    async fn connect(url: &str, client: &str) -> Self {
        let http = reqwest::Client::new();
        let r = http.post(url).header("Accept", "application/json, text/event-stream")
            .json(&json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{
                "protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":client,"version":"1"}}}))
            .send().await.unwrap();
        let session = r.headers()["mcp-session-id"].to_str().unwrap().to_string();
        let init = body(&r.text().await.unwrap());
        http.post(url)
            .header("Accept", "application/json, text/event-stream")
            .header("mcp-session-id", &session)
            .json(&json!({"jsonrpc":"2.0","method":"notifications/initialized"}))
            .send()
            .await
            .unwrap();
        Self {
            http,
            url: url.into(),
            session,
            init,
        }
    }
    async fn rpc(&self, method: &str, params: Value) -> Value {
        let r = self
            .http
            .post(&self.url)
            .header("Accept", "application/json, text/event-stream")
            .header("mcp-session-id", &self.session)
            .json(&json!({"jsonrpc":"2.0","id":2,"method":method,"params":params}))
            .send()
            .await
            .unwrap();
        body(&r.text().await.unwrap())["result"].clone()
    }
    /// Returns (is_error, payload)
    async fn call(&self, tool: &str, args: Value) -> (bool, Value) {
        let r = self
            .rpc("tools/call", json!({"name":tool,"arguments":args}))
            .await;
        let text = r["content"][0]["text"]
            .as_str()
            .unwrap_or_else(|| panic!("{tool}: {r}"));
        (
            r["isError"].as_bool().unwrap_or(false),
            serde_json::from_str(text).unwrap(),
        )
    }
}

#[tokio::test]
async fn mcp_interface_for_a_frontier_client() {
    let dir = tmp("mcp");
    let core: Arc<GlassCore> = GlassCore::with_paths(AppConfig::default(), &dir.join("g.db"))
        .await
        .unwrap();
    let url = core.start_mcp(0).await.unwrap();
    let codex = Mcp::connect(&url, "codex-mcp-client").await;

    assert_eq!(codex.init["result"]["serverInfo"]["name"], "glassroom");
    assert!(
        codex.init["result"]["instructions"]
            .as_str()
            .unwrap()
            .contains("start_local_job")
    );
    let tools = codex.rpc("tools/list", json!({})).await["tools"]
        .as_array()
        .unwrap()
        .clone();
    let mut names: Vec<&str> = tools.iter().map(|t| t["name"].as_str().unwrap()).collect();
    names.sort();
    assert_eq!(
        names,
        [
            "cancel_local_job",
            "delegate_local_task",
            "get_active_runs",
            "get_local_job_status",
            "list_local_models",
            "start_local_job",
            "unload_local_model"
        ]
    );
    for t in &tools {
        assert!(
            t["annotations"]["readOnlyHint"].is_boolean(),
            "{} has no annotations",
            t["name"]
        );
    }
    let raw = serde_json::to_string(&tools).unwrap();
    for mock_id in ["mistral-5-nano", "qwen4-35b", "gemma-4-12b"] {
        assert!(
            !raw.contains(mock_id),
            "tool descriptions mention the mock model {mock_id}"
        );
    }

    // An unknown model is refused with the real choices, and leaves no chat behind
    let (err, out) = codex
        .call("start_local_job", json!({"task":"x","model":"gpt-99"}))
        .await;
    assert!(
        err && out["error"].as_str().unwrap().contains("gemma-4-12b-mlx"),
        "{out}"
    );
    assert!(core.list_chats().await.unwrap().is_empty());

    // No model and no caller: uses the loaded model, attributed to the connected client
    let (err, out) = codex
        .call("delegate_local_task", json!({"task":"First question"}))
        .await;
    assert!(!err, "{out}");
    assert_eq!(out["model"], "mistral-5-nano-mlx");
    let chat_id = out["chat_id"].as_str().unwrap().to_string();
    let chat = core.get_chat_detail(&chat_id).await.unwrap().unwrap();
    assert_eq!(
        (chat.chat.origin.as_str(), chat.chat.sender_label.as_deref()),
        ("agent", Some("codex-mcp-client"))
    );
    assert_eq!(chat.messages[0].role, "orchestrator");

    // A follow-up continues the same chat; cancelling it works
    let (_, out) = codex
        .call(
            "start_local_job",
            json!({"task":"Second question","chat_id":chat_id}),
        )
        .await;
    assert_eq!(out["chat_id"], json!(chat_id));
    let job = out["job_id"].clone();
    let (err, out) = codex
        .call("unload_local_model", json!({"model":"mistral-5-nano-mlx"}))
        .await;
    assert!(
        err && out["error"].as_str().unwrap().contains("in use"),
        "{out}"
    );
    let (_, out) = codex.call("cancel_local_job", json!({"job_id":job})).await;
    assert_eq!(out["cancelled"], true);
    let mut phase = Value::Null;
    for _ in 0..40 {
        phase = codex
            .call("get_local_job_status", json!({"job_id":job}))
            .await
            .1["status"]
            .clone();
        if phase == "cancelled" {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    assert_eq!(phase, "cancelled");
    assert_eq!(
        core.get_chat_detail(&chat_id)
            .await
            .unwrap()
            .unwrap()
            .messages
            .len(),
        4
    );
    let (err, _) = codex
        .call("unload_local_model", json!({"model":"mistral-5-nano-mlx"}))
        .await;
    assert!(!err);
    let models = core.list_models().await.unwrap();
    assert_eq!(
        models
            .iter()
            .find(|m| m.id == "mistral-5-nano-mlx")
            .unwrap()
            .state,
        ModelState::Unloaded
    );

    // The user's own chats can't be read or stopped by an agent
    let mine = glass_core::runner::StartTurnRequest {
        chat_id: None,
        title: Some("Private".into()),
        origin: "me".into(),
        sender_label: None,
        model_id: "gemma-4-12b-mlx".into(),
        prompt: "secret".into(),
        context: None,
        folder_id: None,
        tools_enabled: false,
        simulate_error: false,
        ..Default::default()
    };
    let (run, done) = core.start_chat_turn(mine).await.unwrap();
    let (_, out) = codex.call("get_active_runs", json!({})).await;
    assert_eq!(out["active_count"], 1);
    assert!(
        !out.to_string().contains("Private") && !out.to_string().contains(&run.job_id),
        "{out}"
    );
    for (tool, args) in [
        ("cancel_local_job", json!({"job_id": run.job_id})),
        ("get_local_job_status", json!({"job_id": run.job_id})),
        (
            "start_local_job",
            json!({"task":"summarize","chat_id": run.chat.id}),
        ),
    ] {
        assert!(
            codex.call(tool, args).await.0,
            "{tool} reached a private chat"
        );
    }
    assert_eq!(done.await.unwrap().status, "completed");

    // Requests that don't come from this Mac are refused; IPv6 loopback is this Mac
    for (host, want) in [("evil.com", 403), ("[::1]:8420", 200)] {
        let r = codex
            .http
            .get(url.replace("/mcp", "/health"))
            .header("Host", host)
            .send()
            .await
            .unwrap();
        assert_eq!(r.status().as_u16(), want, "{host}");
    }
    core.shutdown().await;
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn a_saved_mute_applies_before_the_window_opens() {
    let dir = tmp("mute");
    let path = dir.join("g.db");
    let db = Database::connect(&path).await.unwrap();
    db.set_ui_state("voiceMuted", &json!(true)).await.unwrap();
    db.shutdown().await;
    let core = GlassCore::with_paths(AppConfig::default(), &path)
        .await
        .unwrap();
    assert!(core.voice.snapshot(&core).await.muted);
    core.shutdown().await;
    let _ = std::fs::remove_dir_all(&dir);
}
