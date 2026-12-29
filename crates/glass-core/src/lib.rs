pub mod config;
pub mod db;
pub mod diff;
pub mod documents;
pub mod events;
pub mod files;
pub mod forward;
pub mod lifecycle;
pub mod mcp;
pub mod menu_bar;
pub mod provider;
pub mod quotes;
pub mod roles;
pub mod runner;
pub mod shop;
pub mod telemetry;
pub mod test_set;
pub mod voice;
pub mod window_frame;

use anyhow::{Context, Result, anyhow};
use config::{AppConfig, ProviderMode};
use db::{ChatDetail, ChatRecord, Database, ModelTelemetrySummary};
use events::{AppEvent, DownloadStatus, EngineHealth, EventBus};
use lifecycle::{LifecycleManager, LmsEnvironmentInfo};
use mcp::{McpServerHandle, spawn_mcp_server};
use provider::{
    InferenceProvider, ModelInfo,
    lmstudio::{LmStudioProvider, is_silence, timed_out},
    mock::MockEngineProvider,
};
use roles::Picked;
use runner::admission::MemoryState;
use runner::awake::KeepAwake;
use runner::{
    ActiveRunSummary, CancelledBy, CompletedRunOutput, JobStatusSnapshot, StartTurnRequest, StartedTurn,
    StreamRunner,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use telemetry::{
    HourlyActivityPoint, MemoryBreakdown, MemorySnapshot, PressureStep, PressureWatch,
    sample_memory_async,
    sample_memory_breakdown_async,
};
use tokio::sync::{Mutex, Notify, RwLock, oneshot};
use tokio_util::sync::CancellationToken;
use voice::{VoiceDirector, VoiceDirectorSnapshot};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BootstrapState {
    pub config: AppConfig,
    pub models: Vec<ModelInfo>,
    /// LM Studio was slow, so `models` is empty although there may be some
    pub models_pending: bool,
    pub chats: Vec<ChatRecord>,
    pub active_runs: Vec<ActiveRunSummary>,
    pub memory: MemorySnapshot,
    pub engine_health: EngineHealth,
    pub engine_detail: String,
    pub activity_24h: Vec<HourlyActivityPoint>,
    pub lms_env: LmsEnvironmentInfo,
    pub mcp_endpoint: Option<String>,
    pub mcp_error: Option<String>,
    pub agent_calls: mcp::calls::AgentCalls,
    pub voice: VoiceDirectorSnapshot,
    pub ui_state: HashMap<String, serde_json::Value>,
}

const DOWNLOAD_KEY: &str = "download:";

fn download_key(id: &str) -> String {
    format!("{DOWNLOAD_KEY}{id}")
}

/// A model LM Studio is fetching, so that the app finds it again after a restart.
#[derive(Serialize, Deserialize)]
struct SavedDownload {
    item: shop::ShopModelItem,
    job: String,
}

/// The models LM Studio is fetching, and whether each one moves or is paused.
#[derive(Default)]
struct Fetching {
    models: HashMap<String, bool>,
    awake: KeepAwake,
}

impl Fetching {
    fn set(&mut self, id: &str, moves: bool) {
        self.models.insert(id.to_string(), moves);
        self.awake.set(self.models.values().any(|moves| *moves));
    }

    fn end(&mut self, id: &str) {
        self.models.remove(id);
        self.awake.set(self.models.values().any(|moves| *moves));
    }
}

/// What the background sampler remembers from one round to the next.
#[derive(Default)]
struct Sampler {
    models_sig: String,
    last_models: Vec<ModelInfo>,
    pressure: PressureWatch,
    /// The day the backup was last looked after
    backup_day: Option<chrono::NaiveDate>,
}

/// The models to go on with. A busy Mac can make LM Studio miss a deadline, which doesn't mean that
/// its models are gone: an empty list would take back the offer to unload one of them.
fn remember_models(last: &mut Vec<ModelInfo>, listed: Result<Vec<ModelInfo>>) -> Vec<ModelInfo> {
    match listed {
        Ok(models) => *last = models,
        Err(err) if timed_out(&err) => {}
        Err(_) => last.clear(),
    }
    last.clone()
}

/// As long as this is there, nobody starts on the model.
struct Leaving<'a> {
    core: &'a GlassCore,
    model_id: String,
}

impl Drop for Leaving<'_> {
    fn drop(&mut self) {
        let mut leaving = self.core.leaving();
        if let Some(times) = leaving.get_mut(&self.model_id) {
            *times -= 1;
            if *times == 0 {
                leaving.remove(&self.model_id);
            }
        }
    }
}

pub struct GlassCore {
    pub config: RwLock<AppConfig>,
    pub db: Arc<Database>,
    pub events: EventBus,
    pub lifecycle: LifecycleManager,
    pub runner: Arc<StreamRunner>,
    pub voice: Arc<VoiceDirector>,
    /// Cancelled when a run of the test set is over
    testing: Mutex<Option<test_set::Testing>>,
    agent_calls: std::sync::Mutex<mcp::calls::AgentCalls>,
    mock_provider: Arc<MockEngineProvider>,
    live_provider: RwLock<Arc<LmStudioProvider>>,
    engine_health: RwLock<(EngineHealth, String)>,
    mcp_handle: RwLock<Option<McpServerHandle>>,
    mcp_bind_error: RwLock<Option<String>>,
    sampler_started: AtomicBool,
    model_load_lock: Arc<Mutex<()>>,
    /// Held while LM Studio is being started, so several requests don't each start it.
    wake_lock: Mutex<()>,
    /// The context each model was loaded with by this app: what was asked for, or less if the
    /// engine said so
    known_context_lengths: RwLock<HashMap<String, u32>>,
    /// Models whose larger context the user already heard about
    larger_context_told: Mutex<HashSet<String>>,
    /// Models this app loaded into LM Studio. Only these are unloaded on quit.
    /// The value is the copy, if LM Studio named it: the user may have loaded another one.
    owned_models: Mutex<HashMap<String, Option<String>>>,
    stats_cache: Mutex<Option<(u64, HashMap<String, ModelTelemetrySummary>)>>,
    downloads: Mutex<HashSet<String>>,
    fetching: std::sync::Mutex<Fetching>,
    /// Loaded because the user began to type, and not used since. Nobody asked for it, so it makes
    /// way for any other model
    warmed: Mutex<Option<String>>,
    /// Models that are being unloaded, and how many times at once
    leaving: std::sync::Mutex<HashMap<String, usize>>,
    /// Kept beside the database, so a test or second instance never writes the user's real settings.
    config_path: PathBuf,
    /// Asks the app to bring its window to the front, for example at a second start.
    focus: Notify,
    /// Tracks window visibility/focus so background polling slows down while working in other apps.
    window_on_screen: AtomicBool,
    window_in_front: AtomicBool,
    sampler_wake: Arc<Notify>,
    /// Held while settings change, so that two changes at once both count
    settings_lock: Mutex<()>,
}

const TRUSTED_REPOS_KEY: &str = "trustedRepos";
const MAX_TITLE_CHARS: usize = 120;

/// Names the speech voice in `DownloadProgress` events.
pub const TTS_DOWNLOAD_ID: &str = "kokoro-voice";

/// How often memory, engine health and the model list are re-read while the app is open.
const SAMPLE_INTERVAL: std::time::Duration = std::time::Duration::from_secs(5);

/// How long the window waits at its start for LM Studio's list. After that it shows the chats, and
/// asks for the list by itself.
const FIRST_LIST_WAIT: std::time::Duration = std::time::Duration::from_millis(400);

impl GlassCore {
    pub async fn new() -> Result<Arc<Self>> {
        let config = AppConfig::load_or_create()
            .context("The settings can't be read or saved")?;
        Self::with_options(config, &AppConfig::db_path(), true).await
    }

    pub async fn with_paths(config: AppConfig, db_path: &Path) -> Result<Arc<Self>> {
        Self::with_options(config, db_path, false).await
    }

    pub async fn with_options(
        config: AppConfig,
        db_path: &Path,
        audio_enabled: bool,
    ) -> Result<Arc<Self>> {
        let db = Database::connect(db_path)
            .await
            .map_err(|err| db::backup::explain_failure(db_path, &err, false))?;
        let db = Arc::new(db);
        match db.reconcile_stale_statuses().await {
            Ok(0) => {}
            Ok(cut) => tracing::warn!("{cut} chat(s) were still running when the app last stopped"),
            Err(err) => tracing::warn!("Could not mark interrupted chats: {err}"),
        }

        let events = EventBus::new(1024);
        let max_streams = config.current_profile().max_concurrent_streams;
        let runner = Arc::new(StreamRunner::new(
            Arc::clone(&db),
            events.clone(),
            max_streams,
        ));
        let voice = VoiceDirector::new(events.clone(), audio_enabled);
        let live = Arc::new(LmStudioProvider::new(config.lm_studio_base_url.clone()));

        let initial_health = match config.provider_mode {
            ProviderMode::Mock => (
                EngineHealth::MockMode,
                "Mock Mode · Zero-LLM Engine Active".to_string(),
            ),
            ProviderMode::Live => (
                EngineHealth::WakingEngine,
                "Starting LM Studio...".to_string(),
            ),
        };

        let core = Arc::new(Self {
            config: RwLock::new(config),
            db,
            events,
            lifecycle: LifecycleManager::new(),
            runner,
            voice,
            mock_provider: Arc::new(MockEngineProvider::new()),
            live_provider: RwLock::new(live),
            engine_health: RwLock::new(initial_health),
            mcp_handle: RwLock::new(None),
            mcp_bind_error: RwLock::new(None),
            sampler_started: AtomicBool::new(false),
            model_load_lock: Arc::new(Mutex::new(())),
            wake_lock: Mutex::new(()),
            known_context_lengths: RwLock::new(HashMap::new()),
            larger_context_told: Mutex::new(HashSet::new()),
            owned_models: Mutex::new(HashMap::new()),
            stats_cache: Mutex::new(None),
            testing: Mutex::new(None),
            agent_calls: Default::default(),
            downloads: Mutex::new(HashSet::new()),
            fetching: Default::default(),
            warmed: Mutex::new(None),
            leaving: Default::default(),
            config_path: db_path.with_file_name("config.json"),
            focus: Notify::new(),
            window_on_screen: AtomicBool::new(true),
            window_in_front: AtomicBool::new(true),
            sampler_wake: Arc::new(Notify::new()),
            settings_lock: Mutex::new(()),
        });

        // The mute button is saved as UI state; apply it before anything can speak
        if let Ok(ui) = core.db.get_all_ui_state().await {
            if ui.get("voiceMuted").and_then(|v| v.as_bool()) == Some(true) {
                core.voice.restore_muted();
            }
            // The app ended in the middle of a test, whose chat would stay in the list
            if let Some(chat) = ui.get(test_set::TEST_CHAT_KEY).and_then(|v| v.as_str()) {
                core.db.delete_chat(chat).await?;
                core.db.forget_ui_state(test_set::TEST_CHAT_KEY).await?;
            }
        }

        // Weak ref avoids an Arc cycle between GlassCore and VoiceDirector observer
        core.voice.spawn_cockpit_observer(Arc::downgrade(&core));
        Ok(core)
    }

