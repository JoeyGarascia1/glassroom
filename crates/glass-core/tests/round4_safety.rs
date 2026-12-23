//! Round 4 audit: the settings file, git folders that try to run programs, and which LM Studio
//! processes GLASSROOM may stop.
use glass_core::GlassCore;
use glass_core::config::{AppConfig, ProviderMode, host_memory_gb};
use glass_core::diff::{TrustedRepos, inspect_workspace_diff, inspect_workspace_info_fast};
use glass_core::events::EngineHealth;
use glass_core::lifecycle::LifecycleManager;
use serde_json::json;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

fn temp(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("glassroom_{name}_{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// A11: one bad value costs that value, not the whole file.
#[test]
fn a_damaged_settings_file_keeps_everything_readable() {
    let dir = temp("cfg");
    let path = dir.join("config.json");
    let mut cfg = AppConfig::default();
    let mut studio = cfg.profiles["prod_m5max_128gb"].clone();
    studio.metal_budget_gb = 104.0;
    cfg.profiles.insert("studio".into(), studio);
    cfg.active_profile = "studio".into();
    cfg.mcp_port = 9123;
    cfg.detected_host_gb = Some(host_memory_gb());
    let mut raw = serde_json::to_value(&cfg).unwrap();
    raw["profiles"]["dev_m1_8gb"]["max_concurrent_streams"] = json!(-1);
    raw["close_action"] = json!("explode");
    std::fs::write(&path, raw.to_string()).unwrap();

    let got = AppConfig::load_or_create_at(&path).unwrap();
    assert_eq!(
        (got.active_profile.as_str(), got.mcp_port),
        ("studio", 9123)
    );
    assert_eq!(got.current_profile().metal_budget_gb, 104.0);

    std::fs::write(&path, [b'{', 0xff, b'}']).unwrap();
    AppConfig::load_or_create_at(&path).expect("broken text must not stop the app from opening");
    std::fs::remove_dir_all(dir).unwrap();
}

/// A6: LM Studio installed after the first launch switches to live, unless mock mode was chosen.
#[test]
fn a_new_lm_studio_goes_live_only_if_nobody_chose_mock() {
    let mut fresh = AppConfig::default();
    fresh.apply_host(128.0, false);
    assert_eq!(fresh.provider_mode, ProviderMode::Mock);
    assert!(fresh.adopt_host(128.0, true));
    assert_eq!(fresh.provider_mode, ProviderMode::Live);

    // A file from before the setting existed: mock mode may have been a choice
    let mut old = serde_json::to_value(AppConfig::default()).unwrap();
    old.as_object_mut().unwrap().remove("auto_live");
    let mut old: AppConfig = serde_json::from_value(old).unwrap();
    old.detected_host_gb = Some(8.0);
    assert!(!old.adopt_host(8.0, true));
    assert_eq!(old.provider_mode, ProviderMode::Mock);
}

fn git(repo: &Path, args: &[&str]) {
    let out = Command::new("git")
        .current_dir(repo)
        .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
        .args(args)
        .output()
        .unwrap();
    assert!(out.status.success(), "{args:?}: {out:?}");
}

/// B2: looking at a folder must not run the programs its git settings name.
#[tokio::test]
async fn a_folder_cannot_run_programs_until_allowed() {
    let dir = temp("git");
    let repo = dir.join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    let marker = dir.join("ran");
    git(&repo, &["init", "-q"]);
    std::fs::write(repo.join("a.txt"), "one\n").unwrap();
    git(&repo, &["add", "."]);
    git(&repo, &["commit", "-qm", "first"]);
    std::fs::write(repo.join("a.txt"), "one\ntwo\n").unwrap();

    let none = TrustedRepos::new();
    let plain = inspect_workspace_diff(&repo, &none).await.unwrap();
    assert_eq!((plain.files_changed, plain.blocked), (1, None));

    let touch = format!("touch '{}'; cat", marker.display());
    std::fs::write(repo.join(".gitattributes"), "*.txt filter=x diff=x\n").unwrap();
    for (key, value) in [
        ("core.fsmonitor", touch.as_str()),
        ("diff.external", &touch),
        ("diff.x.textconv", &touch),
        ("filter.x.clean", &touch),
    ] {
        git(&repo, &["config", key, value]);
    }
    let _ = std::fs::remove_file(&marker);

    let held = inspect_workspace_diff(&repo, &none).await.unwrap();
    let shown = held.blocked.expect("must be held back");
    assert!(shown.contains("filter.x.clean"), "{shown}");
    let listed = inspect_workspace_info_fast(&repo, &none).await;
    assert!(listed.blocked.is_some());
    assert!(!marker.exists(), "a program ran before it was allowed");

    let key = repo.to_string_lossy().to_string();
    let trusted = TrustedRepos::from([(key, shown)]);
    let diff = inspect_workspace_diff(&repo, &trusted).await.unwrap();
    assert!(diff.blocked.is_none() && diff.files_changed >= 1);

    // Different settings are a new question
    git(&repo, &["config", "filter.y.clean", "cat"]);
    let changed = inspect_workspace_diff(&repo, &trusted).await.unwrap();
    assert!(changed.blocked.is_some());
    std::fs::remove_dir_all(dir).unwrap();
}

/// "Chat about it" gives the model the changes themselves.
#[tokio::test]
async fn changes_become_text_for_a_model() {
    let dir = temp("changes");
    let repo = dir.join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    git(&repo, &["init", "-q"]);
    std::fs::write(repo.join("a.txt"), "one\ntwo\nthree\n").unwrap();
    git(&repo, &["add", "."]);
    git(&repo, &["commit", "-qm", "first"]);
    let none = TrustedRepos::new();
    assert_eq!(inspect_workspace_diff(&repo, &none).await.unwrap().as_text(), None);

    std::fs::write(repo.join("a.txt"), "one\n2\nthree\n").unwrap();
    std::fs::write(repo.join("new.txt"), "line\n".repeat(130)).unwrap();
    let text = inspect_workspace_diff(&repo, &none).await.unwrap().as_text().unwrap();
    assert!(text.contains("--- a.txt (+1 -1)") && text.contains(" one\n-two\n+2\n three"), "{text}");
    assert!(text.contains("--- new.txt, new file (+130 -0)"), "{text}");
    assert_eq!(text.matches("+line").count(), 120);
    assert!(text.contains("(10 more changed lines of this file are not shown)"), "{text}");
    std::fs::remove_dir_all(dir).unwrap();
}

/// A10, A3: only what GLASSROOM started may be stopped, and only when it was clearly not running.
/// One test, because the path to `lms` is a process-wide setting.
#[tokio::test]
async fn only_an_lm_studio_we_started_is_stopped() {
    use std::os::unix::fs::PermissionsExt;
    let dir = temp("lms");
    let (lms, log) = (dir.join("lms"), dir.join("log"));
    unsafe { std::env::set_var("GLASSROOM_LMS_PATH", &lms) };
    let write = |status: &str| {
        let script = format!(
            "#!/bin/sh\necho \"$@\" >> '{}'\ncase \"$2\" in status) {status};; esac\n",
            log.display()
        );
        std::fs::write(&lms, script).unwrap();
        std::fs::set_permissions(&lms, std::fs::Permissions::from_mode(0o755)).unwrap();
        let _ = std::fs::remove_file(&log);
    };
    // Nothing listens on port 9, so the health check always fails
    let cfg = AppConfig {
        provider_mode: ProviderMode::Live,
        lm_studio_base_url: "http://127.0.0.1:9".into(),
        ..Default::default()
    };
    let calls = || std::fs::read_to_string(&log).unwrap_or_default();

    // Already running, on another port: explain it and leave it alone
    write(r#"echo '{"running":true,"port":1234,"status":"running"}'"#);
    let life = LifecycleManager::with_start_wait(Duration::from_secs(1));
    let (health, detail) = life.ensure_engine_ready(&cfg).await;
    assert_eq!(health, EngineHealth::Offline);
    assert!(detail.contains("1234"), "{detail}");
    life.graceful_shutdown(&cfg).await;
    assert!(
        !calls().contains("stop") && !calls().contains("down"),
        "{}",
        calls()
    );

    // No clear answer about what is running, then clearly stopped
    let unclear = async {
        write("exit 1");
        let life = LifecycleManager::with_start_wait(Duration::from_secs(1));
        life.ensure_engine_ready(&cfg).await;
        life.graceful_shutdown(&cfg).await;
        calls()
    };
    let log_unclear = unclear.await;
    assert!(
        !log_unclear.contains("stop") && !log_unclear.contains("down"),
        "{log_unclear}"
    );

    write(r#"echo '{"running":false,"status":"not-running"}'"#);
    let life = LifecycleManager::with_start_wait(Duration::from_secs(1));
    life.ensure_engine_ready(&cfg).await;
    life.graceful_shutdown(&cfg).await;
    assert!(
        calls().contains("server stop") && calls().contains("daemon down"),
        "{}",
        calls()
    );

    // A3: an agent's request starts a stopped LM Studio and then gets its answer
    write(r#"echo '{"running":false,"status":"not-running"}'"#);
    let spare = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = spare.local_addr().unwrap();
    drop(spare);
    let cfg = AppConfig {
        lm_studio_base_url: format!("http://{addr}"),
        ..cfg
    };
    let core = GlassCore::with_paths(cfg, &dir.join("g.db")).await.unwrap();
    let log_path = log.clone();
    tokio::spawn(async move {
        while !std::fs::read_to_string(&log_path).is_ok_and(|l| l.contains("server start")) {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let models = json!({"models": [{"type": "llm", "key": "m", "size_bytes": 1_000_000}]});
        let app = axum::Router::new().route(
            "/api/v1/models",
            axum::routing::get(move || async move { axum::Json(models) }),
        );
        let listener = tokio::net::TcpListener::bind(addr).await.unwrap();
        axum::serve(listener, app).await.unwrap();
    });
    let found = core.list_models_waking().await.unwrap();
    assert_eq!(found[0].id, "m");
    core.shutdown().await;
    assert!(calls().contains("server stop"), "{}", calls());
    std::fs::remove_dir_all(dir).unwrap();
}
