use glass_core::db::Database;
use glass_core::events::{AppEvent, EventBus};
use glass_core::provider::mock::MockEngineProvider;
use glass_core::runner::{StartTurnRequest, StreamRunner};
use std::sync::Arc;

#[tokio::test]
async fn gate2_concurrent_dual_streams_and_wal_persistence() {
    let tmp_dir = std::env::temp_dir().join(format!("glassroom_gate2_{}", uuid::Uuid::new_v4()));
    let db_path = tmp_dir.join("glassroom.db");

    let db = Arc::new(Database::connect(&db_path).await.expect("connect sqlite wal"));
    let events = EventBus::new(512);
    let mut rx = events.subscribe();
    let runner = StreamRunner::new(Arc::clone(&db), events.clone(), 4);
    let provider = Arc::new(MockEngineProvider::new());

    // Fire two simultaneous runs: manual user chat + frontier Neon delegation
    let (turn_me, done_me) = runner
        .start_turn(
            provider.clone(),
            StartTurnRequest {
                chat_id: None,
                title: Some("Manual Dual-Split Test".to_string()),
                origin: "me".to_string(),
                sender_label: None,
                model_id: "gemma-4-12b-mlx".to_string(),
                prompt: "Review Liquid Glass spring physics".to_string(),
                context: None,
                folder_id: Some("coding".to_string()),
                tools_enabled: true,
                simulate_error: false,
                ..Default::default()
            },
            8192,
        )
        .await
        .expect("start me turn");

    let (turn_neon, done_neon) = runner
        .start_turn(
            provider.clone(),
            StartTurnRequest {
                chat_id: None,
                title: Some("Neon Delegated Audit".to_string()),
                origin: "neon".to_string(),
                sender_label: Some("Neon 4 High".to_string()),
                model_id: "mistral-5-nano-mlx".to_string(),
                prompt: "Audit broadcast event bus backpressure".to_string(),
                context: Some("Via MCP".to_string()),
                folder_id: Some("orchestrator".to_string()),
                tools_enabled: true,
                simulate_error: false,
                ..Default::default()
            },
            8192,
        )
        .await
        .expect("start neon turn");

    // Confirm both runs are simultaneously active
    let active = runner.active_runs().await;
    assert_eq!(active.len(), 2, "expected 2 concurrent active runs");

    // Await both completions concurrently
    let (res_me, res_neon) = tokio::join!(done_me, done_neon);
    let out_me = res_me.expect("me done");
    let out_neon = res_neon.expect("neon done");

    assert_eq!(out_me.status, "completed");
    assert_eq!(out_neon.status, "completed");
    assert!(!out_me.thought_text.is_empty());
    assert!(!out_me.output_text.is_empty());
    assert!(!out_neon.thought_text.is_empty());
    assert!(!out_neon.output_text.is_empty());
    assert!(out_me.stats.is_some());
    assert!(out_neon.stats.is_some());

    // Confirm orchestrator events fired on the broadcast bus
    let mut saw_orch_recv = false;
    let mut saw_orch_done = false;
    while let Ok(evt) = rx.try_recv() {
        match evt {
            AppEvent::OrchestratorRequestReceived { caller, .. } if caller == "neon" => {
                saw_orch_recv = true;
            }
            AppEvent::OrchestratorRequestCompleted { caller, .. } if caller == "neon" => {
                saw_orch_done = true;
            }
            _ => {}
        }
    }
    assert!(saw_orch_recv, "expected OrchestratorRequestReceived");
    assert!(saw_orch_done, "expected OrchestratorRequestCompleted");

    // Persist UI state, run WAL checkpoint truncate & close DB (simulating app quit)
    db.set_ui_state("splitMode", &serde_json::json!(true))
        .await
        .expect("save ui_state");
    db.shutdown().await;

    // Reopen SQLite DB from disk (simulating app relaunch)
    let reopened = Database::connect(&db_path)
        .await
        .expect("reopen sqlite wal");
    let chats = reopened.list_chats().await.expect("list persisted chats");
    assert_eq!(chats.len(), 2);
    assert!(chats.iter().any(|c| c.id == turn_me.chat.id && c.origin == "me"));
    assert!(chats.iter().any(|c| c.id == turn_neon.chat.id && c.origin == "neon"));

    let detail_neon = reopened
        .get_chat_detail(&turn_neon.chat.id)
        .await
        .expect("detail")
        .expect("neon chat exists");
    let assistant_msg = detail_neon
        .messages
        .iter()
        .find(|m| m.role == "assistant")
        .expect("assistant msg");
    let types: Vec<&str> = assistant_msg
        .blocks
        .iter()
        .map(|b| b.block_type.as_str())
        .collect();
    assert!(types.contains(&"thought"), "missing thought block: {types:?}");
    assert!(types.contains(&"tool_call"), "missing tool_call block: {types:?}");
    assert!(types.contains(&"tool_result"), "missing tool_result block: {types:?}");
    assert!(types.contains(&"text"), "missing text block: {types:?}");

    let ui = reopened.get_all_ui_state().await.expect("ui_state");
    assert_eq!(ui.get("splitMode"), Some(&serde_json::json!(true)));

    let telemetry = reopened.get_all_model_telemetry().await.expect("telemetry");
    assert!(telemetry.contains_key("gemma-4-12b-mlx"));
    assert!(telemetry.contains_key("mistral-5-nano-mlx"));

    reopened.shutdown().await;
    let _ = std::fs::remove_dir_all(&tmp_dir);
}