    pub fn request_focus(&self) {
        self.focus.notify_one();
    }

    /// Returns when the window is to come to the front. Requests while nobody waits count as one.
    pub async fn focus_requested(&self) {
        self.focus.notified().await;
    }

    pub fn set_window_on_screen(&self, visible: bool) {
        let prev = self.window_on_screen.swap(visible, Ordering::Relaxed);
        if visible && !prev {
            self.sampler_wake.notify_one();
        }
    }

    pub fn set_window_in_front(&self, focused: bool) {
        let prev = self.window_in_front.swap(focused, Ordering::Relaxed);
        if focused && !prev {
            self.sampler_wake.notify_one();
        }
    }

    pub async fn active_provider(&self) -> Arc<dyn InferenceProvider> {
        let mode = self.config.read().await.provider_mode;
        match mode {
            ProviderMode::Mock => self.mock_provider.clone(),
            ProviderMode::Live => self.live_provider.read().await.clone(),
        }
    }

    pub async fn start_mcp(self: &Arc<Self>, port: u16) -> Result<String> {
        let mut guard = self.mcp_handle.write().await;
        if let Some(existing) = guard.as_ref() {
            return Ok(format!("http://{}/mcp", existing.addr));
        }
        let result = spawn_mcp_server(Arc::clone(self), port).await;
        let (endpoint, error) = match &result {
            Ok(handle) => (Some(format!("http://{}/mcp", handle.addr)), None),
            Err(err) => (None, Some(format!("MCP port {port} unavailable ({err})"))),
        };
        *self.mcp_bind_error.write().await = error.clone();
        self.events.publish(AppEvent::McpStatusChanged {
            endpoint: endpoint.clone(),
            error,
        });
        *guard = Some(result?);
        Ok(endpoint.unwrap_or_default())
    }

    /// Records engine health and tells the UI, appending the MCP warning so it is never lost.
    async fn set_engine_health(&self, health: EngineHealth, detail: String) {
        let mode = self.config.read().await.provider_mode;
        let detail = match self.mcp_bind_error.read().await.as_ref() {
            Some(warn) => format!("{detail} · {warn}"),
            None => detail,
        };
        tracing::info!("Engine: {detail}");
        *self.engine_health.write().await = (health, detail.clone());
        self.events.publish(AppEvent::EngineHealthChanged {
            health,
            provider_mode: mode,
            detail,
        });
    }

    pub async fn startup(self: &Arc<Self>) {
        let cfg = self.config.read().await.clone();

        // Agents' jobs write to the chats, so they wait until a large file is checked
        let bridge = async {
            if self.db.is_sound().await.is_err() {
                return;
            }
            if let Err(err) = self.start_mcp(cfg.mcp_port).await {
                tracing::warn!(
                    "Could not bind embedded MCP server on :{} ({err})",
                    cfg.mcp_port
                );
            }
        };
        tokio::join!(bridge, self.wake_engine());

        // Immediately publish the fresh model list + memory snapshot once the engine wakes up
        // (crucial on reboot when UI bootstraps before LM Studio finishes starting).
        if let Ok(models) = self.list_models().await {
            self.events.publish(AppEvent::ModelsUpdated(models.clone()));
            let snap = sample_memory_async(cfg.clone(), models, false).await;
            self.events.publish(AppEvent::MemoryUpdated(snap));
        }

        self.resume_downloads().await;

        // Start the memory watch strictly once. It looks every 5 s while there is something to watch,
        // and less often while nothing runs and the user is elsewhere. `start_chat_turn` wakes it.
        if !self.sampler_started.swap(true, Ordering::SeqCst) {
            let core_weak = Arc::downgrade(self);
            let wake = Arc::clone(&self.sampler_wake);
            tokio::spawn(async move {
                let mut sampler = Sampler::default();
                loop {
                    let Some(core) = core_weak.upgrade() else {
                        break;
                    };
                    // It takes two looks at too little memory before a model makes way
                    let busy = !core.get_active_runs().await.is_empty()
                        || core.runner.memory() == MemoryState::Critical;
                    let in_front = core.window_in_front.load(Ordering::Relaxed);
                    let on_screen = core.window_on_screen.load(Ordering::Relaxed);
                    let wait = if busy || in_front {
                        SAMPLE_INTERVAL
                    } else if on_screen {
                        std::time::Duration::from_secs(15)
                    } else {
                        std::time::Duration::from_secs(25)
                    };
                    drop(core);
                    tokio::select! {
                        _ = tokio::time::sleep(wait) => {}
                        _ = wake.notified() => {}
                    }
                    let Some(core) = core_weak.upgrade() else {
                        break;
                    };
                    if core.lm_studio_has_come().await {
                        tokio::spawn(Arc::clone(&core).go_live());
                    }
                    core.sample_once(&mut sampler).await;
                    let today = chrono::Local::now().date_naive();
                    if sampler.backup_day.replace(today) != Some(today) {
                        tokio::spawn(async move { core.back_up(today).await });
                    }
                }
            });
        }
    }

    async fn back_up(&self, today: chrono::NaiveDate) {
        // Then the app is about to close with a message of its own
        if self.db.is_sound().await.is_err() {
            return;
        }
        match self.db.back_up(today).await {
            Ok(Some(path)) => tracing::info!("Backed up the chats to {}", path.display()),
            Ok(None) => {}
            Err(err) => {
                tracing::error!("The daily backup failed: {err:#}");
                let reason = format!("{err:#}");
                // SQLite's words for a damaged file. The check for that runs at every start
                let advice = if reason.contains("malformed") {
                    ". The file with your chats may be damaged. Quit GLASSROOM and open it again: it then checks the file."
                } else {
                    ""
                };
                self.events.publish(AppEvent::lasting_notice(format!(
                    "Today's backup of your chats failed: {reason}{advice}"
                )));
            }
        }
    }

    /// Starts LM Studio if it isn't answering, telling the UI as it goes. Returns the new health.
    pub async fn wake_engine(&self) -> EngineHealth {
        let _waking = self.wake_lock.lock().await;
        self.wake_engine_locked().await
    }

    /// Call with `wake_lock` held.
    async fn wake_engine_locked(&self) -> EngineHealth {
        let cfg = self.config.read().await.clone();
        if cfg.provider_mode == ProviderMode::Live {
            self.set_engine_health(
                EngineHealth::WakingEngine,
                "Starting LM Studio...".to_string(),
            )
            .await;
        }
        let (health, detail) = self.lifecycle.ensure_engine_ready(&cfg).await;
        self.set_engine_health(health, detail).await;
        health
    }

    /// The model list, starting LM Studio first if it was quit or updated since the last call.
    pub async fn list_models_waking(&self) -> Result<Vec<ModelInfo>> {
        match self.list_models().await {
            Ok(models) => return Ok(models),
            // It is running but unusable, and starting it doesn't change that
            Err(err) if !is_silence(&err) => return Err(err),
            Err(_) => {}
        }
        let _waking = self.wake_lock.lock().await;
        // Another request may have started it while this one waited
        match self.list_models().await {
            Ok(models) => return Ok(models),
            // It is there, and starting it can't make it faster
            Err(err) if timed_out(&err) => {
                return Err(anyhow!("LM Studio is running, but it has been too busy to answer for 20 seconds. Try again in a moment."));
            }
            Err(_) => {}
        }
        self.wake_engine_locked().await;
        let listed = self.list_models().await;
        if let Ok(models) = &listed {
            self.events.publish(AppEvent::ModelsUpdated(models.clone()));
        }
        let detail = self.engine_health.read().await.1.clone();
        listed.map_err(|err| {
            if is_silence(&err) {
                anyhow!("The local engine is not reachable: {detail}")
            } else {
                err
            }
        })
    }

    /// Refreshes health, the model list and memory, publishing only what changed (memory always).
    async fn sample_once(&self, sampler: &mut Sampler) {
        let cfg = self.config.read().await.clone();
        let live = cfg.provider_mode == ProviderMode::Live;
        let listed = self.list_models().await;
        if live {
            let silent = matches!(&listed, Err(err) if is_silence(err));
            let (seen, detail) = match &listed {
                Ok(_) => (EngineHealth::Healthy, "LM Studio connected".to_string()),
                Err(err) => (EngineHealth::Offline, err.to_string()),
            };
            let (current, shown) = self.engine_health.read().await.clone();
            // While LM Studio is still being started, silence is expected
            let still_waking = current == EngineHealth::WakingEngine && silent;
            let new_reason =
                seen == EngineHealth::Offline && !silent && !shown.starts_with(&detail);
            if (current != seen || new_reason) && !still_waking {
                self.set_engine_health(seen, detail).await;
            }
        }

        if let (true, Ok(models)) = (live, &listed) {
            self.forget_unloaded(models).await;
        }
        let models = remember_models(&mut sampler.last_models, listed);
        let sig = models
            .iter()
            .map(|m| {
                let copies = m.instance_ids.len();
                let (used, reported) = (m.active_context_length, m.reported_context_length);
                format!("{}:{:?}:{copies}:{used}:{reported}", m.id, m.state)
            })
            .collect::<Vec<_>>()
            .join("|");
        if sampler.models_sig != sig {
            sampler.models_sig = sig;
            self.events.publish(AppEvent::ModelsUpdated(models.clone()));
        }
        let snap = sample_memory_async(cfg, models, true).await;
        // Mock mode invents its pressure
        self.runner.set_memory(if live {
            MemoryState::from_level(&snap.pressure_level)
        } else {
            MemoryState::Enough
        });
        if live {
            let step = sampler
                .pressure
                .step(&snap.pressure_level, std::time::Instant::now());
            self.relieve_pressure(&mut sampler.pressure, step).await;
        }
        self.events.publish(AppEvent::MemoryUpdated(snap));
    }

