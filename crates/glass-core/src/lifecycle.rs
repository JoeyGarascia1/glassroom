use crate::config::{AppConfig, ProviderMode};
use crate::events::EngineHealth;
use crate::provider::lmstudio::refusal;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use tokio::process::Command;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LmsEnvironmentInfo {
    pub lms_path: Option<String>,
    /// The program that apps start with `--mcp-stdio` when they can't open an address
    pub connector_path: Option<String>,
    pub managed_daemon_started: bool,
    pub managed_server_started: bool,
}

/// What came back from LM Studio's address.
enum Ping {
    Ready,
    /// Something answers but won't serve GLASSROOM, with a sentence on what to do
    Refused(String),
    Silent,
}

pub struct LifecycleManager {
    pub managed_daemon_started: AtomicBool,
    pub managed_server_started: AtomicBool,
    /// How long LM Studio gets to answer after it was told to start
    start_wait: Duration,
    client: reqwest::Client,
}

impl Default for LifecycleManager {
    fn default() -> Self {
        Self::new()
    }
}

impl LifecycleManager {
    pub fn new() -> Self {
        Self::with_start_wait(Duration::from_secs(10))
    }

    pub fn with_start_wait(start_wait: Duration) -> Self {
        let client = reqwest::Client::builder()
            .timeout(Duration::from_millis(1500))
            .build()
            .unwrap_or_default();
        Self {
            managed_daemon_started: AtomicBool::new(false),
            managed_server_started: AtomicBool::new(false),
            start_wait,
            client,
        }
    }

    /// Dock-launched macOS `.app` bundles do not inherit `.zshrc` PATH.
    /// Resolve `lms` via explicit absolute paths first, then fallback to `which`.
    pub fn resolve_lms_binary() -> Option<PathBuf> {
        // For an install in an unusual place, and for tests
        if let Some(path) = std::env::var_os("GLASSROOM_LMS_PATH") {
            return Some(PathBuf::from(path)).filter(|p| p.is_file());
        }
        let mut candidates: Vec<PathBuf> = Vec::new();
        if let Some(home) = dirs::home_dir() {
            candidates.push(home.join(".lmstudio").join("bin").join("lms"));
        }
        candidates.push(PathBuf::from("/opt/homebrew/bin/lms"));
        candidates.push(PathBuf::from("/usr/local/bin/lms"));

        for path in candidates {
            if path.is_file() {
                return Some(path);
            }
        }

        if let Ok(output) = std::process::Command::new("which").arg("lms").output() {
            if output.status.success() {
                let raw = String::from_utf8_lossy(&output.stdout).trim().to_string();
                if !raw.is_empty() {
                    let path = PathBuf::from(raw);
                    if path.is_file() {
                        return Some(path);
                    }
                }
            }
        }

        None
    }

    pub fn environment_info(&self) -> LmsEnvironmentInfo {
        LmsEnvironmentInfo {
            lms_path: Self::resolve_lms_binary().map(|p| p.display().to_string()),
            connector_path: connector_path().map(|p| p.display().to_string()),
            managed_daemon_started: self.managed_daemon_started.load(Ordering::SeqCst),
            managed_server_started: self.managed_server_started.load(Ordering::SeqCst),
        }
    }

    async fn ping_lm_studio(&self, base_url: &str) -> Ping {
        let base_url = base_url.trim_end_matches('/');
        match self.client.get(format!("{base_url}/api/v1/models")).send().await {
            Ok(resp) if resp.status().is_success() => Ping::Ready,
            Ok(resp) => Ping::Refused(refusal(resp.status(), base_url)),
            Err(_) => Ping::Silent,
        }
    }

