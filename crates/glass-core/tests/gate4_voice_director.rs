use glass_core::config::AppConfig;
use glass_core::events::AppEvent;
use glass_core::runner::StartTurnRequest;
use glass_core::GlassCore;
use std::sync::Arc;

#[tokio::test]
async fn gate4_voice_director_cockpit_awareness_spawn_and_qa_promotion() {
    let tmp_dir = std::env::temp_dir().join(format!("glassroom_gate4_{}", uuid::Uuid::new_v4()));
    let db_path = tmp_dir.join("glassroom.db");
    let mut cfg = AppConfig::default();
    cfg.active_profile = "prod_m5max_128gb".to_string();
    if let Some(p) = cfg.profiles.get_mut("prod_m5max_128gb") {
        p.max_concurrent_models = 3;
        p.max_concurrent_streams = 4;
        p.metal_budget_gb = 192.0;
    }
    let core = GlassCore::with_options(cfg, &db_path, false)
        .await
        .expect("init glass-core");

    let mut rx = core.events.subscribe();

    // 1. Start a manual chat AND a delegated Neon task concurrently
    let (_manual, done_manual) = core
        .start_chat_turn(StartTurnRequest {
            chat_id: None,
            title: Some("Manual Local Shader Review".to_string()),
            origin: "me".to_string(),
            sender_label: None,
            model_id: "gemma-4-12b-mlx".to_string(),
            prompt: "Inspect Metal shader memory alignment".to_string(),
            context: None,
            folder_id: Some("coding".to_string()),
            tools_enabled: false,
            simulate_error: false,
            ..Default::default()
        })
        .await
        .expect("manual run");

    let (_neon, done_neon) = core
        .start_chat_turn(StartTurnRequest {
            chat_id: None,
            title: Some("Neon Rust Refactor".to_string()),
            origin: "neon".to_string(),
            sender_label: Some("Neon 4 High".to_string()),
            model_id: "mistral-5-nano-mlx".to_string(),
            prompt: "Refactor event bus batching".to_string(),
            context: Some("Delegated from Antigravity".to_string()),
            folder_id: Some("orchestrator".to_string()),
            tools_enabled: true,
            simulate_error: false,
            ..Default::default()
        })
        .await
        .expect("neon run");

    // Allow observer task to ingest OrchestratorRequestReceived
    tokio::time::sleep(std::time::Duration::from_millis(80)).await;

    // 2. Ask Voice Director "What's running right now?"
    let status_reply = core
        .voice
        .handle_directive(Arc::clone(&core), "What's running right now?".to_string())
        .await
        .expect("status brief");
    assert_eq!(status_reply.kind, "status_brief");
    assert!(
        status_reply.reply.contains("2 active streams"),
        "expected 2 active streams in brief: {}",
        status_reply.reply
    );
    assert!(status_reply.reply.contains("Neon"), "expected Neon in brief");

    // 3. Autonomous Voice Chat Spawning (auto-requests split since runs are active!)
    let spawn_reply = core
        .voice
        .handle_directive(
            Arc::clone(&core),
            "Start a new coding chat with Qwen4 to write unit tests".to_string(),
        )
        .await
        .expect("voice spawn");
    assert_eq!(spawn_reply.kind, "spawn_chat");
    assert_eq!(spawn_reply.model_id.as_deref(), Some("qwen4-35b-a3b-fp8"));
    assert!(spawn_reply.open_in_split, "expected open_in_split while busy");
    assert!(spawn_reply.spawned_chat_id.is_some());

    // 4. Quick Research Q&A + 1-click Promote to Full Chat
    let qa = core
        .voice
        .handle_directive(
            Arc::clone(&core),
            "Why does SQLite WAL mode improve concurrent readers?".to_string(),
        )
        .await
        .expect("quick qa");
    assert_eq!(qa.kind, "quick_qa");
    assert!(qa.promotable);
    assert!(!qa.reply.is_empty());

    let promoted = core
        .voice
        .promote_qa_to_chat(&core, &qa.id)
        .await
        .expect("promote qa");
    assert_eq!(promoted.origin, "voice");

    // 5. Wait for Neon & manual runs to finish and confirm completion announcement recorded
    let _ = tokio::join!(done_manual, done_neon);
    tokio::time::sleep(std::time::Duration::from_millis(120)).await;

    let snap = core.voice.snapshot(&core).await;
    let announcements: Vec<&str> = snap
        .interactions
        .iter()
        .filter(|i| i.kind == "announcement")
        .map(|i| i.reply.as_str())
        .collect();
    assert!(
        announcements
            .iter()
            .any(|a| a.contains("Incoming task from Neon")),
        "missing arrival announcement: {announcements:?}"
    );
    assert!(
        announcements
            .iter()
            .any(|a| a.contains("Sending back to Neon")),
        "missing completion announcement: {announcements:?}"
    );

    // Confirm VoiceChatSpawned event fired
    let mut saw_spawn_evt = false;
    while let Ok(evt) = rx.try_recv() {
        if let AppEvent::VoiceChatSpawned { open_in_split, .. } = evt {
            assert!(open_in_split);
            saw_spawn_evt = true;
        }
    }
    assert!(saw_spawn_evt, "expected VoiceChatSpawned event");

    // 6. Clean graceful teardown (stops voice OS threads + WAL checkpoint)
    core.shutdown().await;
    let _ = std::fs::remove_dir_all(&tmp_dir);
}