    /// Changes the named settings and leaves all others alone. The window, the menu bar and the
    /// engine each change some, and none of them knows what the others did since it last looked.
    pub async fn change_config(self: &Arc<Self>, change: Value) -> Result<AppConfig> {
        let _one_at_a_time = self.settings_lock.lock().await;
        let mut cfg = serde_json::to_value(&*self.config.read().await)?;
        for (name, value) in change.as_object().context("Settings come with their names")? {
            let setting = cfg.get_mut(name).with_context(|| format!("There is no setting `{name}`"))?;
            *setting = value.clone();
        }
        self.update_config(serde_json::from_value(cfg)?).await
    }

    /// Replaces all settings, see `change_config`.
    pub async fn update_config(self: &Arc<Self>, mut new_cfg: AppConfig) -> Result<AppConfig> {
        new_cfg.sanitize();
        {
            let old = self.config.read().await;
            new_cfg.main_model.remember(&old.main_model);
            new_cfg.bulk_model.remember(&old.bulk_model);
        }
        let prev_base_url = self.config.read().await.lm_studio_base_url.clone();
        let prev_port = self.config.read().await.mcp_port;
        new_cfg.save_to(&self.config_path)?;

        let max_streams = new_cfg.current_profile().max_concurrent_streams;
        self.runner.set_max_concurrent_streams(max_streams);

        if new_cfg.lm_studio_base_url != prev_base_url {
            *self.live_provider.write().await =
                Arc::new(LmStudioProvider::new(new_cfg.lm_studio_base_url.clone()));
        }

        *self.config.write().await = new_cfg.clone();
        self.events.publish(AppEvent::SettingsChanged(new_cfg.clone()));

        // Saving the same port again retries it after a failure
        if new_cfg.mcp_port != prev_port || self.mcp_bind_error.read().await.is_some() {
            if let Some(old) = self.mcp_handle.write().await.take() {
                old.shutdown();
            }
            let _ = self.start_mcp(new_cfg.mcp_port).await;
        }

        let models = self.list_models().await;
        if let Ok(models) = &models {
            // What a model needs depends on how many chats may run at once
            self.events.publish(AppEvent::ModelsUpdated(models.clone()));
        }
        let snap = sample_memory_async(new_cfg.clone(), models.unwrap_or_default(), false).await;
        self.events.publish(AppEvent::MemoryUpdated(snap));
        Ok(new_cfg)
    }

    pub async fn list_models(&self) -> Result<Vec<ModelInfo>> {
        let provider = self.active_provider().await;
        let mut models = provider.list_models().await?;

        let profile = self.config.read().await.current_profile().clone();
        for m in &mut models {
            m.settle_jobs(profile.max_concurrent_streams);
        }
        // The models of mock mode are made up, and so is the context they are loaded with
        if !provider.is_mock() {
            let known = self.known_context_lengths.read().await;
            for m in models
                .iter_mut()
                .filter(|m| m.state == provider::ModelState::Loaded)
            {
                m.settle_context(
                    known.get(&m.id).copied(),
                    profile.default_context_length,
                    profile.metal_budget_gb,
                );
            }
        }
        self.runner.note_models(&models);

        let stats = self.model_stats().await;
        for m in &mut models {
            if let Some(summary) = stats.get(&m.id).filter(|s| s.total_runs > 0) {
                m.avg_tok_per_sec = summary.avg_tok_per_sec;
                m.avg_ttft_ms = summary.avg_ttft_ms;
                m.total_runs = m.total_runs.max(summary.total_runs);
                if !summary.tok_history.is_empty() {
                    m.tok_history = summary.tok_history.clone();
                }
                if !summary.ttft_history_ms.is_empty() {
                    m.ttft_history_ms = summary.ttft_history_ms.clone();
                }
            }
        }
        Ok(models)
    }

    /// Per-model speed history, re-queried only after a run has been recorded.
    async fn model_stats(&self) -> HashMap<String, ModelTelemetrySummary> {
        let version = self.db.stats_version();
        let mut cache = self.stats_cache.lock().await;
        if let Some((cached_at, stats)) = cache.as_ref() {
            if *cached_at == version {
                return stats.clone();
            }
        }
        match self.db.get_all_model_telemetry().await {
            Ok(stats) => {
                *cache = Some((version, stats.clone()));
                stats
            }
            Err(_) => HashMap::new(),
        }
    }

    /// Picks the model for a delegated task, starting LM Studio if needed. See `roles::pick`.
    pub async fn resolve_model(
        &self,
        requested: Option<&str>,
        chat_model: Option<&str>,
    ) -> Result<Picked> {
        let models = self.list_models_waking().await?;
        roles::pick(&*self.config.read().await, &models, requested, chat_model)
    }

    /// The context length `model` runs with, or would get if it were loaded now.
    /// Honors any per-role context override (`main_model` / `bulk_model`) before falling back to
    /// the active hardware profile's default.
    pub async fn context_for(&self, model: &ModelInfo) -> u32 {
        if model.state == provider::ModelState::Loaded && model.active_context_length > 0 {
            return model.active_context_length;
        }
        let cfg = self.config.read().await;
        let wanted = roles::context_length_for(&cfg, &model.id)
            .unwrap_or_else(|| cfg.current_profile().default_context_length);
        wanted.min(model.max_context_length).max(1024)
    }

    /// Makes sure `model_id` is loaded and returns the context length it is running with.
    ///
    /// Runs as its own task. Dropping the returned future (a cancelled chat, a stopped voice
    /// question) stops it before a load starts, but once LM Studio is loading, the load lock is
    /// held until it finishes because the load can't be aborted. That way two loads never overlap.
    pub async fn ensure_model_ready_for_inference(
        self: &Arc<Self>,
        model_id: &str,
    ) -> Result<u32> {
        let cancel = CancellationToken::new();
        let _cancel_on_drop = cancel.clone().drop_guard();
        let core = Arc::clone(self);
        let id = model_id.to_string();
        tokio::spawn(async move { core.load_if_needed(&id, &cancel).await })
            .await
            .map_err(|e| anyhow!("Model load task failed: {e}"))?
    }

    /// The guardrail check and the load run under `model_load_lock`, so two requests for different
    /// models can't both pass the memory check. A model that is already loaded skips the lock, so a
    /// quick chat never waits behind a 60 GB load.
    async fn load_if_needed(&self, model_id: &str, cancel: &CancellationToken) -> Result<u32> {
        self.warmed.lock().await.take_if(|id| id.as_str() == model_id);
        self.until_it_is_gone(model_id, cancel).await;
        let models = self.list_models_waking().await?;
        if let Some(m) = loaded(&models, model_id) {
            return Ok(m.active_context_length.max(1024));
        }

        let _load_guard = self.model_load_lock.lock().await;
        if cancel.is_cancelled() {
            return Err(anyhow!("Cancelled before the model was loaded"));
        }
        // Another request may have loaded it while this one waited, or the user's typing did
        self.warmed.lock().await.take_if(|id| id.as_str() == model_id);
        self.until_it_is_gone(model_id, cancel).await;
        let models = self.list_models().await?;
        if let Some(m) = loaded(&models, model_id) {
            return Ok(m.active_context_length.max(1024));
        }
        let cfg = self.config.read().await.clone();
        let Some(target) = models.iter().find(|m| m.id == model_id).cloned() else {
            let ids: Vec<&str> = models.iter().map(|m| m.id.as_str()).collect();
            return Err(anyhow!(
                "Model `{model_id}` is not installed. {}",
                if ids.is_empty() {
                    "No models are installed.".to_string()
                } else {
                    format!("Installed models: {}", ids.join(", "))
                }
            ));
        };
        let ctx = self.context_for(&target).await;
        self.admit_model_load(&cfg, &target, ctx).await?;
        self.load_model_wait_unlocked(model_id, ctx, &cfg).await?;
        // Asked again, because the engine may have loaded it with a smaller context
        let models = self.list_models().await?;
        Ok(loaded(&models, model_id).map_or(ctx, |m| m.active_context_length.max(1024)))
    }

    /// Loads `model_id` while the user still types, so the answer starts sooner. Only if it fits
    /// beside everything else right now: nothing is unloaded, LM Studio isn't started, and no other
    /// load waits for it. The user didn't ask for this, so it says nothing when it can't.
    /// Returns whether a load was started.
    pub async fn warm_model(self: &Arc<Self>, model_id: &str) -> Result<bool> {
        let cfg = self.config.read().await.clone();
        if cfg.provider_mode != ProviderMode::Live {
            return Ok(false);
        }
        let Ok(load_guard) = Arc::clone(&self.model_load_lock).try_lock_owned() else {
            return Ok(false);
        };
        let models = self.list_models().await?;
        let Some(target) = models
            .into_iter()
            .find(|m| m.id == model_id && m.state == provider::ModelState::Unloaded)
        else {
            return Ok(false);
        };
        let ctx = self.context_for(&target).await;
        let (others, snap) = self.other_loaded(&cfg, &target).await?;
        if others.len() >= cfg.current_profile().max_concurrent_models
            || required_gb(&target, ctx) > snap.free_for_models_gb
            || MemoryState::from_level(&snap.pressure_level) != MemoryState::Enough
        {
            return Ok(false);
        }

        *self.warmed.lock().await = Some(target.id.clone());
        let core = Arc::clone(self);
        tokio::spawn(async move {
            let _held_guard = load_guard;
            if let Err(err) = core.load_model_wait_unlocked(&target.id, ctx, &cfg).await {
                tracing::warn!("Could not load {} ahead of time: {err}", target.id);
                core.warmed.lock().await.take_if(|id| *id == target.id);
            }
        });
        Ok(true)
    }

