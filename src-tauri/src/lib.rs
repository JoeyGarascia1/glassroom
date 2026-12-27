mod commands;
mod tray;
mod window;

use commands::TauriAppState;
use glass_core::config::{AppConfig, CloseAction};
use glass_core::GlassCore;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tauri::{DragDropEvent, Manager, RunEvent, WindowEvent};
use tauri_plugin_global_shortcut::ShortcutState;
use tauri_plugin_liquid_glass::{GlassMaterialVariant, LiquidGlassConfig, LiquidGlassExt};
use tracing_appender::rolling::{RollingFileAppender, Rotation};
use tracing_subscriber::{layer::SubscriberExt, util::SubscriberInitExt};

/// Saves running chats, frees the models this app loaded and closes the database, within 6 seconds.
async fn shut_down(core: &GlassCore) {
    tracing::info!("GLASSROOM is shutting down");
    if tokio::time::timeout(Duration::from_secs(6), core.shutdown())
        .await
        .is_err()
    {
        tracing::warn!("Shutdown took longer than 6 seconds; exiting anyway");
    }
}

/// Logs to the terminal and to one file a day, kept for two weeks. Prompts and answers must never
/// be logged.
fn start_logging() {
    let file = RollingFileAppender::builder()
        .rotation(Rotation::DAILY)
        .filename_prefix("glassroom")
        .filename_suffix("log")
        .max_log_files(14)
        .build(AppConfig::logs_dir());
    let no_file = file.as_ref().err().map(ToString::to_string);
    tracing_subscriber::registry()
        .with(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "warn,glass_core=info,glassroom_lib=info".into()),
        )
        .with(tracing_subscriber::fmt::layer())
        .with(file.ok().map(|file| {
            tracing_subscriber::fmt::layer()
                .with_ansi(false)
                .with_writer(file)
        }))
        .init();
    if let Some(err) = no_file {
        tracing::warn!("No log file: {err}");
    }

    let print = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |crash| {
        tracing::error!("{crash}");
        print(crash);
    }));
}

/// Logs why the app can't start and tells the user, who would otherwise see nothing happen.
fn refuse_to_start(title: &str, reason: &str) {
    tracing::error!("{title}: {reason}");
    glass_core::lifecycle::alert(title, reason, None);
}

/// A large file with chats is checked while the window is open already. If it is damaged, the app
/// closes with the message a small one gets before the window opens.
async fn close_if_damaged(app: tauri::AppHandle, core: Arc<GlassCore>) {
    let Err(err) = core.db.is_sound().await else { return };
    tracing::error!("GLASSROOM closes: {err}");
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.hide();
    }
    core.runner.cancel_all().await;
    let show = move || {
        glass_core::lifecycle::alert("GLASSROOM can't go on", &err.to_string(), err.newest_backup.as_deref());
    };
    let _ = tauri::async_runtime::spawn_blocking(show).await;
    app.exit(1);
}

/// The window shows GLASSROOM and nothing else. macOS offers "Open Link" in its own right-click
/// menu, past every click handler of the page: the web page would take the window over, and all
/// unsent text with it.
fn stay_in_the_app<R: tauri::Runtime>() -> tauri::plugin::TauriPlugin<R> {
    tauri::plugin::Builder::new("stay-in-the-app")
        .on_navigation(|_, url| {
            let own = is_own_page(url.scheme(), url.host_str(), tauri::is_dev());
            if !own {
                commands::open_in_browser(url.as_str());
            }
            own
        })
        .build()
}

fn is_own_page(scheme: &str, host: Option<&str>, dev: bool) -> bool {
    scheme == "tauri" || (dev && scheme == "http" && host == Some("localhost"))
}

/// Passes tool calls from the app that started this program on to the open GLASSROOM.
pub fn connect_stdio() -> ! {
    let done = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(Into::into)
        .and_then(|rt| rt.block_on(glass_core::mcp::connector::run()));
    if let Err(err) = &done {
        // The calling app keeps this in its own log
        eprintln!("GLASSROOM connector: {err:#}");
    }
    // Reading standard input can't be interrupted, so don't wait for it
    std::process::exit(done.is_err().into())
}

