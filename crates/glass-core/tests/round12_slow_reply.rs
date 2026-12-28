//! A slow reply from LM Studio must not end the answers that run on it. In a file of its own, because
//! it sets the path of a pretend `lms` for the whole process.
use glass_core::config::{AppConfig, ProviderMode};
use glass_core::lifecycle::LifecycleManager;
use serde_json::json;
use std::os::unix::fs::PermissionsExt;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

#[tokio::test(flavor = "multi_thread")]
async fn a_slow_reply_does_not_restart_the_server() {
    let dir = std::env::temp_dir().join(format!("glassroom_r12_{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let (lms, log, up) = (dir.join("lms"), dir.join("log"), dir.join("up"));
    // Says "running" once it was started, as the real one does
    let script = format!(
        "#!/bin/sh\necho \"$@\" >> '{log}'\n[ \"$2\" = start ] && touch '{up}'\nif [ \"$2\" = status ]; then if [ -f '{up}' ]; then echo '{{\"running\":true,\"port\":PORT,\"status\":\"running\"}}'; else echo '{{\"running\":false,\"status\":\"not-running\"}}'; fi; fi\nexit 0\n",
        log = log.display(), up = up.display()
    );
    let spare = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = spare.local_addr().unwrap();
    drop(spare);
    std::fs::write(&lms, script.replace("PORT", &addr.port().to_string())).unwrap();
    std::fs::set_permissions(&lms, std::fs::Permissions::from_mode(0o755)).unwrap();
    unsafe { std::env::set_var("GLASSROOM_LMS_PATH", &lms) };

    let delay = Arc::new(AtomicU64::new(0));
    let (d, seen) = (Arc::clone(&delay), up.clone());
    tokio::spawn(async move {
        while !seen.exists() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let app = axum::Router::new().route("/api/v1/models", axum::routing::get(move || {
            let wait = d.load(Ordering::SeqCst);
            async move {
                tokio::time::sleep(Duration::from_millis(wait)).await;
                axum::Json(json!({"models": []}))
            }
        }));
        axum::serve(tokio::net::TcpListener::bind(addr).await.unwrap(), app).await.unwrap();
    });
    let cfg = AppConfig { provider_mode: ProviderMode::Live, lm_studio_base_url: format!("http://{addr}"), ..Default::default() };
    let life = LifecycleManager::with_start_wait(Duration::from_secs(3));
    let (health, why) = life.ensure_engine_ready(&cfg).await;
    println!("started: {health:?} {why}");
    // Busy, for instance with loading 46 GB: it answers after 1.8 s instead of at once
    delay.store(1800, Ordering::SeqCst);
    life.ensure_engine_ready(&cfg).await;
    let calls = std::fs::read_to_string(&log).unwrap();
    let _ = std::fs::remove_dir_all(dir);
    assert!(!calls.contains("server stop"), "restarted, and every running answer with it:\n{calls}");
}