    /// The memory guardrail. Refuses the load if it would exceed the model limit or the memory
    /// budget. When the profile allows it, idle models are unloaded to make room: only as many as
    /// needed, this app's own first, and none at all if the new model wouldn't fit anyway. One that
    /// was only loaded ahead of time makes way in every profile.
    /// Call with `model_load_lock` held.
    async fn admit_model_load(&self, cfg: &AppConfig, target: &ModelInfo, ctx: u32) -> Result<()> {
        let profile = cfg.current_profile();
        let required_gb = required_gb(target, ctx);

        let (mut others, mut snap) = self.other_loaded(cfg, target).await?;
        let mut warmed = self.warmed.lock().await.clone();
        if let Some(id) = &warmed {
            // Gone since, and loaded again by the user in LM Studio
            if !self.owned_models.lock().await.contains_key(id) {
                warmed = None;
            }
        }
        let unasked = |m: &ModelInfo| warmed.as_ref() == Some(&m.id);
        if profile.auto_unload_on_switch || others.iter().any(unasked) {
            let busy = self.busy_models().await;
            let mut idle: Vec<ModelInfo> = others
                .iter()
                .filter(|m| profile.auto_unload_on_switch || unasked(m))
                .filter(|m| !busy.contains(&m.id))
                .cloned()
                .collect();
            let could_free: f64 = idle.iter().map(ModelInfo::loaded_total_gb).sum();
            let possible = others.len() - idle.len() < profile.max_concurrent_models
                && required_gb <= snap.free_for_models_gb + could_free;
            if possible {
                let owned = self.owned_models.lock().await.clone();
                let ours = |m: &ModelInfo| owned.contains_key(&m.id);
                // `pop` takes from the end: what nobody asked for, own models, then the largest
                idle.sort_by(|a, b| {
                    unasked(a)
                        .cmp(&unasked(b))
                        .then(ours(a).cmp(&ours(b)))
                        .then(a.loaded_total_gb().total_cmp(&b.loaded_total_gb()))
                });
                while others.len() >= profile.max_concurrent_models
                    || required_gb > snap.free_for_models_gb
                {
                    let Some(next) = idle.pop() else { break };
                    // A chat may have started on it while the previous one was unloading
                    match self.unload_if_idle(&next.id).await {
                        Ok(true) => {}
                        Ok(false) => continue,
                        Err(err) => {
                            tracing::warn!("Could not unload idle model {}: {err}", next.id);
                            continue;
                        }
                    }
                    (others, snap) = self.other_loaded(cfg, target).await?;
                    // macOS can take a moment to hand the memory back
                    for _ in 0..4 {
                        if required_gb <= snap.free_for_models_gb {
                            break;
                        }
                        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
                        (others, snap) = self.other_loaded(cfg, target).await?;
                    }
                }
            }
        }

        let names = others.iter().map(|m| m.display_name.as_str()).collect::<Vec<_>>().join(" and ");
        if others.len() >= profile.max_concurrent_models {
            return Err(anyhow!(
                "{} can't load: {names} {} loaded, and your limit is {}. Unload one first, or raise “Models loaded at once” in Settings.",
                target.display_name,
                if others.len() == 1 { "is" } else { "are" },
                profile.max_concurrent_models
            ));
        }
        if required_gb > snap.free_for_models_gb {
            let free = snap.free_for_models_gb;
            let could_free: f64 = others.iter().map(ModelInfo::loaded_total_gb).sum();
            let smaller = |limit_gb| smaller_setting(cfg, target, ctx, limit_gb);
            let hint = if required_gb <= free + could_free {
                let or = smaller(free).map(|change| format!(" Beside it, {change}"));
                format!("Unload {names} first.{}", or.unwrap_or_default())
            } else if let Some(change) = smaller(free) {
                format!("Here {change}")
            } else if let Some(change) = smaller(free + could_free) {
                format!("Unload {names} first. Then {change}")
            } else {
                format!(
                    "Close other apps, pick a smaller model, or lower “How much a chat can hold” or “Chats running at once” in Settings. Models may use {:.0} GB of this Mac's {:.0} GB.",
                    profile.metal_budget_gb, snap.total_system_gb
                )
            };
            let chats = match target.parallel_jobs {
                0 | 1 => String::new(),
                n => format!(" for itself and {n} chats at once"),
            };
            return Err(anyhow!(
                "{} needs about {required_gb:.1} GB{chats}, and {:.1} GB is free for models. {hint}",
                target.display_name,
                snap.free_for_models_gb
            ));
        }
        Ok(())
    }

    /// Every loaded model except `target`, and memory as it is now.
    async fn other_loaded(
        &self,
        cfg: &AppConfig,
        target: &ModelInfo,
    ) -> Result<(Vec<ModelInfo>, MemorySnapshot)> {
        let models = self.list_models().await?;
        let snap = sample_memory_async(cfg.clone(), models.clone(), false).await;
        let others = models
            .into_iter()
            .filter(|m| m.state == provider::ModelState::Loaded && m.id != target.id)
            .collect();
        Ok((others, snap))
    }

    /// Models that are loading or answering. A job still in line doesn't need its model yet.
    pub async fn busy_models(&self) -> HashSet<String> {
        let runs = self.runner.active_runs().await;
        runs.into_iter()
            .filter(|r| r.phase != "queued")
            .map(|r| r.model_id)
            .collect()
    }

    /// Loads a model and waits for the result, publishing progress. Call with `model_load_lock` held.
    async fn load_model_wait_unlocked(
        &self,
        model_id: &str,
        context_length: u32,
        cfg: &AppConfig,
    ) -> Result<()> {
        let provider = self.active_provider().await;
        self.known_context_lengths
            .write()
            .await
            .insert(model_id.to_string(), context_length);
        // Recorded before the load, so quitting halfway through still cleans up
        if cfg.provider_mode == ProviderMode::Live {
            self.owned_models
                .lock()
                .await
                .insert(model_id.to_string(), None);
        }
        self.runner.note_load(model_id);
        let mut progress_rx = match provider.load_model(model_id, context_length).await {
            Ok(rx) => rx,
            Err(err) => {
                self.owned_models.lock().await.remove(model_id);
                return Err(err);
            }
        };

        while let Some(update) = progress_rx.recv().await {
            let state = if update.failed {
                "unloaded"
            } else if update.done {
                "loaded"
            } else {
                "loading"
            };
            self.events.publish(AppEvent::ModelLoadProgress {
                model_id: update.model_id.clone(),
                pct: update.pct,
                state: state.to_string(),
            });
            // The engine may have loaded less than was asked for. More was never budgeted
            if let Some(real) = update.context_length {
                self.known_context_lengths
                    .write()
                    .await
                    .insert(model_id.to_string(), real.min(context_length));
            }
            if let (Some(copy), Some(ours)) = (
                &update.instance_id,
                self.owned_models.lock().await.get_mut(model_id),
            ) {
                *ours = Some(copy.clone());
            }
            if update.done {
                if let Ok(models) = self.list_models().await {
                    self.events.publish(AppEvent::ModelsUpdated(models.clone()));
                    self.tell_about_larger_context(&models, model_id).await;
                    let snap = sample_memory_async(cfg.clone(), models, false).await;
                    self.events.publish(AppEvent::MemoryUpdated(snap));
                }
            }
            if update.failed {
                self.owned_models.lock().await.remove(model_id);
                self.known_context_lengths
                    .write()
                    .await
                    .remove(model_id);
                return Err(anyhow!(
                    "{}",
                    update
                        .error
                        .unwrap_or_else(|| format!("Failed to load model {model_id}"))
                ));
            }
            if update.done {
                return Ok(());
            }
        }

        Err(anyhow!(
            "Model load stream closed unexpectedly before {model_id} finished loading"
        ))
    }

    /// Says once per model that LM Studio loaded more context than it was asked for.
    async fn tell_about_larger_context(&self, models: &[ModelInfo], model_id: &str) {
        let Some(m) = loaded(models, model_id).filter(|m| m.reported_context_length > 0) else {
            return;
        };
        let (reported, used) = (m.reported_context_length, m.active_context_length);
        tracing::warn!("{model_id} was loaded with {reported} tokens of context; using {used}");
        if self.larger_context_told.lock().await.insert(m.id.clone()) {
            self.events.publish(AppEvent::notice(format!(
                "LM Studio loaded {} with more context than GLASSROOM asked for ({reported} instead of {used} tokens). GLASSROOM stays within {used}, which is what fits your memory budget.",
                m.display_name
            )));
        }
    }

    /// Forgets once a model is gone, however that happened, what was asked for and that this app
    /// loaded it. Whoever loads it next decides again, and it is theirs.
    pub async fn forget_unloaded(&self, models: &[ModelInfo]) {
        let gone = |id: &String| loaded(models, id).is_none();
        if !self.known_context_lengths.read().await.keys().any(gone)
            && !self.owned_models.lock().await.keys().any(gone)
        {
            return;
        }
        // A model that is loading isn't in the list yet, and the list may be older than the load
        let Ok(_no_load) = self.model_load_lock.try_lock() else {
            return;
        };
        let Ok(models) = self.list_models().await else {
            return;
        };
        self.known_context_lengths
            .write()
            .await
            .retain(|id, _| loaded(&models, id).is_some());
        self.owned_models
            .lock()
            .await
            .retain(|id, _| loaded(&models, id).is_some());
    }

