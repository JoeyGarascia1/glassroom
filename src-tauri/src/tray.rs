//! The menu bar icon: how many jobs run, and a dot when something needs the user.
use crate::commands::TauriAppState;
use crate::window;
use glass_core::GlassCore;
use glass_core::menu_bar::{MenuBar, MenuBarView};
use serde_json::json;
use std::sync::Arc;
use std::time::Duration;
use tauri::image::Image;
use tauri::menu::{Menu, MenuBuilder, MenuItem, MenuItemBuilder};
use tauri::tray::TrayIconBuilder;
use tauri::{AppHandle, Manager, Wry};
use tokio::sync::broadcast::error::RecvError;

const ID: &str = "main";
const ICON: Image<'_> = tauri::include_image!("./icons/menubar.png");
const ICON_ALERT: Image<'_> = tauri::include_image!("./icons/menubar-alert.png");
/// Several things change when a job starts or ends. One new menu is enough for all of them.
const SETTLE: Duration = Duration::from_millis(150);
const CHAT: &str = "chat:";
const UNLOAD: &str = "unload:";

fn menu(app: &AppHandle, view: &MenuBarView) -> tauri::Result<Menu<Wry>> {
    let line = |text: &str| -> tauri::Result<MenuItem<Wry>> {
        MenuItemBuilder::new(plain(text)).enabled(false).build(app)
    };
    let mut menu = MenuBuilder::new(app);
    for text in &view.news {
        menu = menu.item(&line(text)?);
    }
    for (chat_id, text) in &view.ended {
        menu = menu.text(format!("{CHAT}{chat_id}"), plain(text));
    }
    if !view.news.is_empty() || !view.ended.is_empty() {
        menu = menu.separator();
    }
    for (chat_id, text) in &view.runs {
        menu = menu.text(format!("{CHAT}{chat_id}"), plain(text));
    }
    if view.runs.is_empty() {
        menu = menu.item(&line("Nothing is running")?);
    } else {
        menu = menu.text("stop", "Stop All");
    }
    if view.memory_summary.is_some() || !view.unloadable_models.is_empty() {
        menu = menu.separator();
        if let Some(summary) = &view.memory_summary {
            menu = menu.item(&line(summary)?);
        }
        for (model_id, label) in &view.unloadable_models {
            menu = menu.text(format!("{UNLOAD}{model_id}"), plain(label));
        }
    }
    menu.separator()
        .text("float", "Toggle Float on Top")
        .text("open", "Open GLASSROOM")
        .text("quit", "Quit GLASSROOM")
        .build()
}

/// In a menu title, "&" marks a keyboard letter and would disappear.
fn plain(text: &str) -> String {
    text.replace('&', "&&")
}

fn chosen(app: &AppHandle, id: &str) {
    match id {
        "open" => window::show(app),
        "float" => {
            let app_handle = app.clone();
            let core = Arc::clone(&app.state::<TauriAppState>().core);
            tauri::async_runtime::spawn(async move {
                let on_top = !core.config.read().await.always_on_top;
                match core.change_config(json!({ "always_on_top": on_top })).await {
                    Ok(saved) => crate::commands::apply_shell_settings(&app_handle, &saved),
                    Err(err) => tracing::warn!("Float on Top was not changed: {err}"),
                }
            });
        }
        // Through the same door as Cmd-Q, so running chats are saved first
        "quit" => app.exit(0),
        "stop" => {
            let core = Arc::clone(&app.state::<TauriAppState>().core);
            tauri::async_runtime::spawn(async move {
                // Agents' waiting jobs go too, or the next one would start at once
                for run in core.get_active_runs().await {
                    core.cancel_run(&run.job_id).await;
                }
            });
        }
        _ => {
            if let Some(model_id) = id.strip_prefix(UNLOAD) {
                let model_id = model_id.to_string();
                let app_handle = app.clone();
                let core = Arc::clone(&app.state::<TauriAppState>().core);
                tauri::async_runtime::spawn(async move {
                    match core.unload_for_user(&model_id).await {
                        Ok(_) => {
                            if let Some(main) = app_handle.get_webview_window("main") {
                                window::tell(&main, "model-unloaded", &model_id);
                            }
                        }
                        Err(err) => tracing::warn!("{model_id} was not unloaded: {err}"),
                    }
                });
            } else if let (Some(chat_id), Some(main)) =
                (id.strip_prefix(CHAT), app.get_webview_window("main"))
            {
                window::show(app);
                window::tell(&main, "open-chat", chat_id);
            }
        }
    }
}

pub fn create(app: &AppHandle) -> tauri::Result<()> {
    TrayIconBuilder::with_id(ID)
        .icon_templated(ICON)
        .tooltip("GLASSROOM")
        .menu(&menu(app, &MenuBarView::default())?)
        .on_menu_event(|app, event| chosen(app, event.id().as_ref()))
        .build(app)?;
    Ok(())
}

pub fn set_visible(app: &AppHandle, visible: bool) {
    if let Some(tray) = app.tray_by_id(ID) {
        if let Err(err) = tray.set_visible(visible) {
            tracing::warn!("Could not change the menu bar icon: {err}");
        }
    }
}

fn render(app: &AppHandle, view: &MenuBarView, before: &MenuBarView) -> tauri::Result<()> {
    let Some(tray) = app.tray_by_id(ID) else { return Ok(()) };
    if view.needs_you != before.needs_you {
        let icon = if view.needs_you { ICON_ALERT } else { ICON };
        tray.set_icon_templated(Some(icon))?;
    }
    if view.count != before.count {
        tray.set_title(Some(view.count.as_deref().unwrap_or_default()))?;
    }
    tray.set_menu(Some(menu(app, view)?))
}

/// Keeps the icon and its menu up to date until the app ends.
pub fn follow(app: AppHandle, core: Arc<GlassCore>) {
    let mut events = core.events.subscribe();
    let mut in_front = app.state::<TauriAppState>().in_front.subscribe();
    tauri::async_runtime::spawn(async move {
        let mut bar = MenuBar::default();
        let mut shown = MenuBarView::default();
        let mut redraw_at = None;
        loop {
            tokio::select! {
                event = events.recv() => match event {
                    Ok(event) => bar.apply(&event, *in_front.borrow()),
                    Err(RecvError::Lagged(_)) => {
                        let running: Vec<String> =
                            core.get_active_runs().await.into_iter().map(|r| r.chat_id).collect();
                        bar.keep_running(&running);
                    }
                    Err(RecvError::Closed) => return,
                },
                Ok(()) = in_front.changed() => {
                    if *in_front.borrow_and_update() {
                        bar.looked();
                    }
                }
                _ = tokio::time::sleep_until(redraw_at.unwrap_or_else(tokio::time::Instant::now)), if redraw_at.is_some() => {
                    redraw_at = None;
                    let view = bar.view();
                    if view != shown {
                        if let Err(err) = render(&app, &view, &shown) {
                            tracing::warn!("The menu bar icon was not updated: {err}");
                        }
                        shown = view;
                    }
                    continue;
                }
            }
            if redraw_at.is_none() && bar.view() != shown {
                redraw_at = Some(tokio::time::Instant::now() + SETTLE);
            }
        }
    });
}