pub fn run() {
    start_logging();
    tracing::info!("GLASSROOM {} is starting", env!("CARGO_PKG_VERSION"));

    // The dev and release builds share one database and one MCP port, so only one may run.
    // If another copy is already running (e.g. hidden in the menu bar), focus it in <50ms instead
    // of stalling 6 seconds and showing an error alert.
    let _instance_lock = match glass_core::lifecycle::try_acquire_instance_lock_now() {
        Ok(Some(lock)) => lock,
        Ok(None) => {
            if glass_core::lifecycle::try_focus_running_instance() {
                tracing::info!("Focused already-running GLASSROOM instance; exiting duplicate launch");
                return;
            }
            match glass_core::lifecycle::acquire_instance_lock() {
                Ok(lock) => lock,
                Err(err) => {
                    return refuse_to_start("GLASSROOM is already running", &err.to_string());
                }
            }
        }
        Err(err) => {
            return refuse_to_start("GLASSROOM is already running", &err.to_string());
        }
    };

    let core = match tauri::async_runtime::block_on(GlassCore::new()) {
        Ok(core) => core,
        Err(err) => {
            let reason = format!("{err:#}");
            tracing::error!("GLASSROOM can't start: {reason}");
            let backup = err
                .downcast_ref::<glass_core::db::backup::ChatsUnreadable>()
                .and_then(|e| e.newest_backup.as_deref());
            return glass_core::lifecycle::alert("GLASSROOM can't start", &reason, backup);
        }
    };
    let core_for_startup = Arc::clone(&core);
    let core_for_close = Arc::clone(&core);
    let core_for_exit = Arc::clone(&core);
    let core_for_shortcut = Arc::clone(&core);
    let shutting_down = Arc::new(AtomicBool::new(false));

    let built = tauri::Builder::default()
        .plugin(stay_in_the_app())
        .plugin(tauri_plugin_liquid_glass::init())
        .plugin(
            tauri_plugin_global_shortcut::Builder::new()
                .with_handler(move |app, shortcut, event| {
                    if event.state() == ShortcutState::Pressed {
                        let state = app.state::<TauriAppState>();
                        let summon = state.shortcuts.lock().unwrap_or_else(|e| e.into_inner()).summon;
                        if summon.as_ref() == Some(shortcut) {
                            return window::summon(app);
                        }
                        let core = Arc::clone(&core_for_shortcut);
                        tauri::async_runtime::spawn(async move {
                            core.voice.toggle_listening(Arc::clone(&core)).await;
                        });
                    }
                })
                .build(),
        )
        .manage(TauriAppState::new(core))
        .setup(move |app| {
            if let Some(window) = app.get_webview_window("main") {
                if app.liquid_glass().is_supported() {
                    let _ = app.liquid_glass().set_effect(
                        &window,
                        LiquidGlassConfig {
                            enabled: true,
                            corner_radius: 18.0,
                            tint_color: None,
                            variant: GlassMaterialVariant::Clear,
                        },
                    );
                    // Keep clear glass vibrant even when parked unfocused next to VS Code / Antigravity
                    commands::apply_native_glass_clarity(&window, true, false);
                }
            }

            let config = tauri::async_runtime::block_on(async {
                core_for_startup.config.read().await.clone()
            });
            if let Err(err) = tray::create(app.handle()) {
                tracing::warn!("No menu bar icon: {err}");
            }
            commands::apply_shell_settings(app.handle(), &config);
            tray::follow(app.handle().clone(), Arc::clone(&core_for_startup));

            let focus_handle = app.handle().clone();
            let mut focus_rx = core_for_startup.subscribe_focus();
            tauri::async_runtime::spawn(async move {
                while focus_rx.recv().await.is_ok() {
                    window::show(&focus_handle);
                }
            });

            let start_hidden = std::env::args().any(|a| a == "--background");
            if !start_hidden {
                if let Some(window) = app.get_webview_window("main") {
                    window::open(&window);
                }
            }

            let core_boot = Arc::clone(&core_for_startup);
            tauri::async_runtime::spawn(async move {
                core_boot.startup().await;
            });
            let core_check = Arc::clone(&core_for_startup);
            tauri::async_runtime::spawn(close_if_damaged(app.handle().clone(), core_check));

            Ok(())
        })
        .on_window_event(move |window, event| match event {
            WindowEvent::Moved(_) | WindowEvent::Resized(_) => window::moved(window),
            WindowEvent::Focused(in_front) => {
                let state = window.state::<TauriAppState>();
                state.in_front.send_replace(*in_front);
                state.core.set_window_in_front(*in_front);
                if !in_front {
                    window::save_frame(window.app_handle());
                }
            }
            WindowEvent::DragDrop(DragDropEvent::Drop { paths, position }) if !paths.is_empty() => {
                // On macOS the position comes in points, whatever its type says
                let at = window.inner_size().ok().zip(window.scale_factor().ok()).map(|(size, scale)| {
                    let size = size.to_logical::<f64>(scale);
                    (position.x / size.width, position.y / size.height)
                });
                commands::take_dropped(window.app_handle().clone(), paths.clone(), at);
            }
            WindowEvent::CloseRequested { api, .. } => {
                let close_action = tauri::async_runtime::block_on(async {
                    core_for_close.config.read().await.close_action
                });
                if close_action == CloseAction::Hide {
                    api.prevent_close();
                    let _ = window.hide();
                }
            }
            _ => {}
        })
        .invoke_handler(tauri::generate_handler![
            commands::get_bootstrap_state,
            commands::list_models,
            commands::load_model,
            commands::warm_model,
            commands::unload_model,
            commands::set_provider_mode,
            commands::get_memory_snapshot,
            commands::get_memory_breakdown,
            commands::search_model_shop,
            commands::download_shop_model,
            commands::download_stt_model,
            commands::download_tts_model,
            commands::wake_engine,
            commands::open_external_url,
            commands::last_backup,
            commands::open_app_folder,
            commands::shortcut_errors,
            commands::set_on_screen,
            commands::set_text_zoom,
            commands::reduces_transparency,
            commands::add_file,
            commands::forget_dropped,
            commands::attach_changes,
            commands::update_config,
            commands::send_chat_message,
            commands::check_shared_folder,
            commands::cancel_run,
            commands::list_chats,
            commands::search_chats,
            commands::folder_counts,
            commands::list_folder_chats,
            commands::get_chat_detail,
            commands::delete_chat,
            commands::update_chat_folder,
            commands::rename_chat,
            commands::get_active_runs,
            commands::set_ui_state,
            commands::voice_start_listening,
            commands::voice_stop_listening,
            commands::voice_send_directive,
            commands::voice_set_muted,
            commands::voice_stop_speaking,
            commands::voice_promote_qa,
            commands::get_workspace_diff,
            commands::trust_workspace,
            commands::list_vscode_workspaces,
            commands::open_path_in_vscode,
            commands::set_window_theme,
            commands::set_glass_variant,
            commands::set_glass_clarity_options,
            commands::simulate_scenario,
            commands::subscribe_events,
            commands::mark_answer,
            commands::save_test,
            commands::get_test_set,
            commands::set_expected,
            commands::delete_test,
            commands::mark_test_run,
            commands::run_tests,
            commands::stop_tests,
            commands::export_tests,
            commands::import_tests,
            commands::use_test_for_training,
        ])
        .build(tauri::generate_context!());
    let app = match built {
        Ok(app) => app,
        Err(err) => return refuse_to_start("GLASSROOM can't start", &err.to_string()),
    };

    app.run(move |app_handle, event| {
        match event {
            #[cfg(target_os = "macos")]
            RunEvent::Reopen {
                has_visible_windows,
                ..
            } => {
                if !has_visible_windows {
                    window::show(app_handle);
                }
            }
            RunEvent::ExitRequested { api, .. } => {
                if !shutting_down.swap(true, Ordering::SeqCst) {
                    api.prevent_exit();
                    let handle = app_handle.clone();
                    let core_exit = Arc::clone(&core_for_exit);
                    tauri::async_runtime::spawn(async move {
                        shut_down(&core_exit).await;
                        handle.exit(0);
                    });
                }
            }
            // Cmd-Q, the Dock's Quit and a macOS logout skip ExitRequested and only end up here
            RunEvent::Exit => {
                window::save_frame(app_handle);
                if !shutting_down.swap(true, Ordering::SeqCst) {
                    tauri::async_runtime::block_on(shut_down(&core_for_exit));
                }
            }
            _ => {}
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_window_shows_nothing_but_the_app() {
        assert!(is_own_page("tauri", Some("localhost"), false));
        assert!(is_own_page("http", Some("localhost"), true));
        for (scheme, host) in [
            ("https", Some("example.com")),
            ("http", Some("localhost")),
            ("mailto", None),
            ("file", None),
            ("data", None),
        ] {
            assert!(!is_own_page(scheme, host, false), "{scheme}");
        }
    }
}