    /// Loads a model from the UI. Returns once the guardrail has passed; the load itself continues
    /// in the background with the lock held, so no chat or MCP request can slip past mid-load.
    /// A `context_length` of 0 means the one from the settings, see `context_for`.
    pub async fn load_model(
        self: &Arc<Self>,
        model_id: &str,
        context_length: u32,
    ) -> Result<Vec<ModelInfo>> {
        let load_guard = Arc::clone(&self.model_load_lock).lock_owned().await;
        let models = self.list_models_waking().await?;
        let cfg = self.config.read().await.clone();
        let target = models
            .iter()
            .find(|m| m.id == model_id)
            .cloned()
            .ok_or_else(|| anyhow!("Model `{model_id}` is not installed"))?;
        if target.state == provider::ModelState::Loaded {
            return Ok(models);
        }
        let ctx = match context_length {
            0 => self.context_for(&target).await,
            n => n.min(target.max_context_length).max(1024),
        };
        self.admit_model_load(&cfg, &target, ctx).await?;
        self.warmed.lock().await.take_if(|id| id.as_str() == model_id);

        let core = Arc::clone(self);
        let id = model_id.to_string();
        tokio::spawn(async move {
            let _held_guard = load_guard;
            if let Err(err) = core.load_model_wait_unlocked(&id, ctx, &cfg).await {
                core.events
                    .publish(AppEvent::notice(format!("Could not load {id}: {err}")));
            }
        });

        // The provider may not show the load yet, so mark it for the UI
        let mut models = self.list_models().await?;
        if let Some(m) = models.iter_mut().find(|m| m.id == model_id) {
            if m.state == provider::ModelState::Unloaded {
                m.state = provider::ModelState::Loading;
            }
        }
        Ok(models)
    }

    /// Folders the user allowed despite git settings that run programs.
    pub async fn trusted_repos(&self) -> diff::TrustedRepos {
        let mut ui = self.db.get_all_ui_state().await.unwrap_or_default();
        ui.remove(TRUSTED_REPOS_KEY)
            .and_then(|v| serde_json::from_value(v).ok())
            .unwrap_or_default()
    }

    /// Allows a folder with exactly the settings the user was shown. If they change, it asks again.
    pub async fn trust_repo(&self, path: &str, seen_settings: &str) -> Result<()> {
        let mut trusted = self.trusted_repos().await;
        trusted.insert(path.to_string(), seen_settings.to_string());
        self.db
            .set_ui_state(TRUSTED_REPOS_KEY, &serde_json::to_value(trusted)?)
            .await
    }

    /// The real path of a folder the user wants to share with agents, or why it can't be shared.
    pub async fn check_shared_folder(&self, path: String) -> Result<String> {
        let real = tokio::task::spawn_blocking(move || files::shareable_folder(&path)).await??;
        Ok(real.display().to_string())
    }

    pub async fn memory_breakdown(&self) -> MemoryBreakdown {
        let cfg = self.config.read().await.clone();
        let models = self.list_models().await.unwrap_or_default();
        sample_memory_breakdown_async(cfg, models).await
    }

    /// Searches the Model Shop, and says of each model what it would need here with its chats and
    /// whether it is installed.
    pub async fn search_model_shop(
        &self,
        source: &str,
        query: Option<&str>,
        newest: bool,
    ) -> Result<Vec<shop::ShopModelItem>> {
        let mut items = shop::search_model_shop(source, query, newest).await?;
        shop::read_details(&items).await;
        items.retain(|item| !shop::is_helper(item));
        let cfg = self.config.read().await.clone();
        for item in &mut items {
            shop::add_details(item);
            size_up(item, &cfg);
        }
        Ok(items)
    }

    /// Starts a model download and returns immediately. Progress and completion arrive as
    /// `DownloadProgress` events; the model list refreshes when the download completes.
    pub async fn download_shop_model(self: &Arc<Self>, item: shop::ShopModelItem) -> Result<()> {
        if !self.downloads.lock().await.insert(item.id.clone()) {
            return Err(anyhow!("{} is already downloading", item.display_name));
        }
        let cfg = self.config.read().await.clone();
        let core = Arc::clone(self);
        // Only a warning: macOS may clear space by itself, and the size can be an estimate
        let free = provider::layout::free_disk_gb().filter(|_| cfg.provider_mode == ProviderMode::Live);
        if let Some(free) = free.filter(|free| *free < item.estimated_size_gb) {
            self.events.publish(AppEvent::lasting_notice(format!(
                "{} takes {:.1} GB, and the disk has {free:.1} GB free. The download may stop halfway.",
                item.display_name, item.estimated_size_gb
            )));
        }
        self.publish_download(&item, DownloadStatus::Downloading, 0, 0, None);
        tokio::spawn(async move {
            let before = core.model_ids().await;
            let result = match cfg.provider_mode {
                ProviderMode::Mock => core.mock_download(&item).await,
                ProviderMode::Live => core.live_download(&cfg, &item).await,
            };
            let arrived = result.is_ok() && cfg.provider_mode == ProviderMode::Live;
            core.end_download(&item, result, &before).await;
            if arrived && !before.is_empty() && !core.has_new_model(&before).await {
                core.events.publish(AppEvent::lasting_notice(format!(
                    "{} is downloaded, but LM Studio shows no new model for it. It has probably filed it as another version of a model you already have, and goes on using the version chosen there. You can choose in LM Studio, under My Models.",
                    item.display_name
                )));
            }
        });
        Ok(())
    }

    fn publish_download(
        &self,
        item: &shop::ShopModelItem,
        status: DownloadStatus,
        downloaded_bytes: u64,
        total_bytes: u64,
        error: Option<String>,
    ) {
        self.events.publish(AppEvent::DownloadProgress {
            id: item.id.clone(),
            label: item.display_name.clone(),
            status,
            downloaded_bytes,
            total_bytes,
            error,
        });
    }

    async fn mock_download(&self, item: &shop::ShopModelItem) -> Result<u64> {
        let total = (item.estimated_size_gb * 1e9) as u64;
        for step in 1..=5u64 {
            tokio::time::sleep(std::time::Duration::from_millis(130)).await;
            self.publish_download(
                item,
                DownloadStatus::Downloading,
                total * step / 5,
                total,
                None,
            );
        }
        self.mock_provider
            .add_model(shop::shop_item_to_model_info(item))
            .await;
        Ok(total)
    }

    /// Goes on with the download this app was told to follow earlier, or starts one.
    async fn live_download(&self, cfg: &AppConfig, item: &shop::ShopModelItem) -> Result<u64> {
        // Starts LM Studio if it is closed. An earlier download would be looked for a minute long
        self.list_models_waking().await?;
        let base = cfg.lm_studio_base_url.trim_end_matches('/');
        let client = reqwest::Client::builder()
            .timeout(std::time::Duration::from_secs(30))
            .build()?;
        let saved = self.saved_downloads().await.into_iter().find(|saved| saved.item.id == item.id);
        if let Some(saved) = saved
            && let Some(total) = self.follow_download(&client, base, item, saved.job, Default::default()).await?
        {
            return Ok(total);
        }
        // The API takes a catalog ID or a full Hugging Face link; shop items are Hugging Face repos
        let mut request = serde_json::json!({ "model": item.url });
        if let Some(file) = &item.gguf_file {
            request["quantization"] = file.as_str().into();
        }
        let resp = client
            .post(format!("{base}/api/v1/models/download"))
            .json(&request)
            .send()
            .await
            .map_err(|e| anyhow!("LM Studio is not reachable: {e}"))?;
        let http = resp.status();
        let state: serde_json::Value = resp.json().await.unwrap_or_default();
        if !http.is_success() {
            return Err(anyhow!(
                "LM Studio refused the download: {}",
                api_error(&state, http)
            ));
        }
        let job = state["job_id"].as_str().unwrap_or_default().to_string();
        if !job.is_empty() {
            let saved = serde_json::to_value(SavedDownload { item: item.clone(), job: job.clone() })?;
            if let Err(err) = self.db.set_ui_state(&download_key(&item.id), &saved).await {
                tracing::warn!("A download will be forgotten when the app closes: {err}");
            }
        }
        self.follow_download(&client, base, item, job, state)
            .await?
            .ok_or_else(|| anyhow!("LM Studio no longer knows this download (was it restarted?)"))
    }

    /// Follows a download in LM Studio to its end. None if LM Studio doesn't know it. `state` is
    /// what it said last, if anything.
    async fn follow_download(
        &self,
        client: &reqwest::Client,
        base: &str,
        item: &shop::ShopModelItem,
        job: String,
        mut state: serde_json::Value,
    ) -> Result<Option<u64>> {
        let key = download_key(&item.id);
        let mut misses = 0;
        loop {
            let total = state["total_size_bytes"].as_u64().unwrap_or(0);
            let done = state["downloaded_bytes"].as_u64().unwrap_or(0);
            match state["status"].as_str().unwrap_or_default() {
                "completed" | "already_downloaded" => {
                    self.db.forget_ui_state(&key).await?;
                    return Ok(Some(total));
                }
                "failed" => {
                    self.db.forget_ui_state(&key).await?;
                    return Err(anyhow!("LM Studio reported that the download failed"));
                }
                "paused" => {
                    self.fetching().set(&item.id, false);
                    self.publish_download(item, DownloadStatus::Paused, done, total, None);
                }
                // Asked for the first time after a start
                "" => {}
                _ => {
                    self.fetching().set(&item.id, true);
                    self.publish_download(item, DownloadStatus::Downloading, done, total, None);
                }
            }
            if job.is_empty() {
                return Err(anyhow!("LM Studio returned no download job"));
            }
            if !state.is_null() {
                tokio::time::sleep(std::time::Duration::from_secs(2)).await;
            }
            let polled = client
                .get(format!("{base}/api/v1/models/download/status/{job}"))
                .send()
                .await;
            if polled.as_ref().is_ok_and(|r| r.status() == reqwest::StatusCode::NOT_FOUND) {
                self.db.forget_ui_state(&key).await?;
                return Ok(None);
            }
            let said = match polled {
                Ok(r) if r.status().is_success() => r.json::<serde_json::Value>().await.ok(),
                _ => None,
            };
            // Another program may answer on this port, with a page of its own
            if let Some(said) = said.filter(|said| said["status"].is_string()) {
                misses = 0;
                state = said;
                continue;
            }
            misses += 1;
            if misses > 30 {
                return Err(anyhow!("Lost contact with LM Studio during the download"));
            }
            if state.is_null() {
                tokio::time::sleep(std::time::Duration::from_secs(2)).await;
            }
        }
    }

