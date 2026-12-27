use crate::roles::ModelRole;
use crate::lifecycle::LifecycleManager;
use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;
use sysinfo::System;

/// Control+Option+Space: plain Control+Space is macOS's own input-source shortcut.
pub const DEFAULT_VOICE_SHORTCUT: &str = "Control+Alt+Space";
/// Brings the window to the front, or hides it when it already is.
pub const DEFAULT_SUMMON_SHORTCUT: &str = "Control+Alt+G";

/// Raise this when a saved setting has to change once, and add the step to `upgrade`.
const SETTINGS_VERSION: u32 = 2;

/// The profile for the 128 GB Mac
const BIG_MAC: &str = "prod_m5max_128gb";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum ProviderMode {
    #[default]
    Mock,
    Live,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum CloseAction {
    #[default]
    Hide,
    Quit,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct HardwareProfile {
    pub max_concurrent_models: usize,
    pub max_concurrent_streams: usize,
    pub default_context_length: u32,
    pub metal_budget_gb: f64,
    pub voice_stt_model: String,
    pub auto_unload_on_switch: bool,
}

impl Default for HardwareProfile {
    fn default() -> Self {
        Self {
            max_concurrent_models: 1,
            max_concurrent_streams: 2,
            default_context_length: 8192,
            metal_budget_gb: 5.5,
            voice_stt_model: "ggml-base.en-q5_1.bin".to_string(),
            auto_unload_on_switch: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AppConfig {
    /// Files from before this field existed count as version 0
    #[serde(default)]
    pub settings_version: u32,
    pub provider_mode: ProviderMode,
    pub close_action: CloseAction,
    pub auto_split_on_concurrent: bool,
    /// Speak when agents' jobs end
    pub voice_announce_orchestrator: bool,
    pub active_profile: String,
    pub lm_studio_base_url: String,
    pub mcp_port: u16,
    pub profiles: HashMap<String, HardwareProfile>,
    /// What delegated tasks run on unless they name a model. Empty means "whatever is loaded"
    pub main_model: ModelRole,
    /// What they run on when they ask for `bulk`
    pub bulk_model: ModelRole,
    /// The main model's name for versions before the roles, so that going back to one keeps it.
    /// Only `save_to` writes it, and only loading reads it
    pub default_delegate_model: Option<String>,
    /// Folders whose files agents may hand to a local model by path. Empty until the user adds one.
    pub agent_folders: Vec<String>,
    /// Keep the window above other apps (three-window layout).
    pub always_on_top: bool,
    /// System-wide push-to-talk shortcut. Empty turns it off.
    pub voice_shortcut: String,
    /// System-wide shortcut that shows or hides the window. Empty turns it off.
    pub summon_shortcut: String,
    pub menu_bar_icon: bool,
    /// Go live as soon as LM Studio is installed. Set when a first launch finds no LM Studio, and
    /// cleared once the user picks a mode, so a deliberate choice of mock mode is never undone.
    pub auto_live: bool,
    /// RAM of the Mac this file was last used on. A change means the file moved to a new Mac.
    pub detected_host_gb: Option<f64>,
}

impl Default for AppConfig {
    fn default() -> Self {
        let mut profiles = HashMap::new();
        profiles.insert(
            "dev_m1_8gb".to_string(),
            HardwareProfile {
                max_concurrent_models: 1,
                max_concurrent_streams: 2,
                default_context_length: 8192,
                metal_budget_gb: 5.5,
                voice_stt_model: "ggml-base.en-q5_1.bin".to_string(),
                auto_unload_on_switch: true,
            },
        );
        profiles.insert(
            BIG_MAC.to_string(),
            HardwareProfile {
                max_concurrent_models: 2,
                max_concurrent_streams: 3,
                default_context_length: 65536,
                metal_budget_gb: 96.0,
                voice_stt_model: "ggml-large-v3-turbo-q8_0.bin".to_string(),
                auto_unload_on_switch: false,
            },
        );

        Self {
            settings_version: SETTINGS_VERSION,
            provider_mode: ProviderMode::Mock,
            close_action: CloseAction::Hide,
            auto_split_on_concurrent: true,
            voice_announce_orchestrator: false,
            active_profile: "dev_m1_8gb".to_string(),
            lm_studio_base_url: "http://127.0.0.1:1234".to_string(),
            mcp_port: 8420,
            profiles,
            main_model: ModelRole::default(),
            bulk_model: ModelRole::default(),
            default_delegate_model: None,
            agent_folders: Vec::new(),
            always_on_top: false,
            voice_shortcut: DEFAULT_VOICE_SHORTCUT.to_string(),
            summon_shortcut: DEFAULT_SUMMON_SHORTCUT.to_string(),
            menu_bar_icon: true,
            auto_live: false,
            detected_host_gb: None,
        }
    }
}

impl AppConfig {
    /// Builds a hardware-aware default config for a fresh install:
    /// - Detects actual host unified memory and picks (or builds) a matching profile
    /// - Defaults to `Live` mode when LM Studio's `lms` CLI is installed
    pub fn detect_for_host() -> Self {
        let mut cfg = Self::default();
        cfg.apply_host(
            host_memory_gb(),
            LifecycleManager::resolve_lms_binary().is_some(),
        );
        cfg
    }

    /// Picks the profile and engine mode that suit a Mac with `host_gb` of memory.
    pub fn apply_host(&mut self, host_gb: f64, lm_studio_installed: bool) {
        self.active_profile = if host_gb >= 96.0 {
            BIG_MAC.to_string()
        } else if host_gb >= 24.0 {
            self.profiles.insert(
                "auto_host".to_string(),
                HardwareProfile {
                    max_concurrent_models: if host_gb >= 64.0 { 2 } else { 1 },
                    max_concurrent_streams: if host_gb >= 48.0 { 4 } else { 2 },
                    default_context_length: if host_gb >= 48.0 { 32768 } else { 16384 },
                    metal_budget_gb: ((host_gb * 0.72) * 10.0).round() / 10.0,
                    voice_stt_model: "ggml-base.en-q5_1.bin".to_string(),
                    auto_unload_on_switch: host_gb < 64.0,
                },
            );
            "auto_host".to_string()
        } else {
            "dev_m1_8gb".to_string()
        };
        // A migrated or hand-edited file may lack the profile we just selected
        let defaults = Self::default();
        if let Some(profile) = defaults.profiles.get(&self.active_profile) {
            self.profiles
                .entry(self.active_profile.clone())
                .or_insert_with(|| profile.clone());
        }
        // Scale BIG_MAC metal budget dynamically on 192 GB / 256 GB Macs instead of clamping to 96 GB.
        if self.active_profile == BIG_MAC && host_gb > 136.0 {
            if let Some(p) = self.profiles.get_mut(BIG_MAC) {
                p.metal_budget_gb = (host_gb * 0.75).round();
            }
        }
        if lm_studio_installed {
            self.provider_mode = ProviderMode::Live;
        }
        self.auto_live = !lm_studio_installed;
        self.detected_host_gb = Some(host_gb);
    }

    /// Re-detects hardware when a saved config lands on a different Mac (e.g. Migration Assistant).
    /// On the same Mac the user's choices are left alone. Returns true when the file needs saving.
    pub fn adopt_host(&mut self, host_gb: f64, lm_studio_installed: bool) -> bool {
        match self.detected_host_gb {
            Some(prev) if (prev - host_gb).abs() < 1.0 => {
                let go_live = self.auto_live && lm_studio_installed;
                if go_live {
                    self.provider_mode = ProviderMode::Live;
                    self.auto_live = false;
                }
                go_live
            }
            Some(_) => {
                self.apply_host(host_gb, lm_studio_installed);
                true
            }
            None => {
                // Migrated pre-detection config (e.g. 8 GB M1 -> 128 GB M5 Max via Migration Assistant):
                // upgrade off `dev_m1_8gb` automatically so the new Mac isn't stuck on a 5.5 GB cap.
                if self.active_profile == "dev_m1_8gb" && host_gb >= 24.0 {
                    self.apply_host(host_gb, lm_studio_installed);
                } else {
                    self.detected_host_gb = Some(host_gb);
                }
                true
            }
        }
    }

    /// An older version that saved this file last knows nothing of the roles, only this name.
    fn take_older_main_model(&mut self) {
        let id = self.default_delegate_model.take().filter(|id| !id.trim().is_empty());
        if let (Some(id), None) = (id, &self.main_model.now) {
            self.main_model.now = ModelRole::of(id).now;
        }
    }

    /// Changes older files once. Returns true when something changed.
    fn upgrade(&mut self) -> bool {
        if self.settings_version >= SETTINGS_VERSION {
            return false;
        }
        // Speaking was on for everyone, not something the user had asked for
        if self.settings_version < 1 {
            self.voice_announce_orchestrator = false;
        }
        // Three until it is measured how much Qwen4 needs with four, see ADR-036
        if let Some(p) = self.profiles.get_mut(BIG_MAC).filter(|p| p.max_concurrent_streams == 4) {
            p.max_concurrent_streams = 3;
        }
        self.settings_version = SETTINGS_VERSION;
        true
    }

    /// Clamps values a hand edit or the Settings form could make unusable.
    pub fn sanitize(&mut self) {
        for p in self.profiles.values_mut() {
            p.max_concurrent_models = p.max_concurrent_models.clamp(1, 8);
            p.max_concurrent_streams = p.max_concurrent_streams.clamp(1, 16);
            p.default_context_length = p.default_context_length.clamp(1024, 1_048_576);
            p.metal_budget_gb = if p.metal_budget_gb.is_finite() {
                p.metal_budget_gb.clamp(1.0, 1024.0)
            } else {
                5.5
            };
        }
        // The folders themselves are checked whenever a file is read
        let mut seen = std::collections::HashSet::new();
        self.agent_folders
            .retain(|f| f.starts_with('/') && seen.insert(f.clone()));
        self.main_model.sanitize();
        self.bulk_model.sanitize();
    }

    pub fn app_support_dir() -> PathBuf {
        let base = dirs::data_dir().unwrap_or_else(|| PathBuf::from("."));
        base.join("glassroom")
    }

    pub fn config_path() -> PathBuf {
        Self::app_support_dir().join("config.json")
    }

    pub fn db_path() -> PathBuf {
        Self::app_support_dir().join("glassroom.db")
    }

    /// One file a day; see `start_logging` in the app.
    pub fn logs_dir() -> PathBuf {
        dirs::home_dir()
            .unwrap_or_else(std::env::temp_dir)
            .join("Library/Logs/GLASSROOM")
    }

    /// The MCP port in the saved settings. Only reads: the connector runs beside the app and must
    /// never write the app's files.
    pub fn saved_mcp_port() -> u16 {
        let saved = || -> Option<u16> {
            let raw = std::fs::read(Self::config_path()).ok()?;
            let settings: serde_json::Value = serde_json::from_slice(&raw).ok()?;
            settings["mcp_port"].as_u64()?.try_into().ok()
        };
        saved().unwrap_or_else(|| Self::default().mcp_port)
    }

    pub fn load_or_create() -> Result<Self> {
        Self::load_or_create_at(&Self::config_path())
    }

    pub fn load_or_create_at(path: &std::path::Path) -> Result<Self> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        if path.exists() {
            // Invalid UTF-8 must not stop the app from opening
            let raw = String::from_utf8_lossy(&std::fs::read(path)?).into_owned();
            match serde_json::from_str::<AppConfig>(&raw) {
                Ok(mut cfg) => {
                    cfg.sanitize();
                    cfg.take_older_main_model();
                    let upgraded = cfg.upgrade();
                    let adopted = cfg.adopt_host(
                        host_memory_gb(),
                        LifecycleManager::resolve_lms_binary().is_some(),
                    );
                    if upgraded || adopted {
                        cfg.save_to(path)?;
                    }
                    return Ok(cfg);
                }
                Err(err) => {
                    let backup = path.with_extension(format!(
                        "json.corrupt.{}",
                        chrono::Utc::now().timestamp()
                    ));
                    if let Err(copy_err) = std::fs::copy(path, &backup) {
                        tracing::warn!("Could not back up corrupt config.json: {copy_err}");
                    } else {
                        tracing::warn!(
                            "Invalid config.json ({err}); backed up to {} and keeping every readable setting",
                            backup.display()
                        );
                    }
                    let cfg = Self::salvage(&raw);
                    cfg.save_to(path)?;
                    return Ok(cfg);
                }
            }
        }
        let cfg = Self::detect_for_host();
        cfg.save_to(path)?;
        Ok(cfg)
    }

    /// Keeps every setting that still parses and uses host-detected defaults for the rest.
    fn salvage(raw: &str) -> Self {
        let detected = Self::detect_for_host();
        let (Ok(saved @ serde_json::Value::Object(_)), Ok(mut merged)) =
            (serde_json::from_str(raw), serde_json::to_value(&detected))
        else {
            return detected;
        };
        merged["settings_version"] = 0.into();
        merge_valid(&mut merged, &mut Vec::new(), saved);
        let mut cfg: AppConfig = serde_json::from_value(merged).unwrap_or(detected);
        cfg.upgrade();
        cfg.sanitize();
        cfg.take_older_main_model();
        cfg
    }

    pub fn save_to(&self, path: &std::path::Path) -> Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let main = self.main_model.now.as_ref().map(|role| role.model.clone());
        let raw = serde_json::to_string_pretty(&Self { default_delegate_model: main, ..self.clone() })?;
        let tmp = path.with_extension(format!("json.tmp.{}", std::process::id()));
        std::fs::write(&tmp, raw)?;
        std::fs::rename(&tmp, path)?;
        Ok(())
    }

    pub fn current_profile(&self) -> HardwareProfile {
        self.profiles
            .get(&self.active_profile)
            .cloned()
            .unwrap_or_default()
    }
}

/// Copies `saved` into `root` at `path`. Where a value doesn't parse, its fields are tried one by
/// one, so a bad number costs only itself and not every custom profile.
fn merge_valid(root: &mut serde_json::Value, path: &mut Vec<String>, saved: serde_json::Value) {
    use serde_json::Value;
    fn slot<'a>(root: &'a mut Value, path: &[String]) -> &'a mut Value {
        path.iter().fold(root, |v, key| &mut v[key.as_str()])
    }
    let parses = |root: &Value| serde_json::from_value::<AppConfig>(root.clone()).is_ok();

    let previous = std::mem::replace(slot(root, path), saved.clone());
    if parses(root) {
        return;
    }
    let Value::Object(fields) = saved else {
        restore(root, path, previous);
        return;
    };
    *slot(root, path) = if previous.is_object() {
        previous.clone()
    } else {
        serde_json::json!({})
    };
    if !parses(root) {
        restore(root, path, previous);
        return;
    }
    for (key, value) in fields {
        path.push(key);
        merge_valid(root, path, value);
        path.pop();
    }

    /// Puts the old value back, or removes the key if it wasn't there.
    fn restore(root: &mut Value, path: &[String], previous: Value) {
        let Some((key, parent)) = path.split_last() else {
            *root = previous;
            return;
        };
        let parent = slot(root, parent);
        if previous.is_null() {
            if let Some(map) = parent.as_object_mut() {
                map.remove(key);
            }
        } else {
            parent[key.as_str()] = previous;
        }
    }
}

/// Installed unified memory in whole GB.
pub fn host_memory_gb() -> f64 {
    let mut sys = System::new();
    sys.refresh_memory();
    ((sys.total_memory() as f64) / (1024.0 * 1024.0 * 1024.0)).round()
}
