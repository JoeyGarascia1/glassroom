use glass_core::config::{AppConfig, ProviderMode};
use glass_core::db::test_set::{Mark, TestCase};
use glass_core::provider::Reasoning;
use glass_core::test_set::{Imported, TestProgress};
use glass_core::db::{ChatDetail, ChatRecord};
use glass_core::diff::{
    discover_vscode_workspaces, inspect_workspace_diff, inspect_workspace_info_fast,
    open_in_vscode, LinkedWorkspaceInfo, WorkspaceDiffSummary,
};
use glass_core::events::{AppEvent, DroppedFile};
use glass_core::files::{self, AttachedFile};
use glass_core::forward::forward_events;
use glass_core::provider::ModelInfo;
use glass_core::runner::admission::WaitsFor;
use glass_core::runner::{ActiveRunSummary, StartTurnRequest, StartedTurn};
use glass_core::shop::ShopModelItem;
use glass_core::telemetry::{sample_memory_async, MemoryBreakdown, MemorySnapshot};
use glass_core::voice::{VoiceDirectorSnapshot, VoiceInteraction};
use glass_core::{BootstrapState, GlassCore};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use crate::{tray, window};
use tauri::ipc::Channel;
use tauri::ipc::InvokeBody;
use tauri::{AppHandle, Manager, State};
use tauri_plugin_global_shortcut::{GlobalShortcutExt, Shortcut};
use tauri_plugin_liquid_glass::{GlassMaterialVariant, LiquidGlassConfig, LiquidGlassExt};
use tokio::sync::watch;
use tokio_util::sync::CancellationToken;

pub struct TauriAppState {
    pub core: Arc<GlassCore>,
    pub event_forwarder_cancel: Mutex<Option<CancellationToken>>,
    pub shortcuts: Mutex<Shortcuts>,
    pub frame: window::FrameMemory,
    /// The window is the one the user types in
    pub in_front: watch::Sender<bool>,
    /// Some part of the window can be seen
    pub on_screen: watch::Sender<bool>,
    /// Files the user dropped on the window and hasn't sent yet, by ID
    pub dropped: Mutex<HashMap<String, AttachedFile>>,
}

impl TauriAppState {
    pub fn new(core: Arc<GlassCore>) -> Self {
        Self {
            core,
            event_forwarder_cancel: Mutex::default(),
            shortcuts: Mutex::default(),
            frame: window::FrameMemory::default(),
            in_front: watch::Sender::new(false),
            on_screen: watch::Sender::new(true),
            dropped: Mutex::default(),
        }
    }
}

#[derive(Default)]
pub struct Shortcuts {
    pub summon: Option<Shortcut>,
    pub errors: ShortcutErrors,
}

/// Why a system-wide shortcut isn't active. Empty when it works or is turned off.
#[derive(Clone, Default, serde::Serialize)]
pub struct ShortcutErrors {
    voice: Option<String>,
    summon: Option<String>,
}

#[tauri::command]
pub async fn get_bootstrap_state(state: State<'_, TauriAppState>) -> Result<BootstrapState, String> {
    let started = state.core.first_state().await;
    started.map_err(|e| format!("{e:#}"))
}

#[tauri::command]
pub async fn list_models(state: State<'_, TauriAppState>) -> Result<Vec<ModelInfo>, String> {
    state
        .core
        .list_models()
        .await
        .map_err(|e| format!("Failed to list models: {e}"))
}

#[tauri::command]
pub async fn load_model(
    state: State<'_, TauriAppState>,
    model_id: String,
    context_length: Option<u32>,
) -> Result<Vec<ModelInfo>, String> {
    state
        .core
        .load_model(&model_id, context_length.unwrap_or(0))
        .await
        .map_err(|e| format!("Failed to load model {model_id}: {e}"))
}