    async fn saved_downloads(&self) -> Vec<SavedDownload> {
        let ui = self.db.get_all_ui_state().await.unwrap_or_default();
        let saved = ui.into_iter().filter(|(key, _)| key.starts_with(DOWNLOAD_KEY));
        saved.filter_map(|(_, value)| serde_json::from_value(value).ok()).collect()
    }

    /// Follows the downloads again that were still running when the app was closed.
    pub async fn resume_downloads(self: &Arc<Self>) {
        let cfg = self.config.read().await.clone();
        if cfg.provider_mode != ProviderMode::Live {
            return;
        }
        for SavedDownload { item, job } in self.saved_downloads().await {
            if !self.downloads.lock().await.insert(item.id.clone()) {
                continue;
            }
            let (core, cfg) = (Arc::clone(self), cfg.clone());
            tokio::spawn(async move {
                let before = core.model_ids().await;
                let base = cfg.lm_studio_base_url.trim_end_matches('/');
                let client = reqwest::Client::builder().timeout(std::time::Duration::from_secs(30)).build();
                let ended = match client {
                    Ok(client) => core.follow_download(&client, base, &item, job, Default::default()).await,
                    Err(err) => Err(err.into()),
                };
                let bytes = item.size_is_exact.then_some((item.estimated_size_gb * 1024f64.powi(3)) as u64);
                let ended = match ended {
                    Ok(Some(total)) => Ok(total),
                    Ok(None) if provider::layout::is_installed(&item.id, bytes, item.gguf_file.as_deref()) => Ok(0),
                    Ok(None) => Err(anyhow!(
                        "LM Studio no longer knows this download. Start it again in the Model Shop"
                    )),
                    Err(err) => Err(err),
                };
                // The page of the shop may not be open, and a passing message is easy to miss
                core.events.publish(AppEvent::lasting_notice(match &ended {
                    Ok(_) => format!("{} has finished downloading.", item.display_name),
                    Err(err) => format!("The download of {} stopped: {err}.", item.display_name),
                }));
                core.end_download(&item, ended, &before).await;
            });
        }
    }

    async fn model_ids(&self) -> HashSet<String> {
        let models = self.list_models().await.unwrap_or_default();
        models.into_iter().map(|m| m.id).collect()
    }

    /// LM Studio may take a moment to list what it has just downloaded.
    async fn has_new_model(&self, before: &HashSet<String>) -> bool {
        for _ in 0..5 {
            match self.list_models().await {
                Ok(models) if models.iter().all(|m| before.contains(&m.id)) => {}
                // Without a list there is nothing to say either
                _ => return true,
            }
            tokio::time::sleep(std::time::Duration::from_secs(2)).await;
        }
        false
    }

    /// `before` are the models that were there when the download began.
    async fn end_download(&self, item: &shop::ShopModelItem, ended: Result<u64>, before: &HashSet<String>) {
        self.fetching().end(&item.id);
        self.downloads.lock().await.remove(&item.id);
        match ended {
            Ok(total) => {
                if let Ok(models) = self.list_models().await {
                    let new = models.iter().find(|m| m.thinking_hidden && !before.contains(&m.id));
                    if let Some(new) = new.filter(|_| !before.is_empty()) {
                        self.events.publish(AppEvent::lasting_notice(format!(
                            "LM Studio doesn't offer the thinking setting of {}, so it may think long about simple jobs. Under Models, its role says what helps.",
                            new.display_name
                        )));
                    }
                    self.events.publish(AppEvent::ModelsUpdated(models));
                }
                self.publish_download(item, DownloadStatus::Completed, total, total, None);
            }
            Err(err) => {
                self.publish_download(item, DownloadStatus::Failed, 0, 0, Some(err.to_string()))
            }
        }
    }

    fn fetching(&self) -> std::sync::MutexGuard<'_, Fetching> {
        self.fetching.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Downloads the active profile's speech-to-text model into Glassroom's models folder.
    pub async fn download_stt_model(self: &Arc<Self>) -> Result<()> {
        let file = self.config.read().await.current_profile().voice_stt_model;
        if voice::stt::SttWorker::resolve_whisper_model(&file).is_some() {
            return Err(anyhow!("{file} is already installed"));
        }
        if !self.downloads.lock().await.insert(file.clone()) {
            return Err(anyhow!("{file} is already downloading"));
        }
        let core = Arc::clone(self);
        tokio::spawn(async move {
            core.run_voice_download(&file, "Speech-to-text model", |report| {
                voice::stt::download_whisper_model(&file, report)
            })
            .await;
        });
        Ok(())
    }

    /// Fetches the voice that reads answers and announcements aloud. Without it the app is silent.
    pub async fn download_tts_model(self: &Arc<Self>) -> Result<()> {
        if voice::tts::voice_model_present() {
            return Err(anyhow!("The speech voice is already installed"));
        }
        if !self
            .downloads
            .lock()
            .await
            .insert(TTS_DOWNLOAD_ID.to_string())
        {
            return Err(anyhow!("The speech voice is already downloading"));
        }
        let core = Arc::clone(self);
        tokio::spawn(async move {
            core.run_voice_download(TTS_DOWNLOAD_ID, "Speech voice", |report| {
                voice::tts::download_voice_model(report)
            })
            .await;
        });
        Ok(())
    }

    /// Runs one download, turning its progress and result into events.
    async fn run_voice_download<'a, F>(
        &'a self,
        id: &'a str,
        label: &'a str,
        download: impl FnOnce(Box<dyn FnMut(u64, u64) + Send + 'a>) -> F,
    ) where
        F: Future<Output = Result<u64>>,
    {
        let publish = move |status, done, total, error| {
            self.events.publish(AppEvent::DownloadProgress {
                id: id.to_string(),
                label: label.to_string(),
                status,
                downloaded_bytes: done,
                total_bytes: total,
                error,
            });
        };
        publish(DownloadStatus::Downloading, 0, 0, None);
        let result = download(Box::new(move |done, total| {
            publish(DownloadStatus::Downloading, done, total, None)
        }))
        .await;
        self.downloads.lock().await.remove(id);
        match result {
            Ok(total) => {
                self.voice.refresh(self).await;
                publish(DownloadStatus::Completed, total, total, None);
            }
            Err(err) => publish(DownloadStatus::Failed, 0, 0, Some(err.to_string())),
        }
    }

    /// Unloads a model because the user said so. What runs on it or waits for it stops first:
    /// an agent's job would take the missing model for a crash and load it again.
    pub async fn unload_for_user(&self, model_id: &str) -> Result<Vec<ModelInfo>> {
        let _leaving = self.let_go(model_id);
        let stopped = self.runner.cancel_model(model_id, CancelledBy::User).await;
        if stopped > 0 {
            let what = if stopped == 1 { "One job".to_string() } else { format!("{stopped} jobs") };
            self.events.publish(AppEvent::notice(format!(
                "{what} on {model_id} stopped, because you unloaded it."
            )));
        }
        self.unload_model(model_id).await
    }

    /// False if a job runs on it or waits for it.
    pub async fn unload_if_idle(&self, model_id: &str) -> Result<bool> {
        // First this, then the look: a job that comes in between sees one or is seen by the other
        let _leaving = self.let_go(model_id);
        if self.busy_models().await.contains(model_id) {
            return Ok(false);
        }
        self.unload_model(model_id).await?;
        Ok(true)
    }

