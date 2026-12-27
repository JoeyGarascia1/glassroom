use crate::config::{AppConfig, ProviderMode};
use crate::provider::{ModelInfo, ModelState};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, VecDeque};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};
use sysinfo::System;

const HISTORY_LEN: usize = 36;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MemorySnapshot {
    pub used_gb: f64,
    pub budget_gb: f64,
    pub total_system_gb: f64,
    pub model_weights_gb: f64,
    pub free_for_models_gb: f64,
    pub app_memory_gb: f64,
    pub wired_memory_gb: f64,
    pub compressed_gb: f64,
    pub cached_files_gb: f64,
    pub pct: f64,
    pub host_used_gb: f64,
    pub host_total_gb: f64,
    pub swap_used_gb: f64,
    pub loaded_model_count: usize,
    pub is_mock_budget: bool,
    pub pressure_level: String, // "nominal" | "warn" | "critical"
    pub pressure_pct: f32,
    pub pressure_history: Vec<f32>,
    /// Effective GPU wired limit (`iogpu.wired_limit_mb` if custom, else 75% of RAM).
    #[serde(default)]
    pub gpu_wired_limit_gb: f64,
    /// True when the user raised/set `iogpu.wired_limit_mb` explicitly via sysctl.
    #[serde(default)]
    pub gpu_wired_limit_custom: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MemoryConsumer {
    pub name: String,
    pub memory_gb: f64,
    pub pct_of_total: f64,
    pub process_count: usize,
    pub kind: String, // "model" | "app"
    pub model_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MemoryBreakdown {
    pub snapshot: MemorySnapshot,
    pub loaded_models: Vec<MemoryConsumer>,
    pub top_apps: Vec<MemoryConsumer>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HourlyActivityPoint {
    pub hour_label: String,
    pub runs: u32,
    pub orchestrator_runs: u32,
}

fn pressure_ring() -> &'static Mutex<VecDeque<f32>> {
    static RING: OnceLock<Mutex<VecDeque<f32>>> = OnceLock::new();
    RING.get_or_init(|| Mutex::new(VecDeque::with_capacity(HISTORY_LEN + 2)))
}

struct MacVmMetrics {
    total_gb: f64,
    used_gb: f64,
    app_gb: f64,
    wired_gb: f64,
    compressed_gb: f64,
    cached_gb: f64,
    swap_used_gb: f64,
    gpu_wired_limit_gb: Option<f64>,
    pressure_pct: f32,
    pressure_level: String,
}

/// macOS decides what counts as pressure: a large model that fits fills most of the memory without
/// any. The percentage only decides when the kernel gives no level.
fn pressure_level(kernel: Option<u8>, pct: f32) -> &'static str {
    match kernel {
        Some(4) => "critical",
        Some(2) => "warn",
        Some(_) => "nominal",
        None if pct >= 82.0 => "critical",
        None if pct >= 66.0 => "warn",
        None => "nominal",
    }
}

/// How long pressure has to last before the user hears about it.
const WARN_AFTER: Duration = Duration::from_secs(30);
/// How long it has to be gone before the user would hear about it again.
const CALM_AFTER: Duration = Duration::from_secs(300);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PressureStep {
    Nothing,
    /// Tell the user, once per episode
    Warn,
    /// Free memory now
    Unload,
}

/// Follows macOS's pressure level from sample to sample and says when to act on it.
#[derive(Debug, Default)]
pub struct PressureWatch {
    high_since: Option<Instant>,
    calm_since: Option<Instant>,
    was_critical: bool,
    /// Set once the user was told about this episode
    pub told: bool,
}

impl PressureWatch {
    pub fn step(&mut self, level: &str, now: Instant) -> PressureStep {
        let critical = level == "critical";
        let twice_critical = critical && self.was_critical;
        self.was_critical = critical;
        if level == "nominal" {
            self.high_since = None;
            if now - *self.calm_since.get_or_insert(now) >= CALM_AFTER {
                self.told = false;
            }
            return PressureStep::Nothing;
        }
        self.calm_since = None;
        let high_for = now - *self.high_since.get_or_insert(now);
        if twice_critical {
            // One reading can be a spike while something loads
            PressureStep::Unload
        } else if high_for >= WARN_AFTER && !self.told {
            PressureStep::Warn
        } else {
            PressureStep::Nothing
        }
    }
}

#[cfg(target_os = "macos")]
fn sysctl_u64(name: &str) -> Option<u64> {
    let cname = std::ffi::CString::new(name).ok()?;
    let mut val: u64 = 0;
    let mut size = std::mem::size_of::<u64>();
    // SAFETY: `cname` is NUL-terminated; `val` is writable for `size` bytes.
    let rc = unsafe {
        libc::sysctlbyname(
            cname.as_ptr(),
            (&raw mut val).cast(),
            &raw mut size,
            std::ptr::null_mut(),
            0,
        )
    };
    if rc == 0 {
        if size == 4 {
            Some((val as u32) as u64)
        } else {
            Some(val)
        }
    } else {
        None
    }
}

#[cfg(target_os = "macos")]
fn sysctl_i32(name: &str) -> Option<i32> {
    let cname = std::ffi::CString::new(name).ok()?;
    let mut val: i32 = 0;
    let mut size = std::mem::size_of::<i32>();
    // SAFETY: `cname` is NUL-terminated; `val` is writable for `size` bytes.
    let rc = unsafe {
        libc::sysctlbyname(
            cname.as_ptr(),
            (&raw mut val).cast(),
            &raw mut size,
            std::ptr::null_mut(),
            0,
        )
    };
    (rc == 0).then_some(val)
}

#[cfg(target_os = "macos")]
fn sysctl_swap_used_gb() -> f64 {
    let Ok(cname) = std::ffi::CString::new("vm.swapusage") else {
        return 0.0;
    };
    let mut usage: libc::xsw_usage = unsafe { std::mem::zeroed() };
    let mut size = std::mem::size_of::<libc::xsw_usage>();
    // SAFETY: `cname` is NUL-terminated; `usage` is writable for `size` bytes.
    let rc = unsafe {
        libc::sysctlbyname(
            cname.as_ptr(),
            (&raw mut usage).cast(),
            &raw mut size,
            std::ptr::null_mut(),
            0,
        )
    };
    if rc == 0 {
        usage.xsu_used as f64 / (1024.0 * 1024.0 * 1024.0)
    } else {
        0.0
    }
}

/// Reads macOS Activity Monitor's exact Mach VM statistics directly via `host_statistics64` +
/// `sysctlbyname` (zero subprocess forks — eliminates ~1,440 fork+exec/hr).
#[cfg(target_os = "macos")]
fn read_macos_activity_monitor_metrics() -> Option<MacVmMetrics> {
    let total_bytes = sysctl_u64("hw.memsize")? as f64;
    let total_gb = total_bytes / (1024.0 * 1024.0 * 1024.0);

    let mut vm: libc::vm_statistics64 = unsafe { std::mem::zeroed() };
    let mut count = (std::mem::size_of::<libc::vm_statistics64>()
        / std::mem::size_of::<libc::integer_t>()) as libc::mach_msg_type_number_t;
    // SAFETY: `mach_host_self()` returns the host port; `vm` has exact `HOST_VM_INFO64_COUNT` size.
    let kr = unsafe {
        libc::host_statistics64(
            libc::mach_host_self(),
            libc::HOST_VM_INFO64,
            (&raw mut vm).cast::<libc::integer_t>(),
            &raw mut count,
        )
    };
    if kr != libc::KERN_SUCCESS {
        return None;
    }

    let page_size = unsafe { libc::sysconf(libc::_SC_PAGESIZE) }.max(4096) as f64;
    let pages_to_gb = |pages: u64| -> f64 { (pages as f64) * page_size / (1024.0 * 1024.0 * 1024.0) };

    let anonymous = pages_to_gb(vm.internal_page_count as u64);
    let purgeable = pages_to_gb(vm.purgeable_count as u64);
    let wired = pages_to_gb(vm.wire_count as u64);
    let compressed = pages_to_gb(vm.compressor_page_count as u64);
    let file_backed = pages_to_gb(vm.external_page_count as u64);
    let free = pages_to_gb(vm.free_count as u64);
    let speculative = pages_to_gb(vm.speculative_count as u64);

    // Activity Monitor definitions:
    // App Memory = Anonymous - Purgeable
    // Cached Files = File-backed + Purgeable
    // Memory Used ≈ Total - (Free + Speculative + File-backed) or App + Wired + Compressed
    let app_gb = (anonymous - purgeable).max(0.0);
    let cached_gb = file_backed + purgeable;
    let used_gb = (total_gb - free - speculative - file_backed)
        .max(app_gb + wired + compressed)
        .min(total_gb);

    let swap_used_gb = sysctl_swap_used_gb();

    let pressure_pct = sysctl_i32("kern.memorystatus_level")
        .map(|free_pct| (100.0 - free_pct as f32).clamp(4.0, 99.0))
        .unwrap_or(((used_gb / total_gb.max(1.0)) * 100.0) as f32);

    let kernel_level = sysctl_i32("kern.memorystatus_vm_pressure_level").and_then(|v| u8::try_from(v).ok());
    let pressure_level = pressure_level(kernel_level, pressure_pct).to_string();

    let gpu_wired_limit_gb = sysctl_u64("iogpu.wired_limit_mb")
        .filter(|&mb| mb > 0)
        .map(|mb| mb as f64 / 1024.0);

    Some(MacVmMetrics {
        total_gb,
        used_gb,
        app_gb,
        wired_gb: wired,
        compressed_gb: compressed,
        cached_gb,
        swap_used_gb,
        gpu_wired_limit_gb,
        pressure_pct,
        pressure_level,
    })
}

#[cfg(not(target_os = "macos"))]
fn read_macos_activity_monitor_metrics() -> Option<MacVmMetrics> {
    None
}

pub fn sample_memory(config: &AppConfig, models: &[ModelInfo]) -> MemorySnapshot {
    sample_memory_inner(config, models, false)
}

pub fn sample_memory_and_record(config: &AppConfig, models: &[ModelInfo]) -> MemorySnapshot {
    sample_memory_inner(config, models, true)
}

pub async fn sample_memory_async(
    config: AppConfig,
    models: Vec<ModelInfo>,
    record_history: bool,
) -> MemorySnapshot {
    tokio::task::spawn_blocking(move || sample_memory_inner(&config, &models, record_history))
        .await
        .unwrap_or_else(|_| sample_memory_inner(&AppConfig::default(), &[], false))
}

/// Memory kept back for macOS and other apps: a sixteenth of RAM, between 1.2 and 8 GB.
fn os_reserve_gb(total_ram_gb: f64) -> f64 {
    (total_ram_gb * 0.0625).clamp(1.2, 8.0)
}

/// What LM Studio takes for itself, without any model. Generous, so that its own memory is never
/// mistaken for that of a chat.
const ENGINE_OWN_GB: f64 = 1.5;

/// Context memory the loaded MLX models may still ask for. What their chats fill already is in the
/// Mac's used memory; setting it aside once more could refuse a model that fits. `engine_gb` is
/// what LM Studio holds in all, and `known_gb` the part of it that isn't MLX context.
fn unfilled_gb(may_fill_gb: f64, engine_gb: f64, known_gb: f64) -> f64 {
    let filled = (engine_gb - known_gb - ENGINE_OWN_GB).max(0.0);
    (may_fill_gb - filled).max(0.0)
}

/// What LM Studio holds in all (covers LM Studio.app, default/moved `~/.lmstudio`, `~/.cache/lm-studio`, and standalone `llmster`).
/// Caches matched PIDs for 30s to avoid scanning all ~800 macOS PIDs every 5 seconds.
#[cfg(target_os = "macos")]
fn engine_memory_gb() -> f64 {
    static PID_CACHE: OnceLock<Mutex<(Instant, Vec<libc::pid_t>)>> = OnceLock::new();
    let cache = PID_CACHE.get_or_init(|| {
        Mutex::new((Instant::now() - Duration::from_secs(60), Vec::new()))
    });

    let matches_engine = |path: &str, custom_home: Option<&str>| -> bool {
        if path.contains("/LM Studio.app/")
            || path.contains("/.lmstudio/")
            || path.contains("/.cache/lm-studio/")
        {
            return true;
        }
        if let Some(home) = custom_home {
            if !home.is_empty() && path.starts_with(home) {
                return true;
            }
        }
        let base = path.rsplit('/').next().unwrap_or("");
        base == "llmster" || base == "lms"
    };

    let read_rusage = |pids: &[libc::pid_t]| -> Option<u64> {
        let mut sum: u64 = 0;
        for &pid in pids {
            let mut usage: libc::rusage_info_v2 = unsafe { std::mem::zeroed() };
            let rc = unsafe {
                libc::proc_pid_rusage(pid, libc::RUSAGE_INFO_V2, (&raw mut usage).cast())
            };
            if rc != 0 {
                return None;
            }
            sum = sum.saturating_add(usage.ri_phys_footprint);
        }
        Some(sum)
    };

    if let Ok(guard) = cache.lock() {
        if !guard.1.is_empty() && guard.0.elapsed() < Duration::from_secs(30) {
            if let Some(bytes) = read_rusage(&guard.1) {
                return bytes as f64 / (1024.0 * 1024.0 * 1024.0);
            }
        }
    }

    let custom_home = crate::provider::layout::lm_home()
        .map(|p| p.to_string_lossy().into_owned());
    let mut matched = Vec::new();
    // SAFETY: each call gets a buffer of its own and that buffer's size
    let bytes: u64 = unsafe {
        let count = libc::proc_listallpids(std::ptr::null_mut(), 0).max(0) as usize;
        let mut pids = vec![0 as libc::pid_t; count + 64];
        let room = (pids.len() * size_of::<libc::pid_t>()) as libc::c_int;
        let count = libc::proc_listallpids(pids.as_mut_ptr().cast(), room).max(0) as usize;
        pids.truncate(count);
        let mut sum = 0u64;
        for pid in pids {
            let mut path = [0u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
            let length = libc::proc_pidpath(pid, path.as_mut_ptr().cast(), path.len() as u32);
            if length > 0
                && matches_engine(
                    &String::from_utf8_lossy(&path[..length as usize]),
                    custom_home.as_deref(),
                )
            {
                matched.push(pid);
                let mut usage: libc::rusage_info_v2 = std::mem::zeroed();
                if libc::proc_pid_rusage(pid, libc::RUSAGE_INFO_V2, (&raw mut usage).cast()) == 0 {
                    sum = sum.saturating_add(usage.ri_phys_footprint);
                }
            }
        }
        sum
    };

    if let Ok(mut guard) = cache.lock() {
        *guard = (Instant::now(), matched);
    }
    bytes as f64 / (1024.0 * 1024.0 * 1024.0)
}

#[cfg(not(target_os = "macos"))]
fn engine_memory_gb() -> f64 {
    0.0
}

/// Memory (GB) of the processes whose program `belongs`, as Activity Monitor counts it: with what
/// a model takes on the graphics side. Zero if it can't be read.
#[cfg(target_os = "macos")]
fn processes_gb(belongs: impl Fn(&str) -> bool) -> f64 {
    // SAFETY: each call gets a buffer of its own and that buffer's size
    let bytes: u64 = unsafe {
        let count = libc::proc_listallpids(std::ptr::null_mut(), 0).max(0) as usize;
        let mut pids = vec![0 as libc::pid_t; count + 64];
        let room = (pids.len() * size_of::<libc::pid_t>()) as libc::c_int;
        let count = libc::proc_listallpids(pids.as_mut_ptr().cast(), room).max(0) as usize;
        pids.truncate(count);
        pids.into_iter()
            .filter(|pid| {
                let mut path = [0u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
                let length = libc::proc_pidpath(*pid, path.as_mut_ptr().cast(), path.len() as u32);
                belongs(&String::from_utf8_lossy(&path[..length.max(0) as usize]))
            })
            .map(|pid| {
                let mut usage: libc::rusage_info_v2 = std::mem::zeroed();
                let into = (&raw mut usage).cast();
                match libc::proc_pid_rusage(pid, libc::RUSAGE_INFO_V2, into) {
                    0 => usage.ri_phys_footprint,
                    _ => 0,
                }
            })
            .sum()
    };
    bytes as f64 / (1024.0 * 1024.0 * 1024.0)
}

#[cfg(not(target_os = "macos"))]
fn processes_gb(_: impl Fn(&str) -> bool) -> f64 {
    0.0
}

fn sample_memory_inner(
    config: &AppConfig,
    models: &[ModelInfo],
    record_history: bool,
) -> MemorySnapshot {
    #[cfg_attr(not(debug_assertions), allow(unused_mut))]
    let mut mac = read_macos_activity_monitor_metrics();
    // Tests load pretend models, and whether those fit must not depend on what else is open.
    // An installed app doesn't have this
    #[cfg(debug_assertions)]
    if let (Some(m), Some(used)) = (
        &mut mac,
        std::env::var("GLASSROOM_TEST_USED_GB").ok().and_then(|gb| gb.parse().ok()),
    ) {
        m.used_gb = used;
        m.pressure_level = "nominal".to_string();
    }
    let (
        host_total_gb,
        host_used_gb,
        app_gb,
        wired_gb,
        compressed_gb,
        cached_gb,
        swap_used_gb,
        gpu_wired_limit_gb,
        host_pressure_pct,
        host_pressure_level,
    ) = if let Some(m) = mac {
        (
            m.total_gb,
            m.used_gb,
            m.app_gb,
            m.wired_gb,
            m.compressed_gb,
            m.cached_gb,
            m.swap_used_gb,
            m.gpu_wired_limit_gb,
            m.pressure_pct,
            m.pressure_level,
        )
    } else {
        let mut sys = System::new();
        sys.refresh_memory();
        let tot = (sys.total_memory() as f64) / (1024.0 * 1024.0 * 1024.0);
        let used = (sys.used_memory() as f64) / (1024.0 * 1024.0 * 1024.0);
        let swap = (sys.used_swap() as f64) / (1024.0 * 1024.0 * 1024.0);
        let p = ((used / tot.max(1.0)) * 100.0) as f32;
        (
            tot,
            used,
            used * 0.55,
            used * 0.30,
            used * 0.15,
            0.4,
            swap,
            None,
            p,
            "nominal".to_string(),
        )
    };

    let loaded_models: Vec<&ModelInfo> = models
        .iter()
        .filter(|m| matches!(m.state, ModelState::Loaded | ModelState::Loading))
        .collect();
    let loaded_model_count = loaded_models.len();

    let model_weights_gb: f64 = loaded_models
        .iter()
        .map(|m| {
            if m.state == ModelState::Loading {
                m.size_gb * (m.load_progress_pct as f64 / 100.0)
            } else {
                m.loaded_vram_gb.max(m.size_gb)
            }
        })
        .sum();

    let profile = config.current_profile();

    // Aggregate loaded KV cache across models without double-counting the global stream cap:
    // if two MLX models are loaded on a 3-stream profile, at most 3 streams run concurrently in total.
    let aggregate_loaded_kv = |subset: &[&ModelInfo]| -> f64 {
        let mut mlx: Vec<&ModelInfo> = Vec::new();
        let mut gguf_kv = 0.0;
        for m in subset {
            if m.format.eq_ignore_ascii_case("gguf") {
                gguf_kv += m.loaded_kv_gb();
            } else {
                mlx.push(*m);
            }
        }
        if mlx.len() <= 1 {
            return gguf_kv + mlx.iter().map(|m| m.loaded_kv_gb()).sum::<f64>();
        }
        // Worst-case assignment of `profile.max_concurrent_streams` slots across loaded MLX models:
        // sort by per-slot KV descending so the largest-context model gets slots first.
        mlx.sort_by(|a, b| {
            let per_a = a.kv_bytes_per_token as f64 * a.active_context_length.max(1024) as f64;
            let per_b = b.kv_bytes_per_token as f64 * b.active_context_length.max(1024) as f64;
            per_b.partial_cmp(&per_a).unwrap_or(std::cmp::Ordering::Equal)
        });
        let mut remaining_slots = profile.max_concurrent_streams.max(1) as u32;
        let mut total = gguf_kv;
        for m in mlx {
            let slots = m.parallel_jobs.max(1).min(remaining_slots.max(1));
            remaining_slots = remaining_slots.saturating_sub(slots);
            let mut copy = (*m).clone();
            copy.parallel_jobs = slots;
            total += copy.loaded_kv_gb();
        }
        total
    };

    let loaded_kv_gb = aggregate_loaded_kv(&loaded_models);
    let mlx_models: Vec<&ModelInfo> = loaded_models
        .iter()
        .copied()
        .filter(|m| !m.format.eq_ignore_ascii_case("gguf"))
        .collect();
    let mlx_kv_gb = aggregate_loaded_kv(&mlx_models);
    let pending_kv_gb = if mlx_kv_gb > 0.0 && config.provider_mode == ProviderMode::Live {
        // A model on its way in or out counts in full: its weights must not look like a chat
        let present = models.iter().filter(|m| m.state != ModelState::Unloaded);
        let weights: f64 = present.map(|m| m.loaded_vram_gb.max(m.size_gb)).sum();
        let known = weights + loaded_kv_gb - mlx_kv_gb;
        unfilled_gb(mlx_kv_gb, engine_memory_gb(), known)
    } else {
        mlx_kv_gb
    };

    let whisper_metal_gb = crate::voice::stt::cached_whisper_metal_gb();

    let (
        used_gb,
        total_system_gb,
        free_for_models_gb,
        pct,
        is_mock_budget,
        raw_pressure_pct,
        pressure_level,
        effective_wired_limit_gb,
        wired_limit_custom,
    ) = match config.provider_mode {
        ProviderMode::Mock => {
            // Scale simulated unified memory ceiling cleanly from active hardware profile
            let metal_usable_ceiling = if profile.metal_budget_gb >= 32.0 {
                profile.metal_budget_gb
            } else {
                96.0_f64
            };
            let total_ram = if profile.metal_budget_gb >= 32.0 {
                (profile.metal_budget_gb / 0.75).round()
            } else {
                128.0_f64
            };
            let os_apps_gb = 14.2_f64;
            let total_used = (os_apps_gb + model_weights_gb + loaded_kv_gb).min(total_ram);
            let free_for_models = (metal_usable_ceiling - model_weights_gb - loaded_kv_gb)
                .min(total_ram - total_used)
                .max(0.0);
            let p = ((total_used / total_ram) * 100.0).clamp(0.0, 100.0);
            let gpu_load_pct = (model_weights_gb / metal_usable_ceiling.max(1.0)) * 100.0;
            let pressure = (gpu_load_pct * 0.78 + 12.0).clamp(8.0, 96.0) as f32;
            let lvl = if pressure >= 82.0 {
                "critical"
            } else if pressure >= 64.0 {
                "warn"
            } else {
                "nominal"
            }
            .to_string();
            (
                total_used,
                total_ram,
                free_for_models,
                p,
                true,
                pressure,
                lvl,
                metal_usable_ceiling,
                false,
            )
        }
        ProviderMode::Live => {
            // Exact Activity Monitor host RAM readout bounded by profile metal_budget_gb and iogpu.wired_limit_mb.
            // If the user explicitly raised `iogpu.wired_limit_mb` (e.g. 112 GB on 128 GB M5 Max) and left the
            // profile at/above the default 72% tier, automatically unlock up to `wired_cap.min(total_ram - os_reserve)`.
            let total_ram = host_total_gb.max(1.0);
            let os_reserve = os_reserve_gb(total_ram);
            let free_phys = (total_ram - host_used_gb - os_reserve - pending_kv_gb).max(0.0);
            let wired_custom = gpu_wired_limit_gb.is_some();
            let wired_cap = gpu_wired_limit_gb.unwrap_or(total_ram * 0.75);
            let metal_cap = if wired_custom && profile.metal_budget_gb >= total_ram * 0.72 {
                wired_cap.min((total_ram - os_reserve).max(1.0))
            } else {
                profile.metal_budget_gb.min(wired_cap)
            };
            let budget_remaining =
                (metal_cap - model_weights_gb - loaded_kv_gb - whisper_metal_gb).max(0.0);
            let free_for_models = free_phys.min(budget_remaining).max(0.0);
            let p = ((host_used_gb / total_ram) * 100.0).clamp(0.0, 100.0);
            (
                host_used_gb,
                total_ram,
                free_for_models,
                p,
                false,
                host_pressure_pct,
                host_pressure_level,
                wired_cap,
                wired_custom,
            )
        }
    };

    let pressure_pct = (raw_pressure_pct.clamp(4.0, 99.0) * 10.0).round() / 10.0;

    let pressure_history = {
        let mut ring = pressure_ring().lock().unwrap_or_else(|e| e.into_inner());
        if ring.is_empty() {
            // Seed flat baseline with the real current reading (no fabricated sine wave)
            ring.push_back(pressure_pct);
        } else if record_history {
            if ring.len() >= HISTORY_LEN {
                ring.pop_front();
            }
            ring.push_back(pressure_pct);
        }
        ring.iter().copied().collect::<Vec<f32>>()
    };

    let round1 = |v: f64| (v * 10.0).round() / 10.0;

    MemorySnapshot {
        used_gb: round1(used_gb),
        budget_gb: round1(total_system_gb),
        total_system_gb: round1(total_system_gb),
        model_weights_gb: round1(model_weights_gb),
        free_for_models_gb: round1(free_for_models_gb),
        app_memory_gb: round1(app_gb),
        wired_memory_gb: round1(wired_gb),
        compressed_gb: round1(compressed_gb),
        cached_files_gb: round1(cached_gb),
        pct: pct.round(),
        host_used_gb: round1(host_used_gb),
        host_total_gb: round1(host_total_gb),
        swap_used_gb: round1(swap_used_gb),
        loaded_model_count,
        is_mock_budget,
        pressure_level,
        pressure_pct,
        pressure_history,
        gpu_wired_limit_gb: round1(effective_wired_limit_gb),
        gpu_wired_limit_custom: wired_limit_custom,
    }
}

pub async fn sample_memory_breakdown_async(
    config: AppConfig,
    models: Vec<ModelInfo>,
) -> MemoryBreakdown {
    tokio::task::spawn_blocking(move || sample_memory_breakdown(&config, &models))
        .await
        .unwrap_or_else(|_| MemoryBreakdown {
            snapshot: sample_memory(&AppConfig::default(), &[]),
            loaded_models: Vec::new(),
            top_apps: Vec::new(),
        })
}

pub fn sample_memory_breakdown(config: &AppConfig, models: &[ModelInfo]) -> MemoryBreakdown {
    let snapshot = sample_memory(config, models);

    let mut loaded_models: Vec<MemoryConsumer> = models
        .iter()
        .filter(|m| matches!(m.state, ModelState::Loaded | ModelState::Loading))
        .map(|m| {
            let gb = (m.loaded_vram_gb.max(m.size_gb) * 10.0).round() / 10.0;
            let pct = ((gb / snapshot.total_system_gb.max(1.0)) * 100.0 * 10.0).round() / 10.0;
            MemoryConsumer {
                name: m.display_name.clone(),
                memory_gb: gb,
                pct_of_total: pct,
                process_count: 1,
                kind: "model".to_string(),
                model_id: Some(m.id.clone()),
            }
        })
        .collect();
    loaded_models.sort_by(|a, b| {
        b.memory_gb
            .partial_cmp(&a.memory_gb)
            .unwrap_or(std::cmp::Ordering::Equal)
    });

    static BREAKDOWN_SYS: OnceLock<Mutex<System>> = OnceLock::new();
    let mut sys = BREAKDOWN_SYS
        .get_or_init(|| Mutex::new(System::new()))
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    sys.refresh_processes(sysinfo::ProcessesToUpdate::All, true);
    sys.refresh_memory();
    let host_total = ((sys.total_memory() as f64) / (1024.0 * 1024.0 * 1024.0)).max(1.0);

    let mut grouped: HashMap<String, (u64, usize)> = HashMap::new();
    for proc_info in sys.processes().values() {
        let mem_bytes = proc_info.memory();
        if mem_bytes < 8 * 1024 * 1024 {
            continue;
        }
        let raw_name = proc_info.name().to_string_lossy().to_string();
        let group_name = normalize_macos_app_name(&raw_name);
        let entry = grouped.entry(group_name).or_insert((0, 0));
        entry.0 += mem_bytes;
        entry.1 += 1;
    }

    let mut top_apps: Vec<MemoryConsumer> = grouped
        .into_iter()
        .map(|(name, (bytes, count))| {
            let gb = (bytes as f64) / (1024.0 * 1024.0 * 1024.0);
            let gb_round = (gb * 100.0).round() / 100.0;
            let pct = ((gb / host_total) * 100.0 * 10.0).round() / 10.0;
            MemoryConsumer {
                name,
                memory_gb: gb_round,
                pct_of_total: pct,
                process_count: count,
                kind: "app".to_string(),
                model_id: None,
            }
        })
        .collect();

    top_apps.sort_by(|a, b| {
        b.memory_gb
            .partial_cmp(&a.memory_gb)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    top_apps.truncate(8);

    MemoryBreakdown {
        snapshot,
        loaded_models,
        top_apps,
    }
}

fn normalize_macos_app_name(raw: &str) -> String {
    let lower = raw.to_lowercase();
    if lower.starts_with("google chrome") || lower.contains("chrome helper") {
        "Google Chrome".to_string()
    } else if lower.starts_with("code helper") || lower == "electron" || lower == "code" {
        "VS Code".to_string()
    } else if lower.starts_with("antigravity") {
        "Antigravity".to_string()
    } else if lower.starts_with("lm studio") || lower == "llmster" {
        "LM Studio".to_string()
    } else if lower.starts_with("safari") || lower.contains("webkit") {
        "Safari / WebKit".to_string()
    } else if lower.starts_with("slack") {
        "Slack".to_string()
    } else if lower.starts_with("discord") {
        "Discord".to_string()
    } else if lower.starts_with("glassroom") {
        "GLASSROOM".to_string()
    } else if lower.starts_with("cursor") {
        "Cursor".to_string()
    } else if lower.starts_with("claude") {
        "Claude".to_string()
    } else {
        raw.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn macos_decides_what_counts_as_pressure() {
        // A large model that fits: 80% used, no pressure
        assert_eq!(pressure_level(Some(1), 80.0), "nominal");
        assert_eq!(pressure_level(Some(2), 30.0), "warn");
        assert_eq!(pressure_level(Some(4), 30.0), "critical");
        assert_eq!(pressure_level(None, 70.0), "warn");
        assert_eq!(pressure_level(None, 90.0), "critical");
        assert_eq!(pressure_level(None, 50.0), "nominal");
    }

    #[test]
    fn context_in_use_is_counted_once() {
        // Two models of 63 GB that may fill 23 GB. Just loaded, nothing is filled yet
        assert_eq!(unfilled_gb(23.0, 64.0, 63.0), 23.0);
        // Their chats hold 15 GB, which is in the Mac's used memory already
        assert_eq!(unfilled_gb(23.0, 63.0 + ENGINE_OWN_GB + 15.0, 63.0), 8.0);
        // More than expected is no memory to give away
        assert_eq!(unfilled_gb(23.0, 100.0, 63.0), 0.0);
        // LM Studio's memory can't be read, or doesn't hold the weights: all of it is set aside
        assert_eq!(unfilled_gb(23.0, 0.0, 63.0), 23.0);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_program_s_memory_can_be_read() {
        let own = std::env::current_exe().unwrap().canonicalize().unwrap();
        let held = vec![1u8; 200 << 20];
        let gb = processes_gb(|path| Some(path) == own.to_str());
        assert!(held.iter().all(|b| *b == 1));
        assert!((0.19..4.0).contains(&gb), "{gb}");
        assert_eq!(processes_gb(|_| false), 0.0);
        let start = Instant::now();
        println!("LM Studio holds {:.2} GB, read in {:?}", engine_memory_gb(), start.elapsed());
    }

    #[test]
    fn pressure_is_acted_on_when_it_lasts() {
        use PressureStep::*;
        let start = Instant::now();
        let at = |secs: u64| start + Duration::from_secs(secs);
        let mut watch = PressureWatch::default();
        assert_eq!(watch.step("warn", at(0)), Nothing);
        assert_eq!(watch.step("nominal", at(5)), Nothing);
        assert_eq!(watch.step("warn", at(10)), Nothing);
        assert_eq!(watch.step("warn", at(35)), Nothing, "only 25 s in a row");
        assert_eq!(watch.step("warn", at(40)), Warn);
        watch.told = true;
        assert_eq!(watch.step("warn", at(80)), Nothing, "once per episode");

        assert_eq!(watch.step("critical", at(85)), Nothing, "may be a spike");
        assert_eq!(watch.step("critical", at(90)), Unload);
        assert_eq!(watch.step("critical", at(95)), Unload, "until it is over");

        // A short pause is the same episode, a long one isn't
        assert_eq!(watch.step("nominal", at(100)), Nothing);
        assert_eq!(watch.step("warn", at(110)), Nothing);
        assert_eq!(watch.step("warn", at(150)), Nothing);
        assert_eq!(watch.step("nominal", at(160)), Nothing);
        assert_eq!(watch.step("nominal", at(460)), Nothing);
        assert_eq!(watch.step("warn", at(470)), Nothing);
        assert_eq!(watch.step("warn", at(500)), Warn);
    }
}