    /// Makes sure LM Studio answers, starting its daemon and server if they aren't running.
    /// Returns the result and a sentence that tells the user what to do about it.
    ///
    /// Whatever this app starts, it also stops on quit. So it only claims something that `lms`
    /// clearly reported as stopped: a slow answer must never end in stopping the user's own server.
    pub async fn ensure_engine_ready(&self, config: &AppConfig) -> (EngineHealth, String) {
        let url = &config.lm_studio_base_url;
        if config.provider_mode == ProviderMode::Mock {
            return (
                EngineHealth::MockMode,
                "Mock Mode · Zero-LLM Engine Active".to_string(),
            );
        }
        let connected = || (EngineHealth::Healthy, "LM Studio connected".to_string());
        match self.ping_lm_studio(url).await {
            Ping::Ready => return connected(),
            // It is running, so starting it again can't help
            Ping::Refused(why) => return (EngineHealth::Offline, why),
            Ping::Silent => {}
        }
        let Some(lms) = Self::resolve_lms_binary() else {
            return (
                EngineHealth::Offline,
                "LM Studio isn't installed, or hasn't been opened yet".to_string(),
            );
        };

        let daemon = lms_status(&lms, "daemon").await;
        if !is_running(&daemon) {
            tracing::info!("Starting LM Studio headless daemon via {lms:?}");
            if lms_run(&lms, &["daemon", "up"]).await && daemon.is_some() {
                self.managed_daemon_started.store(true, Ordering::SeqCst);
            }
        }

        let port = parse_url_port(url).unwrap_or(1234);
        let server = lms_status(&lms, "server").await;
        if !is_running(&server) {
            tracing::info!("Starting LM Studio local server on port {port}");
            let port = port.to_string();
            if lms_run(&lms, &["server", "start", "--port", &port]).await && server.is_some() {
                self.managed_server_started.store(true, Ordering::SeqCst);
            }
        } else if let Some(other) = server
            .and_then(|s| s["port"].as_u64())
            .filter(|p| *p != u64::from(port))
        {
            // Moving it would break whatever else uses that port
            return (
                EngineHealth::Offline,
                format!("LM Studio runs on port {other}, but GLASSROOM looks on {port}. In LM Studio, set it back to {port} under Developer > Server Settings."),
            );
        } else if self.managed_server_started.load(Ordering::SeqCst) {
            // Server claims running on our port, yet HTTP ping was silent — bounce our managed server.
            tracing::warn!("Managed LM Studio server on port {port} appears wedged; restarting");
            let _ = lms_run(&lms, &["server", "stop"]).await;
            let port_str = port.to_string();
            let _ = lms_run(&lms, &["server", "start", "--port", &port_str]).await;
        }

        let give_up = Instant::now() + self.start_wait;
        while Instant::now() < give_up {
            match self.ping_lm_studio(url).await {
                Ping::Ready => return connected(),
                Ping::Refused(why) => return (EngineHealth::Offline, why),
                Ping::Silent => {}
            }
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
        (
            EngineHealth::Offline,
            "LM Studio didn't start. Open it yourself, then press Start LM Studio again.".to_string(),
        )
    }

    /// Graceful teardown bounded strictly to a 4-second ceiling so Cmd+Q never hangs macOS.
    pub async fn graceful_shutdown(&self, config: &AppConfig) {
        let teardown = async {
            if config.provider_mode != ProviderMode::Live {
                tracing::info!("Shutdown in Mock Mode: skipping lms teardown");
                return;
            }
            let Some(lms_bin) = Self::resolve_lms_binary() else {
                return;
            };

            if self.managed_server_started.swap(false, Ordering::SeqCst) {
                tracing::info!("Stopping managed LM Studio server");
                let _ = Command::new(&lms_bin)
                    .args(["server", "stop"])
                    .status()
                    .await;
            }

            if self.managed_daemon_started.swap(false, Ordering::SeqCst) {
                tracing::info!("Stopping managed LM Studio daemon");
                let _ = Command::new(&lms_bin)
                    .args(["daemon", "down"])
                    .status()
                    .await;
            }
        };

        if tokio::time::timeout(Duration::from_secs(4), teardown)
            .await
            .is_err()
        {
            tracing::warn!("Graceful LM Studio teardown hit 4s safety ceiling");
        }
    }
}

/// `lms <what> status --json`, or `None` if it didn't answer in time.
async fn lms_status(lms: &Path, what: &str) -> Option<serde_json::Value> {
    let run = Command::new(lms)
        .args([what, "status", "--json"])
        .kill_on_drop(true)
        .output();
    let out = tokio::time::timeout(Duration::from_secs(4), run)
        .await
        .ok()?
        .ok()?;
    serde_json::from_slice(&out.stdout).ok()
}

fn is_running(status: &Option<serde_json::Value>) -> bool {
    status
        .as_ref()
        .is_some_and(|s| s["running"] == true || s["status"] == "running")
}

async fn lms_run(lms: &Path, args: &[&str]) -> bool {
    let run = Command::new(lms).args(args).kill_on_drop(true).status();
    matches!(
        tokio::time::timeout(Duration::from_secs(8), run).await,
        Ok(Ok(status)) if status.success()
    )
}

/// The program other apps start to reach GLASSROOM: the installed copy if there is one, since the
/// path ends up in their settings and has to stay valid.
fn connector_path() -> Option<PathBuf> {
    let installed = PathBuf::from("/Applications/GLASSROOM.app/Contents/MacOS/glassroom");
    if installed.is_file() {
        return Some(installed);
    }
    std::env::current_exe().ok()
}

fn parse_url_port(base_url: &str) -> Option<u16> {
    let trimmed = base_url
        .trim()
        .strip_prefix("http://")
        .or_else(|| base_url.trim().strip_prefix("https://"))
        .unwrap_or(base_url.trim());
    let host_port = trimmed.split('/').next()?;
    let (_, port_str) = host_port.rsplit_once(':')?;
    port_str.parse::<u16>().ok()
}

/// Asks an already-running GLASSROOM instance to show and focus its window via the localhost
/// control endpoint. Returns `true` if the running instance acknowledged (<250ms).
pub fn try_focus_running_instance() -> bool {
    use std::io::{Read, Write};
    use std::net::{SocketAddr, TcpStream};

    let port = crate::config::AppConfig::saved_mcp_port();
    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    let Ok(mut stream) = TcpStream::connect_timeout(&addr, Duration::from_millis(200)) else {
        return false;
    };
    let _ = stream.set_read_timeout(Some(Duration::from_millis(250)));
    let _ = stream.set_write_timeout(Some(Duration::from_millis(250)));
    let req = format!(
        "POST /app/focus HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
    );
    if stream.write_all(req.as_bytes()).is_err() {
        return false;
    }
    let mut buf = [0u8; 64];
    let Ok(n) = stream.read(&mut buf) else {
        return false;
    };
    let head = String::from_utf8_lossy(&buf[..n]);
    head.contains("200 OK")
}

/// Takes the one-instance lock beside the database. The lock belongs to the open file, so macOS
/// releases it even after a crash. Waits a few seconds in case a previous copy is still quitting.
pub fn acquire_instance_lock() -> anyhow::Result<std::fs::File> {
    lock_file(
        &crate::config::AppConfig::app_support_dir().join("instance.lock"),
        std::time::Duration::from_secs(6),
    )
}

/// Non-blocking single-instance lock check (used before deciding whether to focus an existing copy).
pub fn try_acquire_instance_lock_now() -> anyhow::Result<Option<std::fs::File>> {
    let path = crate::config::AppConfig::app_support_dir().join("instance.lock");
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let file = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(path)?;
    match file.try_lock() {
        Ok(()) => Ok(Some(file)),
        Err(std::fs::TryLockError::WouldBlock) => Ok(None),
        Err(std::fs::TryLockError::Error(err)) => Err(err.into()),
    }
}

fn lock_file(path: &std::path::Path, wait: std::time::Duration) -> anyhow::Result<std::fs::File> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let file = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(path)?;
    let deadline = std::time::Instant::now() + wait;
    loop {
        match file.try_lock() {
            Ok(()) => return Ok(file),
            Err(std::fs::TryLockError::WouldBlock) if std::time::Instant::now() < deadline => {
                std::thread::sleep(std::time::Duration::from_millis(200));
            }
            Err(std::fs::TryLockError::WouldBlock) => anyhow::bail!(
                "Another copy is open (a dev build counts too). Quit it first, then try again."
            ),
            Err(std::fs::TryLockError::Error(err)) => return Err(err.into()),
        }
    }
}