    fn leaving(&self) -> std::sync::MutexGuard<'_, HashMap<String, usize>> {
        self.leaving.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn let_go(&self, model_id: &str) -> Leaving<'_> {
        *self.leaving().entry(model_id.to_string()).or_default() += 1;
        Leaving { core: self, model_id: model_id.to_string() }
    }

    /// LM Studio lists a model as loaded until it is gone, and breaks off what comes meanwhile.
    async fn until_it_is_gone(&self, model_id: &str, cancel: &CancellationToken) {
        while !cancel.is_cancelled() && self.leaving().contains_key(model_id) {
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
    }

    pub async fn unload_model(&self, model_id: &str) -> Result<Vec<ModelInfo>> {
        let _leaving = self.let_go(model_id);
        let provider = self.active_provider().await;
        provider.unload_model(model_id).await?;
        self.known_context_lengths
            .write()
            .await
            .remove(model_id);
        self.owned_models.lock().await.remove(model_id);
        let models = self.list_models().await?;
        let cfg = self.config.read().await.clone();
        self.events.publish(AppEvent::ModelsUpdated(models.clone()));
        let snap = sample_memory_async(cfg, models.clone(), false).await;
        self.events.publish(AppEvent::MemoryUpdated(snap));
        Ok(models)
    }

    pub async fn start_chat_turn(
        self: &Arc<Self>,
        req: StartTurnRequest,
    ) -> Result<(StartedTurn, oneshot::Receiver<CompletedRunOutput>)> {
        // Reserve the slot and the chat FIRST, so a refused call never loads or unloads models
        let permit = self.runner.admit(req.chat_id.as_deref(), &req.origin, &req.model_id)?;
        let provider = self.active_provider().await;
        let core_bg = Arc::clone(self);
        let model_id = req.model_id.clone();

        // Create chat, persist user message, and return StartedTurn + job_id IMMEDIATELY while
        // running the memory guardrail & model pre-load inside the background job!
        let started = self
            .runner
            .start_turn_async_load(
                provider,
                req,
                permit,
                Box::new(move || {
                    let (core, id) = (Arc::clone(&core_bg), model_id.clone());
                    Box::pin(async move { core.ensure_model_ready_for_inference(&id).await })
                }),
            )
            .await;
        // Memory is about to change, and the watch may be resting
        self.sampler_wake.notify_one();
        started
    }

    /// Stops a run because the user asked.
    pub async fn cancel_run(&self, chat_or_job_id: &str) -> bool {
        self.cancel_run_by(chat_or_job_id, CancelledBy::User).await
    }

    pub async fn cancel_run_by(&self, chat_or_job_id: &str, by: CancelledBy) -> bool {
        self.runner.cancel_run(chat_or_job_id, by).await
    }

    pub async fn list_chats(&self) -> Result<Vec<ChatRecord>> {
        self.db.list_chats().await
    }

    pub async fn list_chats_page(&self, offset: u32) -> Result<Vec<ChatRecord>> {
        self.db.list_chats_page(offset).await
    }

    pub async fn folder_counts(&self) -> Result<Vec<(Option<String>, u32)>> {
        self.db.folder_counts().await
    }

    pub async fn list_folder_page(
        &self,
        folder: Option<&str>,
        known: &[String],
        offset: u32,
    ) -> Result<Vec<ChatRecord>> {
        self.db.list_folder_page(folder, known, offset).await
    }

    pub async fn search_chats(&self, query: &str) -> Result<Vec<ChatRecord>> {
        self.db.search_chats(query).await
    }

    pub async fn get_chat_detail(&self, chat_id: &str) -> Result<Option<ChatDetail>> {
        self.db.get_chat_detail(chat_id).await
    }

    pub async fn delete_chat(&self, chat_id: &str) -> Result<()> {
        // Cancel any active generation before removing the chat so we never leak GPU/tasks
        self.cancel_run(chat_id).await;
        self.db.delete_chat(chat_id).await?;
        self.events.publish(AppEvent::ChatDeleted {
            chat_id: chat_id.to_string(),
        });
        Ok(())
    }

    pub async fn update_chat_folder(&self, chat_id: &str, folder_id: Option<&str>) -> Result<()> {
        self.db.update_chat_folder(chat_id, folder_id).await?;
        if let Some(chat) = self.db.get_chat(chat_id).await? {
            self.events.publish(AppEvent::ChatUpdated(chat));
        }
        Ok(())
    }

    /// One line, at most `MAX_TITLE_CHARS`. The chat keeps its place in the list.
    pub async fn rename_chat(&self, chat_id: &str, title: &str) -> Result<()> {
        let one_line = title.split_whitespace().collect::<Vec<_>>().join(" ");
        let title: String = one_line.chars().take(MAX_TITLE_CHARS).collect();
        if title.is_empty() {
            return Err(anyhow!("a chat needs a name"));
        }
        self.db.rename_chat(chat_id, &title).await?;
        self.runner.note_title(chat_id, &title).await;
        if let Some(chat) = self.db.get_chat(chat_id).await? {
            self.events.publish(AppEvent::ChatUpdated(chat));
        }
        Ok(())
    }

    /// The folder with a model's files, to show it in the Finder.
    pub async fn model_folder(&self, model_id: &str) -> Result<PathBuf> {
        let models = self.list_models().await?;
        let model = models.iter().find(|m| m.id == model_id).ok_or_else(|| anyhow!("{model_id} isn't installed"))?;
        provider::layout::folder_to_show(&model.id, model.size_gb)
            .ok_or_else(|| anyhow!("LM Studio's folder with the models isn't there"))
    }

    pub async fn get_active_runs(&self) -> Vec<ActiveRunSummary> {
        self.runner.active_runs().await
    }

    pub async fn get_job_status(&self, job_id: &str) -> Option<JobStatusSnapshot> {
        self.runner.get_job_status(job_id).await
    }

    pub async fn set_provider_mode(self: &Arc<Self>, mode: ProviderMode) -> Result<BootstrapState> {
        {
            let _one_at_a_time = self.settings_lock.lock().await;
            let mut cfg = self.config.write().await;
            cfg.provider_mode = mode;
            cfg.auto_live = false;
            cfg.save_to(&self.config_path)?;
            self.events.publish(AppEvent::SettingsChanged(cfg.clone()));
        }
        self.startup().await;
        let state = self.bootstrap_state().await?;
        self.events
            .publish(AppEvent::ModelsUpdated(state.models.clone()));
        self.events
            .publish(AppEvent::MemoryUpdated(state.memory.clone()));
        Ok(state)
    }

    /// True once LM Studio is there after this app was opened without it. A user who chose the
    /// invented answers keeps them.
    async fn lm_studio_has_come(&self) -> bool {
        let waits = {
            let cfg = self.config.read().await;
            cfg.provider_mode == ProviderMode::Mock && cfg.auto_live
        };
        waits
            && self.runner.active_runs().await.is_empty()
            && tokio::task::spawn_blocking(LifecycleManager::resolve_lms_binary)
                .await
                .is_ok_and(|found| found.is_some())
    }

    /// Boxed, because the start this leads to is also what began the watch that calls it.
    fn go_live(self: Arc<Self>) -> futures::future::BoxFuture<'static, ()> {
        Box::pin(async move {
            match self.set_provider_mode(ProviderMode::Live).await {
                Ok(_) => self.events.publish(AppEvent::lasting_notice(
                    "LM Studio is here now, so GLASSROOM uses your real models from now on.",
                )),
                Err(err) => tracing::warn!("Could not switch to live mode: {err}"),
            }
        })
    }

    pub async fn bootstrap_state(&self) -> Result<BootstrapState> {
        let models = self.list_models().await.unwrap_or_default();
        self.state_with(models, false).await
    }

    /// The state for a window that just opened. The chats don't wait for a slow LM Studio.
    pub async fn first_state(&self) -> Result<BootstrapState> {
        match tokio::time::timeout(FIRST_LIST_WAIT, self.list_models()).await {
            Ok(listed) => self.state_with(listed.unwrap_or_default(), false).await,
            Err(_) => self.state_with(Vec::new(), true).await,
        }
    }

    async fn state_with(
        &self,
        models: Vec<ModelInfo>,
        models_pending: bool,
    ) -> Result<BootstrapState> {
        let config = self.config.read().await.clone();
        // An empty list would look as if every chat were gone
        let chats = self
            .db
            .list_chats()
            .await
            .context("Your chats can't be read")?;
        let active_runs = self.runner.active_runs().await;
        let memory = sample_memory_async(config.clone(), models.clone(), false).await;
        let (engine_health, engine_detail) = self.engine_health.read().await.clone();

        let activity_24h = self.db.get_24h_activity().await.unwrap_or_default();

        let ui_state = self.db.get_all_ui_state().await.unwrap_or_default();
        let mcp_endpoint = self
            .mcp_handle
            .read()
            .await
            .as_ref()
            .map(|h| format!("http://{}/mcp", h.addr));
        let voice = self.voice.snapshot(self).await;

        Ok(BootstrapState {
            config,
            models,
            models_pending,
            chats,
            active_runs,
            memory,
            engine_health,
            engine_detail,
            activity_24h,
            lms_env: self.lifecycle.environment_info(),
            mcp_endpoint,
            mcp_error: self.mcp_bind_error.read().await.clone(),
            agent_calls: self.agent_calls(),
            voice,
            ui_state,
        })
    }

    pub async fn shutdown(&self) {
        // 1. Stop taking agent requests, then cancel active runs and wait for their last writes
        if let Some(mcp) = self.mcp_handle.write().await.take() {
            mcp.shutdown();
        }
        self.runner.cancel_all_and_wait().await;
        // 2. Checkpoint SQLite and close it. The user's data is safe from here on
        self.db.shutdown().await;
        // 3. Stop the audio threads and unload only the models this app loaded
        tokio::join!(self.voice.shutdown_async(), self.unload_owned());
        // 4. Stop LM Studio if this app started it, unless it is fetching a model
        if !self.fetching().models.is_empty() {
            tracing::info!("LM Studio stays open, because it is downloading a model");
            return;
        }
        let cfg = self.config.read().await.clone();
        self.lifecycle.graceful_shutdown(&cfg).await;
    }

    /// Unloads the copy this app loaded and leaves any other alone.
    async fn unload_own_copy(&self, model_id: &str, models: &[ModelInfo]) -> Result<()> {
        let ours = self.owned_models.lock().await.get(model_id).cloned().flatten();
        let first = loaded(models, model_id).and_then(|m| m.instance_ids.first().cloned());
        let copy = ours.or(first).unwrap_or_else(|| model_id.to_string());
        let live = self.live_provider.read().await.clone();
        live.unload_instance(&copy).await?;
        self.owned_models.lock().await.remove(model_id);
        self.known_context_lengths.write().await.remove(model_id);
        Ok(())
    }

    /// Acts on macOS's memory pressure: offers the largest idle model for unloading, and when it
    /// is critical, unloads this app's own idle models without asking.
    pub async fn relieve_pressure(&self, watch: &mut PressureWatch, step: PressureStep) {
        if step == PressureStep::Nothing {
            return;
        }
        let Ok(models) = self.list_models().await else {
            return;
        };
        let busy = self.busy_models().await;
        let mut idle: Vec<&ModelInfo> = models
            .iter()
            .filter(|m| m.state == provider::ModelState::Loaded && !busy.contains(&m.id))
            .collect();
        idle.sort_by(|a, b| b.loaded_total_gb().total_cmp(&a.loaded_total_gb()));

        if step == PressureStep::Unload {
            // Drop cached Whisper Metal context first (reloads in <300ms from APFS page cache)
            self.voice.evict_stt_cache();
            // A load in progress frees what it needs itself
            let Ok(_no_load) = self.model_load_lock.try_lock() else {
                return;
            };
            let owned = self.owned_models.lock().await.clone();
            let mut freed = Vec::new();
            for m in idle.iter().filter(|m| owned.contains_key(&m.id)) {
                // A chat may have started on it in the meantime
                if self.busy_models().await.contains(&m.id) {
                    continue;
                }
                match self.unload_own_copy(&m.id, &models).await {
                    Ok(()) => freed.push(m.display_name.as_str()),
                    Err(err) => tracing::warn!("Could not unload idle model {}: {err}", m.id),
                }
            }
            if !freed.is_empty() {
                let message = format!(
                    "Your Mac was critically low on memory, so GLASSROOM unloaded {}. The next chat loads what it needs again.",
                    freed.join(" and ")
                );
                tracing::warn!("{message}");
                self.events.publish(AppEvent::lasting_notice(message));
                if let Ok(models) = self.list_models().await {
                    self.events.publish(AppEvent::ModelsUpdated(models));
                }
                return;
            }
        }

        // Without an idle model there is nothing useful to say; the graph shows the rest
        if let Some(m) = idle.first().filter(|_| !watch.told) {
            watch.told = true;
            let message = format!(
                "Your Mac is running low on memory. {} is idle and holds {:.0} GB.",
                m.display_name,
                m.loaded_vram_gb.max(m.size_gb)
            );
            tracing::warn!("{message}");
            self.events.publish(AppEvent::Notice {
                message,
                lasting: true,
                unload_model: Some(m.id.clone()),
            });
        }
    }

    /// Unloads what this app loaded, including a model that finishes loading in the meantime.
    /// Quitting can't wait longer than this, so a large model that is still loading stays in
    /// LM Studio unless this app also started LM Studio, which then stops with it.
    async fn unload_owned(&self) {
        let live = self.live_provider.read().await.clone();
        let mut owned: HashSet<String> = self.owned_models.lock().await.keys().cloned().collect();
        let _ = tokio::time::timeout(std::time::Duration::from_secs(3), async {
            while !owned.is_empty() {
                let still_loading = self.model_load_lock.try_lock().is_err();
                let models = live.list_models().await.unwrap_or_default();
                for id in owned.clone() {
                    if loaded(&models, &id).is_some() {
                        tracing::info!("Unloading {id} before exit");
                        let _ = self.unload_own_copy(&id, &models).await;
                        owned.remove(&id);
                    }
                }
                if !still_loading {
                    return;
                }
                tokio::time::sleep(std::time::Duration::from_millis(150)).await;
            }
        })
        .await;
        for id in owned {
            tracing::warn!("{id} was still loading at exit and may stay in LM Studio's memory");
        }
    }
}