/// Loads the model the user is about to write to, if there is room. See `GlassCore::warm_model`.
#[tauri::command]
pub async fn warm_model(state: State<'_, TauriAppState>, model_id: String) -> Result<bool, String> {
    state.core.warm_model(&model_id).await.map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn unload_model(
    state: State<'_, TauriAppState>,
    model_id: String,
) -> Result<Vec<ModelInfo>, String> {
    state
        .core
        .unload_for_user(&model_id)
        .await
        .map_err(|e| format!("Failed to unload model {model_id}: {e}"))
}

#[tauri::command]
pub async fn set_provider_mode(
    state: State<'_, TauriAppState>,
    mode: ProviderMode,
) -> Result<BootstrapState, String> {
    state
        .core
        .set_provider_mode(mode)
        .await
        .map_err(|e| format!("Failed to switch provider mode: {e}"))
}

#[tauri::command]
pub async fn get_memory_snapshot(state: State<'_, TauriAppState>) -> Result<MemorySnapshot, String> {
    let cfg = state.core.config.read().await.clone();
    let models = state.core.list_models().await.unwrap_or_default();
    Ok(sample_memory_async(cfg, models, false).await)
}

#[tauri::command]
pub async fn get_memory_breakdown(
    state: State<'_, TauriAppState>,
) -> Result<MemoryBreakdown, String> {
    Ok(state.core.memory_breakdown().await)
}

#[tauri::command]
pub async fn search_model_shop(
    state: State<'_, TauriAppState>,
    source: String,
    query: Option<String>,
    newest: bool,
) -> Result<Vec<ShopModelItem>, String> {
    state
        .core
        .search_model_shop(&source, query.as_deref(), newest)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn download_shop_model(
    state: State<'_, TauriAppState>,
    item: ShopModelItem,
) -> Result<(), String> {
    state
        .core
        .download_shop_model(item)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn download_stt_model(state: State<'_, TauriAppState>) -> Result<(), String> {
    state
        .core
        .download_stt_model()
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn download_tts_model(state: State<'_, TauriAppState>) -> Result<(), String> {
    state
        .core
        .download_tts_model()
        .await
        .map_err(|e| e.to_string())
}

/// Tries again to start or reach LM Studio. The result arrives as events.
#[tauri::command]
pub async fn wake_engine(state: State<'_, TauriAppState>) -> Result<(), String> {
    state.core.startup().await;
    Ok(())
}

/// Opens a link from a chat in the default browser. Model output is untrusted, so only web and
/// mail links are allowed: no `file:` links and no app URL schemes.
#[tauri::command]
pub async fn open_external_url(url: String) -> Result<(), String> {
    if !is_web_link(url.trim()) {
        return Err("Only web and mail links can be opened".to_string());
    }
    open_with_macos(url.trim().as_ref()).await
}

fn is_web_link(url: &str) -> bool {
    let lower = url.to_lowercase();
    ["https://", "http://", "mailto:"].iter().any(|scheme| lower.starts_with(scheme))
}

/// For a page the window refused to go to. Anything but a web link is dropped.
pub fn open_in_browser(url: &str) {
    if !is_web_link(url) {
        return tracing::warn!("The window refused to open a page that isn't a web link");
    }
    let url = url.to_string();
    tauri::async_runtime::spawn(async move {
        if let Err(err) = open_with_macos(url.as_ref()).await {
            tracing::warn!("A link could not be opened: {err}");
        }
    });
}

async fn open_with_macos(target: &std::ffi::OsStr) -> Result<(), String> {
    let status = tokio::process::Command::new("/usr/bin/open")
        .arg(target)
        .status()
        .await
        .map_err(|e| e.to_string())?;
    status
        .success()
        .then_some(())
        .ok_or_else(|| "macOS could not open that".to_string())
}

/// The day of the newest backup of the chats, as YYYY-MM-DD.
#[tauri::command]
pub fn last_backup(state: State<'_, TauriAppState>) -> Option<String> {
    let (day, _) = glass_core::db::backup::newest(state.core.db.backups_dir())?;
    Some(day.to_string())
}

/// Shows one of the app's own folders in the Finder.
#[tauri::command]
pub async fn open_app_folder(state: State<'_, TauriAppState>, folder: String) -> Result<(), String> {
    let dir = match folder.as_str() {
        "logs" => AppConfig::logs_dir(),
        "backups" => state.core.db.backups_dir().to_path_buf(),
        _ => return Err(format!("Unknown folder: {folder}")),
    };
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    open_with_macos(dir.as_os_str()).await
}

#[tauri::command]
pub fn shortcut_errors(state: State<'_, TauriAppState>) -> ShortcutErrors {
    state.shortcuts.lock().unwrap_or_else(|e| e.into_inner()).errors.clone()
}

/// Whether any part of the window can be seen. Hidden, it gets its updates in larger portions.
#[tauri::command]
pub fn set_on_screen(state: State<'_, TauriAppState>, visible: bool) {
    state.on_screen.send_replace(visible);
    state.core.set_window_on_screen(visible);
}

#[tauri::command]
pub fn set_text_zoom(window: tauri::WebviewWindow, level: f64) -> Result<(), String> {
    window.set_zoom(level.clamp(0.5, 3.0)).map_err(|e| e.to_string())
}

// Not async, so it runs on the main thread like everything else that asks AppKit
#[tauri::command]
pub fn reduces_transparency() -> bool {
    window::reduces_transparency()
}

/// Reads files the user dropped on the window and tells the interface about them. Their text stays
/// here until the message is sent. `at` is the place of the drop, as a part of the window's size.
pub fn take_dropped(app: AppHandle, paths: Vec<PathBuf>, at: Option<(f64, f64)>) {
    tauri::async_runtime::spawn(async move {
        let read = tauri::async_runtime::spawn_blocking(move || files::read_dropped(&paths)).await;
        let Ok((read, problems)) = read else { return };
        let state = app.state::<TauriAppState>();
        let mut shown = Vec::new();
        {
            let mut dropped = state.dropped.lock().unwrap_or_else(|e| e.into_inner());
            for file in read {
                let id = uuid::Uuid::new_v4().to_string();
                shown.push(DroppedFile {
                    id: id.clone(),
                    path: file.path.clone(),
                    tokens: file.tokens,
                    note: None,
                });
                dropped.insert(id, file);
            }
        }
        state.core.events.publish(AppEvent::FilesDropped { files: shown, problems, at });
    });
}

/// A file chosen with the button in the message box. Its text waits here like that of a dropped one.
/// Reading a PDF can take seconds, so the window doesn't wait for it.
#[tauri::command]
pub async fn add_file(
    state: State<'_, TauriAppState>,
    request: tauri::ipc::Request<'_>,
) -> Result<DroppedFile, String> {
    let name = request
        .headers()
        .get("x-file-name")
        .and_then(|name| name.to_str().ok())
        .map(glass_core::diff::percent_decode)
        .ok_or("That file has no name.")?;
    let content = match request.body() {
        InvokeBody::Raw(bytes) => bytes.clone(),
        // How it arrives when the fast way into the app is not available
        InvokeBody::Json(list) => {
            serde_json::from_value(list.clone()).map_err(|_| format!("{name} could not be read."))?
        }
    };
    let read = tauri::async_runtime::spawn_blocking(move || files::read_chosen(&name, content));
    let file = read.await.map_err(|err| err.to_string())??;
    Ok(keep_for_message(&state, file))
}

/// Keeps a file here until its message is sent, and says what the window shows of it.
fn keep_for_message(state: &TauriAppState, file: files::AttachedFile) -> DroppedFile {
    let shown = DroppedFile {
        id: uuid::Uuid::new_v4().to_string(),
        path: file.path.clone(),
        tokens: file.tokens,
        note: file.damage(),
    };
    let mut dropped = state.dropped.lock().unwrap_or_else(|e| e.into_inner());
    dropped.insert(shown.id.clone(), file);
    shown
}

/// The uncommitted changes of a project as a file for the next message.
#[tauri::command]
pub async fn attach_changes(
    state: State<'_, TauriAppState>,
    repo_path: String,
) -> Result<DroppedFile, String> {
    let trusted = state.core.trusted_repos().await;
    let changes = inspect_workspace_diff(std::path::Path::new(&repo_path), &trusted)
        .await
        .map_err(|e| e.to_string())?;
    if changes.failed {
        return Err(format!("Git couldn't compare {}, or needed too long. Try again in a moment.", changes.repo_name));
    }
    let name = format!("Changes in {}.diff", changes.repo_name);
    let text = changes
        .as_text()
        .ok_or_else(|| format!("{} has no changes to talk about.", changes.repo_name))?;
    Ok(keep_for_message(&state, files::read_chosen(&name, text.into_bytes())?))
}

#[tauri::command]
pub fn forget_dropped(state: State<'_, TauriAppState>, ids: Vec<String>) {
    let mut dropped = state.dropped.lock().unwrap_or_else(|e| e.into_inner());
    for id in ids {
        dropped.remove(&id);
    }
}

/// Applies the settings that belong to the window and macOS rather than to the engine.
pub fn apply_shell_settings(app: &AppHandle, config: &AppConfig) {
    if let Some(window) = app.get_webview_window("main") {
        if let Err(err) = window.set_always_on_top(config.always_on_top) {
            tracing::warn!("Could not change float on top: {err}");
        }
        crate::window::apply_spaces_behavior(&window, config.always_on_top);
    }
    tray::set_visible(app, config.menu_bar_icon);

    let global = app.global_shortcut();
    let _ = global.unregister_all();
    let register = |wanted: &str| -> Result<Option<Shortcut>, String> {
        let wanted = wanted.trim();
        if wanted.is_empty() {
            return Ok(None);
        }
        let refused = |e: String| {
            tracing::warn!("Shortcut {wanted}: {e}");
            format!("{wanted} could not be registered: {e}")
        };
        let shortcut: Shortcut = wanted.parse().map_err(|e| refused(format!("{e}")))?;
        global.register(shortcut).map_err(|e| refused(e.to_string()))?;
        Ok(Some(shortcut))
    };
    let summon = register(&config.summon_shortcut);
    let voice = register(&config.voice_shortcut);
    let state = app.state::<TauriAppState>();
    *state.shortcuts.lock().unwrap_or_else(|e| e.into_inner()) = Shortcuts {
        errors: ShortcutErrors {
            voice: voice.err(),
            summon: summon.as_ref().err().cloned(),
        },
        summon: summon.ok().flatten(),
    };
}

/// Changes the named settings, see `GlassCore::change_config`.
#[tauri::command]
pub async fn update_config(
    app: AppHandle,
    state: State<'_, TauriAppState>,
    change: serde_json::Value,
) -> Result<AppConfig, String> {
    let before = state.core.config.read().await.clone();
    let saved = state
        .core
        .change_config(change)
        .await
        .map_err(|e| format!("The settings were not saved: {e}"))?;
    if saved.always_on_top != before.always_on_top
        || saved.voice_shortcut != before.voice_shortcut
        || saved.summon_shortcut != before.summon_shortcut
        || saved.menu_bar_icon != before.menu_bar_icon
    {
        apply_shell_settings(&app, &saved);
    }
    Ok(saved)
}

/// Checks a folder before the user shares it with agents. Returns its real path.
#[tauri::command]
pub async fn check_shared_folder(
    state: State<'_, TauriAppState>,
    path: String,
) -> Result<String, String> {
    state
        .core
        .check_shared_folder(path)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn send_chat_message(
    state: State<'_, TauriAppState>,
    mut req: StartTurnRequest,
    dropped: Vec<String>,
) -> Result<StartedTurn, String> {
    req.files = {
        let waiting = state.dropped.lock().unwrap_or_else(|e| e.into_inner());
        let found = dropped.iter().map(|id| waiting.get(id).cloned());
        found
            .collect::<Option<_>>()
            .ok_or("A dropped file is no longer there. Remove it and drop it again.")?
    };
    let (started, _done_rx) = state
        .core
        .start_chat_turn(req)
        .await
        .map_err(|e| format!("Failed to start chat turn: {e}"))?;
    forget_dropped(state, dropped);
    Ok(started)
}

#[tauri::command]
pub async fn cancel_run(state: State<'_, TauriAppState>, chat_id: String) -> Result<bool, String> {
    Ok(state.core.cancel_run(&chat_id).await)
}

#[tauri::command]
pub async fn list_chats(
    state: State<'_, TauriAppState>,
    offset: Option<u32>,
) -> Result<Vec<ChatRecord>, String> {
    state
        .core
        .list_chats_page(offset.unwrap_or(0))
        .await
        .map_err(|e| format!("Failed to list chats: {e}"))
}

/// How many chats each folder has; `null` stands for those without one.
#[tauri::command]
pub async fn folder_counts(
    state: State<'_, TauriAppState>,
) -> Result<Vec<(Option<String>, u32)>, String> {
    state.core.folder_counts().await.map_err(|e| format!("Failed to count chats: {e}"))
}

/// One page of a folder's chats, newest first. Without a folder: those in none of the `known`.
#[tauri::command]
pub async fn list_folder_chats(
    state: State<'_, TauriAppState>,
    folder: Option<String>,
    known: Vec<String>,
    offset: u32,
) -> Result<Vec<ChatRecord>, String> {
    state
        .core
        .list_folder_page(folder.as_deref(), &known, offset)
        .await
        .map_err(|e| format!("Failed to list chats: {e}"))
}

#[tauri::command]
pub async fn search_chats(
    state: State<'_, TauriAppState>,
    query: String,
) -> Result<Vec<ChatRecord>, String> {
    state
        .core
        .search_chats(&query)
        .await
        .map_err(|e| format!("Failed to search chats: {e}"))
}

#[tauri::command]
pub async fn get_chat_detail(
    state: State<'_, TauriAppState>,
    chat_id: String,
) -> Result<Option<ChatDetail>, String> {
    state
        .core
        .get_chat_detail(&chat_id)
        .await
        .map_err(|e| format!("Failed to load chat {chat_id}: {e}"))
}

#[tauri::command]
pub async fn delete_chat(
    state: State<'_, TauriAppState>,
    chat_id: String,
) -> Result<(), String> {
    state
        .core
        .delete_chat(&chat_id)
        .await
        .map_err(|e| format!("Failed to delete chat: {e}"))
}

#[tauri::command]
pub async fn update_chat_folder(
    state: State<'_, TauriAppState>,
    chat_id: String,
    folder_id: Option<String>,
) -> Result<(), String> {
    state
        .core
        .update_chat_folder(&chat_id, folder_id.as_deref())
        .await
        .map_err(|e| format!("Failed to move chat: {e}"))
}

#[tauri::command]
pub async fn rename_chat(
    state: State<'_, TauriAppState>,
    chat_id: String,
    title: String,
) -> Result<(), String> {
    state
        .core
        .rename_chat(&chat_id, &title)
        .await
        .map_err(|e| format!("The chat could not be renamed: {e}"))
}

#[tauri::command]
pub async fn get_active_runs(
    state: State<'_, TauriAppState>,
) -> Result<Vec<ActiveRunSummary>, String> {
    Ok(state.core.get_active_runs().await)
}

/// What the run waiting in this chat waits for
#[tauri::command]
pub async fn waits_for(
    state: State<'_, TauriAppState>,
    chat_id: String,
) -> Result<Option<WaitsFor>, String> {
    Ok(state.core.runner.waits_for(&chat_id).await)
}

#[tauri::command]
pub async fn set_ui_state(
    state: State<'_, TauriAppState>,
    key: String,
    value: serde_json::Value,
) -> Result<(), String> {
    state
        .core
        .db
        .set_ui_state(&key, &value)
        .await
        .map_err(|e| format!("Failed to save ui_state: {e}"))
}

#[tauri::command]
pub async fn voice_start_listening(
    state: State<'_, TauriAppState>,
) -> Result<VoiceDirectorSnapshot, String> {
    state
        .core
        .voice
        .start_listening(&state.core)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn voice_stop_listening(
    state: State<'_, TauriAppState>,
) -> Result<VoiceInteraction, String> {
    state
        .core
        .voice
        .stop_listening_and_handle(Arc::clone(&state.core))
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn voice_send_directive(
    state: State<'_, TauriAppState>,
    transcript: String,
) -> Result<VoiceInteraction, String> {
    state
        .core
        .voice
        .handle_directive(Arc::clone(&state.core), transcript)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn voice_set_muted(
    state: State<'_, TauriAppState>,
    muted: bool,
) -> Result<VoiceDirectorSnapshot, String> {
    Ok(state.core.voice.set_muted(&state.core, muted).await)
}

#[tauri::command]
pub async fn voice_stop_speaking(
    state: State<'_, TauriAppState>,
) -> Result<VoiceDirectorSnapshot, String> {
    Ok(state.core.voice.stop_speaking(&state.core).await)
}

#[tauri::command]
pub async fn voice_promote_qa(
    state: State<'_, TauriAppState>,
    interaction_id: String,
) -> Result<ChatRecord, String> {
    state
        .core
        .voice
        .promote_qa_to_chat(&state.core, &interaction_id)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn get_workspace_diff(
    state: State<'_, TauriAppState>,
    repo_path: String,
) -> Result<WorkspaceDiffSummary, String> {
    let trusted = state.core.trusted_repos().await;
    inspect_workspace_diff(std::path::Path::new(&repo_path), &trusted)
        .await
        .map_err(|e| e.to_string())
}

/// Lets GLASSROOM compare a folder whose git settings run programs. `settings` is what the user saw.
#[tauri::command]
pub async fn trust_workspace(
    state: State<'_, TauriAppState>,
    repo_path: String,
    settings: String,
) -> Result<(), String> {
    state
        .core
        .trust_repo(&repo_path, &settings)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn list_vscode_workspaces(
    state: State<'_, TauriAppState>,
) -> Result<Vec<LinkedWorkspaceInfo>, String> {
    let trusted = Arc::new(state.core.trusted_repos().await);
    let paths = discover_vscode_workspaces();
    let mut join_set = tokio::task::JoinSet::new();
    for (idx, p) in paths.into_iter().enumerate() {
        let trusted = Arc::clone(&trusted);
        join_set.spawn(async move {
            let pb = std::path::PathBuf::from(&p);
            (idx, inspect_workspace_info_fast(&pb, &trusted).await)
        });
    }
    let mut indexed = Vec::new();
    while let Some(res) = join_set.join_next().await {
        if let Ok(item) = res {
            indexed.push(item);
        }
    }
    indexed.sort_by_key(|(idx, _)| *idx);
    Ok(indexed.into_iter().map(|(_, info)| info).collect())
}

#[tauri::command]
pub async fn open_path_in_vscode(path: String) -> Result<(), String> {
    open_in_vscode(&path).await.map_err(|e| e.to_string())
}

/// Synchronizes native macOS `NSWindow.appearance` (`NSAppearanceNameAqua` / `NSAppearanceNameDarkAqua`)
/// so `NSGlassEffectView` / `NSVisualEffectView` always matches GLASSROOM's Light/Dark theme.
#[tauri::command]
pub fn set_window_theme(window: tauri::WebviewWindow, theme: String) -> Result<(), String> {
    let tauri_theme = match theme.as_str() {
        "dark" => Some(tauri::Theme::Dark),
        "light" => Some(tauri::Theme::Light),
        _ => None,
    };
    window
        .set_theme(tauri_theme)
        .map_err(|e| format!("Failed to sync native window theme: {e}"))
}

/// Switches native macOS Tahoe `NSGlassEffectView` material live (`clear`, `dock`, `regular`, `control_center`).
#[tauri::command]
pub fn set_glass_variant(app: AppHandle, variant: String) -> Result<(), String> {
    let Some(window) = app.get_webview_window("main") else {
        return Err("Main window not found".to_string());
    };
    if !app.liquid_glass().is_supported() {
        return Ok(());
    }
    let mat = match variant.as_str() {
        "regular" => GlassMaterialVariant::Regular,
        "dock" => GlassMaterialVariant::Dock,
        "control_center" => GlassMaterialVariant::ControlCenter,
        "identity" => GlassMaterialVariant::Identity,
        _ => GlassMaterialVariant::Clear,
    };
    app.liquid_glass()
        .set_effect(
            &window,
            LiquidGlassConfig {
                enabled: true,
                corner_radius: 18.0,
                tint_color: None,
                variant: mat,
            },
        )
        .map_err(|e| format!("Failed to update native glass variant: {e}"))
}

/// Configures native macOS 26/27 `NSGlassEffectView` clarity levers discovered in runtime introspection:
/// - `keep_vibrant_unfocused`: clears `_subduedState` so glass stays crystal clear when parked beside VS Code/Antigravity
/// - `adaptive_scrim`: toggles `_scrimState` (false = pure clear crystal, true = adaptive contrast scrim)
#[tauri::command]
pub fn set_glass_clarity_options(
    window: tauri::WebviewWindow,
    keep_vibrant_unfocused: bool,
    adaptive_scrim: bool,
) -> Result<(), String> {
    apply_native_glass_clarity(&window, keep_vibrant_unfocused, adaptive_scrim);
    Ok(())
}

#[cfg(target_os = "macos")]
pub fn apply_native_glass_clarity(
    window: &tauri::WebviewWindow,
    keep_vibrant_unfocused: bool,
    adaptive_scrim: bool,
) {
    use cocoa::base::{id, nil, NO};
    use objc::runtime::{Class, Sel, BOOL};
    use objc::{msg_send, sel, sel_impl};

    unsafe fn walk_and_apply(
        view: id,
        glass_cls: &Class,
        sel_subdued: Sel,
        sel_scrim: Sel,
        subdued_val: i64,
        scrim_val: i64,
        applied: &mut usize,
    ) {
        if view == nil {
            return;
        }
        let is_glass: BOOL = msg_send![view, isKindOfClass: glass_cls];
        if is_glass != NO {
            let has_subdued: BOOL = msg_send![view, respondsToSelector: sel_subdued];
            if has_subdued != NO {
                let _: () =
                    objc::__send_message(&*view, sel_subdued, (subdued_val,)).unwrap_or(());
            }
            let has_scrim: BOOL = msg_send![view, respondsToSelector: sel_scrim];
            if has_scrim != NO {
                let _: () = objc::__send_message(&*view, sel_scrim, (scrim_val,)).unwrap_or(());
            }
            *applied += 1;
        }
        let subviews: id = msg_send![view, subviews];
        if subviews != nil {
            let count: usize = msg_send![subviews, count];
            for i in 0..count {
                let subview: id = msg_send![subviews, objectAtIndex: i];
                walk_and_apply(
                    subview,
                    glass_cls,
                    sel_subdued,
                    sel_scrim,
                    subdued_val,
                    scrim_val,
                    applied,
                );
            }
        }
    }

    let Ok(ns_win_ptr) = window.ns_window() else {
        return;
    };
    let ns_win_addr = ns_win_ptr as usize;
    let _ = window.run_on_main_thread(move || unsafe {
        let ns_window = ns_win_addr as id;
        if ns_window == nil {
            return;
        }
        let content_view: id = msg_send![ns_window, contentView];
        let Some(glass_cls) = Class::get("NSGlassEffectView") else {
            return;
        };
        let sel_subdued = Sel::register("set_subduedState:");
        let sel_scrim = Sel::register("set_scrimState:");
        let subdued_val: i64 = if keep_vibrant_unfocused { 0 } else { 1 };
        let scrim_val: i64 = if adaptive_scrim { 1 } else { 0 };
        let mut applied = 0usize;
        walk_and_apply(
            content_view,
            glass_cls,
            sel_subdued,
            sel_scrim,
            subdued_val,
            scrim_val,
            &mut applied,
        );
        tracing::info!(
            applied_views = applied,
            keep_vibrant_unfocused,
            adaptive_scrim,
            "Applied native NSGlassEffectView clarity options"
        );
    });
}

#[cfg(not(target_os = "macos"))]
pub fn apply_native_glass_clarity(
    _window: &tauri::WebviewWindow,
    _keep_vibrant_unfocused: bool,
    _adaptive_scrim: bool,
) {
}

#[tauri::command]
pub async fn simulate_scenario(
    state: State<'_, TauriAppState>,
    scenario: String,
) -> Result<Vec<StartedTurn>, String> {
    // These scenarios use mock model IDs, so they must never reach a real engine
    if state.core.config.read().await.provider_mode != ProviderMode::Mock {
        return Err("The simulator only works in mock mode".to_string());
    }
    let mut started = Vec::new();
    match scenario.as_str() {
        "neon_delegation" => {
            let (turn, _) = state
                .core
                .start_chat_turn(StartTurnRequest {
                    chat_id: None,
                    title: Some("Audit Rust Broadcast Bus & Channel Pacing".to_string()),
                    origin: "neon".to_string(),
                    sender_label: Some("Neon 4 High".to_string()),
                    model_id: "mistral-5-nano-mlx".to_string(),
                    prompt: "Inspect `crates/glass-core/src/events.rs` and verify backpressure handling under concurrent dual streams.".to_string(),
                    context: Some("Delegated by Neon 4 High via MCP".to_string()),
                    folder_id: Some("orchestrator".to_string()),
                    tools_enabled: true,
                    ..Default::default()
                })
                .await
                .map_err(|e| e.to_string())?;
            started.push(turn);
        }
        "claude_delegation" => {
            let (turn, _) = state
                .core
                .start_chat_turn(StartTurnRequest {
                    chat_id: None,
                    title: Some("Refactor SQLite WAL Telemetry Queries".to_string()),
                    origin: "claude".to_string(),
                    sender_label: Some("Claude Opus 4.6 High".to_string()),
                    model_id: "qwen4-35b-a3b-fp8".to_string(),
                    prompt: "Optimize the model_stats_log rollup query and add regression unit tests.".to_string(),
                    context: Some("Delegated by Claude Opus 4.6 High via MCP".to_string()),
                    folder_id: Some("orchestrator".to_string()),
                    tools_enabled: true,
                    ..Default::default()
                })
                .await
                .map_err(|e| e.to_string())?;
            started.push(turn);
        }
        "dual_split" => {
            let (t1, _) = state
                .core
                .start_chat_turn(StartTurnRequest {
                    chat_id: None,
                    title: Some("Design Liquid Glass Caustic Spec".to_string()),
                    origin: "me".to_string(),
                    sender_label: Some("Me".to_string()),
                    model_id: "gemma-4-12b-mlx".to_string(),
                    prompt: "Review our CSS refraction tokens and suggest GPU-composited spring physics tuning for 120Hz ProMotion.".to_string(),
                    context: None,
                    folder_id: Some("coding".to_string()),
                    tools_enabled: true,
                    ..Default::default()
                })
                .await
                .map_err(|e| e.to_string())?;
            let (t2, _) = state
                .core
                .start_chat_turn(StartTurnRequest {
                    chat_id: None,
                    title: Some("Verify rmcp 3.16 Tool Schema".to_string()),
                    origin: "neon".to_string(),
                    sender_label: Some("Neon 4 High".to_string()),
                    model_id: "mistral-5-nano-mlx".to_string(),
                    prompt: "Validate JSON schemas for delegate_local_task and start_local_job across Antigravity and Claude clients.".to_string(),
                    context: Some("Concurrent dual-stream stress test from Neon 4 High".to_string()),
                    folder_id: Some("orchestrator".to_string()),
                    tools_enabled: true,
                    ..Default::default()
                })
                .await
                .map_err(|e| e.to_string())?;
            started.push(t1);
            started.push(t2);
        }
        "tool_error" => {
            let (turn, _) = state
                .core
                .start_chat_turn(StartTurnRequest {
                    chat_id: None,
                    title: Some("Diagnose cargo check Type Mismatch".to_string()),
                    origin: "claude".to_string(),
                    sender_label: Some("Claude Sonnet 4.6 High".to_string()),
                    model_id: "qwen3-coder-next-4bit".to_string(),
                    prompt: "Run cargo check on glass-core, capture any compiler error exit codes, and propose a safe fix.".to_string(),
                    context: Some("Simulated non-zero tool exit verification".to_string()),
                    folder_id: Some("orchestrator".to_string()),
                    tools_enabled: true,
                    simulate_error: true,
                    ..Default::default()
                })
                .await
                .map_err(|e| e.to_string())?;
            started.push(turn);
        }
        other => return Err(format!("Unknown simulation scenario: {other}")),
    }
    Ok(started)
}

/// Sends events to the window. A window that reloads subscribes again, which ends the old stream.
#[tauri::command]
pub async fn subscribe_events(
    state: State<'_, TauriAppState>,
    on_events: Channel<Vec<AppEvent>>,
) -> Result<(), String> {
    let cancel = CancellationToken::new();
    {
        let mut guard = state
            .event_forwarder_cancel
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if let Some(prev) = guard.replace(cancel.clone()) {
            prev.cancel();
        }
    }
    let events = state.core.events.subscribe();
    let (on_screen, in_front) = (state.on_screen.subscribe(), state.in_front.subscribe());
    tokio::spawn(forward_events(events, on_screen, in_front, cancel, move |batch| {
        on_events.send(batch).is_ok()
    }));
    Ok(())
}

/// Whether the user finds an answer right or wrong; `None` takes the mark back.
#[tauri::command]
pub async fn mark_answer(
    state: State<'_, TauriAppState>,
    message_id: String,
    mark: Option<Mark>,
) -> Result<(), String> {
    let db = &state.core.db;
    db.mark_answer(&message_id, mark).await.map_err(|e| e.to_string())?;
    state.core.events.publish(AppEvent::TestSetUpdated);
    Ok(())
}

#[tauri::command]
pub async fn save_test(state: State<'_, TauriAppState>, message_id: String) -> Result<(), String> {
    state.core.save_test(&message_id).await.map_err(|e| e.to_string())
}

#[derive(serde::Serialize)]
pub struct TestSet {
    running: Option<TestProgress>,
    cases: Vec<TestCase>,
}

#[tauri::command]
pub async fn get_test_set(state: State<'_, TauriAppState>) -> Result<TestSet, String> {
    let cases = state.core.db.list_tests().await.map_err(|e| e.to_string())?;
    Ok(TestSet { running: state.core.tests_running().await, cases })
}

/// The files of one job with their text, which `get_test_set` leaves out.
#[tauri::command]
pub async fn get_test_files(
    state: State<'_, TauriAppState>,
    case_id: String,
) -> Result<Vec<files::AttachedFile>, String> {
    state.core.db.test_files(&case_id).await.map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn set_expected(
    state: State<'_, TauriAppState>,
    case_id: String,
    expected: Option<String>,
) -> Result<(), String> {
    let expected = expected.as_deref().map(str::trim).filter(|e| !e.is_empty());
    state.core.db.set_expected(&case_id, expected).await.map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn delete_test(state: State<'_, TauriAppState>, case_id: String) -> Result<(), String> {
    state.core.db.delete_test(&case_id).await.map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn mark_test_run(
    state: State<'_, TauriAppState>,
    run_id: String,
    mark: Option<Mark>,
) -> Result<(), String> {
    state.core.db.mark_test_run(&run_id, mark).await.map_err(|e| e.to_string())
}

/// Says whether a job is an example for training. If not, it is for comparing models.
#[tauri::command]
pub async fn use_test_for_training(
    state: State<'_, TauriAppState>,
    case_id: String,
    yes: bool,
) -> Result<(), String> {
    state.core.db.use_test_for_training(&case_id, yes).await.map_err(|e| e.to_string())
}

/// Adds the jobs in the text of a file the user chose.
#[tauri::command]
pub async fn import_tests(state: State<'_, TauriAppState>, text: String) -> Result<Imported, String> {
    state.core.import_tests(&text).await.map_err(|e| e.to_string())
}

/// Runs all jobs for comparing models, or one test. The answers arrive as `test_set_updated` events.
#[tauri::command]
pub async fn run_tests(
    state: State<'_, TauriAppState>,
    model_id: String,
    case_id: Option<String>,
    level: Option<Reasoning>,
) -> Result<(), String> {
    state.core.run_tests(&model_id, case_id, level).await.map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn show_model_in_finder(state: State<'_, TauriAppState>, model_id: String) -> Result<(), String> {
    let folder = state.core.model_folder(&model_id).await.map_err(|e| e.to_string())?;
    let shown = tokio::process::Command::new("/usr/bin/open").arg("-R").arg(&folder).status().await;
    shown.map(|_| ()).map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn stop_tests(state: State<'_, TauriAppState>) -> Result<(), String> {
    state.core.stop_tests().await;
    Ok(())
}

/// Writes the test set to the Downloads folder, shows it in the Finder and returns its name.
#[tauri::command]
pub async fn export_tests(state: State<'_, TauriAppState>, app: AppHandle) -> Result<String, String> {
    let folder = app.path().download_dir().map_err(|e| e.to_string())?;
    let path = state.core.export_tests(&folder).await.map_err(|e| e.to_string())?;
    let _ = tokio::process::Command::new("/usr/bin/open").arg("-R").arg(&path).status().await;
    Ok(path.file_name().unwrap_or_default().to_string_lossy().to_string())
}