const ALERT: &str = "on run argv
display alert (item 1 of argv) message (item 2 of argv)
end run";
const ALERT_WITH_BACKUP: &str = "on run argv
display alert (item 1 of argv) message (item 2 of argv) buttons {\"Show Backup\", \"OK\"} default button \"OK\"
return button returned of result
end run";

/// Shows a native alert that needs no window: before there is one, or in place of it. The text is passed as arguments, not as script.
/// With a backup it gets a button that shows that file in the Finder: its folder is hidden there.
pub fn alert(title: &str, message: &str, backup: Option<&std::path::Path>) {
    let script = if backup.is_some() { ALERT_WITH_BACKUP } else { ALERT };
    let answer = std::process::Command::new("/usr/bin/osascript")
        .args(["-e", script, title, message])
        .output();
    let pressed = answer.is_ok_and(|a| a.stdout.starts_with(b"Show Backup"));
    if let (true, Some(file)) = (pressed, backup) {
        let _ = std::process::Command::new("/usr/bin/open").arg("-R").arg(file).status();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_one_instance_can_hold_the_lock() {
        let path = std::env::temp_dir().join(format!("glassroom_{}.lock", uuid::Uuid::new_v4()));
        let now = std::time::Duration::ZERO;
        let first = lock_file(&path, now).unwrap();
        assert!(lock_file(&path, now).is_err());
        drop(first);
        assert!(lock_file(&path, now).is_ok());
        let _ = std::fs::remove_file(&path);
    }
}