/// What a model takes in memory, with room for its chats
fn required_gb(model: &ModelInfo, ctx: u32) -> f64 {
    ((model.size_gb + model.kv_cache_gb(ctx)) * 10.0).round() / 10.0
}

/// The smallest change of one setting that lets `model` fit in `limit_gb`: fewer chats at once, or
/// shorter ones. The end of a sentence.
fn smaller_setting(cfg: &AppConfig, model: &ModelInfo, ctx: u32, limit_gb: f64) -> Option<String> {
    /// A chat that holds less is of little use
    const LEAST_CONTEXT: u32 = 8192;
    let fewer = (1..model.parallel_jobs.max(1)).rev().find(|&jobs| {
        required_gb(&ModelInfo { parallel_jobs: jobs, ..model.clone() }, ctx) <= limit_gb
    });
    let shorter = (LEAST_CONTEXT / 1024..ctx.div_ceil(1024))
        .rev()
        .map(|k| k * 1024)
        .find(|&ctx| required_gb(model, ctx) <= limit_gb);
    let mut ways = Vec::new();
    ways.extend(fewer.map(|jobs| format!("“Chats running at once” set to {jobs}")));
    ways.extend(shorter.map(|ctx| match roles::context_length_for(cfg, &model.id) {
        Some(_) => format!("the context of its role under Models set to {}K or less", ctx / 1024),
        None => format!("“How much a chat can hold” set to {ctx}"),
    }));
    (!ways.is_empty()).then(|| format!("it would fit with {}.", ways.join(", or with ")))
}

/// Notes on a model of the shop what it would need here, with the settings as they are.
fn size_up(item: &mut shop::ShopModelItem, cfg: &AppConfig) {
    let profile = cfg.current_profile();
    let mut model = shop::as_installed(item);
    model.settle_jobs(profile.max_concurrent_streams);
    let ctx = profile.default_context_length.min(model.max_context_length).max(1024);
    item.max_context_length = model.max_context_length;
    item.needed_gb = required_gb(&model, ctx);
    item.fits_with = (item.needed_gb > profile.metal_budget_gb)
        .then(|| smaller_setting(cfg, &model, ctx, profile.metal_budget_gb))
        .flatten();
    // The size is rounded to 0.1 GB, which is a lot for a very small model
    let bytes = ((item.estimated_size_gb - 0.05).max(0.0) * 1024f64.powi(3)) as u64;
    item.installed = cfg.provider_mode == ProviderMode::Live
        && provider::layout::is_installed(&item.id, item.size_is_exact.then_some(bytes), item.gguf_file.as_deref());
}

fn loaded<'a>(models: &'a [ModelInfo], id: &str) -> Option<&'a ModelInfo> {
    models
        .iter()
        .find(|m| m.id == id && m.state == provider::ModelState::Loaded)
}

fn api_error(body: &serde_json::Value, status: reqwest::StatusCode) -> String {
    body.pointer("/error/message")
        .or_else(|| body.get("error"))
        .and_then(|v| v.as_str())
        .map(ToString::to_string)
        .unwrap_or_else(|| format!("HTTP {status}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Granite 4.2 30B with 4 bits, as published: small files, but 256 KB for every token.
    fn granite() -> ModelInfo {
        let item: shop::ShopModelItem = serde_json::from_value(serde_json::json!({
            "id": "lmstudio-community/granite-4.2-30b-MLX-4bit", "display_name": "Granite",
            "author": "lmstudio-community", "source": "lmstudio-community", "family": "other",
            "quantization": "MLX 4-bit", "format": "mlx", "estimated_size_gb": 15.3,
            "max_context_length": 131_072, "downloads": 0, "likes": 0, "url": "", "summary": "",
        }))
        .unwrap();
        let mut model = shop::as_installed(&item);
        (model.kv_bytes_per_token, model.kv_fixed_bytes) = (262_144, 0);
        (model.read_bytes_per_token, model.pile_bytes_per_token, model.one_job) = (0, 0, false);
        model.settle_jobs(3);
        model
    }

    #[test]
    fn the_mac_stays_awake_while_a_model_is_fetched() {
        let mut fetching = Fetching::default();
        fetching.set("a", true);
        fetching.set("b", false);
        assert!(fetching.awake.process().is_some());
        fetching.set("a", false);
        assert!(fetching.awake.process().is_none(), "both are paused");
        fetching.set("b", true);
        fetching.end("b");
        assert!(fetching.awake.process().is_none() && fetching.models.contains_key("a"));
    }

    #[test]
    fn a_refusal_names_the_setting_that_would_do() {
        let mut cfg = AppConfig::default();
        let model = granite();
        assert!((104.0..105.0).contains(&required_gb(&model, 65_536)));
        let change = smaller_setting(&cfg, &model, 65_536, 96.0).unwrap();
        assert_eq!(
            change,
            "it would fit with “Chats running at once” set to 2, or with “How much a chat can hold” set to 58368."
        );
        // What it names does fit, and one step more doesn't
        assert!(required_gb(&model, 58_368) <= 96.0 && required_gb(&model, 59_392) > 96.0);
        let fewer = ModelInfo { parallel_jobs: 2, ..model.clone() };
        assert!(required_gb(&fewer, 65_536) <= 96.0);

        // A role can have a context of its own, and then the setting for all others does nothing
        let role = roles::RoleModel { model: model.id.clone(), reasoning: None, context_length: Some(65_536) };
        cfg.main_model.now = Some(role);
        let change = smaller_setting(&cfg, &model, 65_536, 96.0).unwrap();
        assert!(change.contains("its role under Models set to 57K or less"), "{change}");

        // Too large whatever is set, and nothing to make smaller
        assert_eq!(smaller_setting(&cfg, &model, 65_536, 15.0), None);
        let alone = ModelInfo { parallel_jobs: 1, ..model };
        assert_eq!(smaller_setting(&cfg, &alone, 8192, 10.0), None);
    }

    #[test]
    fn the_shop_counts_the_chats_too() {
        let mut cfg = AppConfig::default();
        cfg.apply_host(128.0, true);
        let mut item: shop::ShopModelItem = serde_json::from_value(serde_json::json!({
            "id": "someone/Model-30b-MLX-4bit", "display_name": "Model", "author": "someone",
            "source": "huggingface", "family": "other", "quantization": "MLX 4-bit", "format": "mlx",
            "estimated_size_gb": 15.3, "max_context_length": 131_072, "downloads": 0, "likes": 0,
            "url": "", "summary": "",
        }))
        .unwrap();
        size_up(&mut item, &cfg);
        assert!(item.needed_gb > 20.0 && !item.installed, "{item:?}");
        let three = item.needed_gb;
        cfg.profiles.get_mut(&cfg.active_profile).unwrap().max_concurrent_streams = 1;
        size_up(&mut item, &cfg);
        assert!(item.needed_gb < three && item.fits_with.is_none());
        // Larger than its memory however short the chats are
        item.estimated_size_gb = 200.0;
        size_up(&mut item, &cfg);
        assert!(item.needed_gb > 200.0 && item.fits_with.is_none());
    }

    #[tokio::test]
    async fn one_missed_deadline_does_not_empty_the_model_list() {
        let models = MockEngineProvider::new().list_models().await.unwrap();
        let known = models.len();
        assert!(known > 0);
        let mut last = Vec::new();
        assert_eq!(remember_models(&mut last, Ok(models)).len(), known);

        // Accepts the connection and never answers
        let silent = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", silent.local_addr().unwrap());
        let ask = |ms| {
            let wait = std::time::Duration::from_millis(ms);
            reqwest::Client::new().get(&url).timeout(wait).send()
        };
        let late = ask(50).await.unwrap_err();
        assert_eq!(remember_models(&mut last, Err(late.into())).len(), known);
        drop(silent);
        let gone = ask(1000).await.unwrap_err();
        assert!(remember_models(&mut last, Err(gone.into())).is_empty());
    }
}
