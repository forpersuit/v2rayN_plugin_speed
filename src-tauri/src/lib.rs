pub mod model;
pub mod platform;
pub mod provider;
pub mod settings;
pub mod v2rayn;

use crate::model::{AppSettings, WidgetSnapshot};
use crate::provider::{DataProvider, ProviderCommand};
use crate::v2rayn::V2rayNPassiveProvider;
use std::path::PathBuf;
use std::sync::Mutex;
use tauri::menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, LogicalSize, Manager, PhysicalPosition, State, WindowEvent, Wry};
use tokio::sync::{mpsc, watch};

pub struct TrayHandles {
    toggle: MenuItem<Wry>,
    always_on_top: CheckMenuItem<Wry>,
    locked: CheckMenuItem<Wry>,
    compact: CheckMenuItem<Wry>,
    reset_session: MenuItem<Wry>,
    quit: MenuItem<Wry>,
}

impl TrayHandles {
    fn sync_language_and_checks(&self, cfg: &AppSettings) {
        let zh = cfg.language == "zh";
        let _ = self
            .toggle
            .set_text(if zh { "显示 / 隐藏悬浮窗" } else { "Show / Hide Widget" });
        let _ = self
            .always_on_top
            .set_text(if zh { "窗口置顶" } else { "Always on Top" });
        let _ = self
            .locked
            .set_text(if zh { "锁定位置" } else { "Lock Position" });
        let _ = self
            .compact
            .set_text(if zh { "紧凑模式" } else { "Compact Mode" });
        let _ = self
            .reset_session
            .set_text(if zh { "重置本次会话统计" } else { "Reset Session Traffic" });
        let _ = self.quit.set_text(if zh { "退出" } else { "Quit" });

        let _ = self.always_on_top.set_checked(cfg.always_on_top);
        let _ = self.locked.set_checked(cfg.locked);
        let _ = self.compact.set_checked(cfg.compact_mode);
    }
}

pub struct SharedState {
    pub settings: Mutex<AppSettings>,
    pub snapshot_rx: watch::Receiver<WidgetSnapshot>,
    pub cmd_tx: mpsc::UnboundedSender<ProviderCommand>,
    pub tray: Mutex<Option<TrayHandles>>,
}

#[tauri::command]
fn get_snapshot(state: State<'_, SharedState>) -> WidgetSnapshot {
    state.snapshot_rx.borrow().clone()
}

#[tauri::command]
fn get_settings(state: State<'_, SharedState>) -> AppSettings {
    state.settings.lock().unwrap().clone()
}

#[tauri::command]
fn update_settings(
    app: AppHandle,
    state: State<'_, SharedState>,
    new_settings: AppSettings,
) -> Result<AppSettings, String> {
    let mut sanitized = new_settings;
    sanitized.opacity = sanitized.opacity.clamp(0.55, 1.0);
    sanitized.font_scale = sanitized.font_scale.clamp(0.85, 1.35);
    if sanitized.theme != "dark" && sanitized.theme != "light" {
        sanitized.theme = "dark".to_string();
    }
    if sanitized.language != "en" && sanitized.language != "zh" {
        sanitized.language = "en".to_string();
    }
    if let Some(ref dir) = sanitized.v2rayn_data_dir {
        if dir.trim().is_empty() {
            sanitized.v2rayn_data_dir = None;
        }
    }

    let prev = {
        let mut guard = state.settings.lock().unwrap();
        let prev = guard.clone();
        *guard = sanitized.clone();
        prev
    };

    settings::save_settings(&sanitized)?;

    if let Some(win) = app.get_webview_window("main") {
        let _ = win.set_always_on_top(sanitized.always_on_top);
    }
    if let Some(ref tray) = *state.tray.lock().unwrap() {
        tray.sync_language_and_checks(&sanitized);
    }

    if prev.v2rayn_data_dir != sanitized.v2rayn_data_dir {
        let _ = state.cmd_tx.send(ProviderCommand::SetDataDir(
            sanitized.v2rayn_data_dir.as_ref().map(PathBuf::from),
        ));
    }

    let _ = app.emit("settings://changed", &sanitized);
    Ok(sanitized)
}

#[tauri::command]
fn set_widget_size(app: AppHandle, width: f64, height: f64) -> Result<(), String> {
    let Some(win) = app.get_webview_window("main") else {
        return Ok(());
    };
    win.set_size(LogicalSize::new(
        width.clamp(240.0, 620.0),
        height.clamp(44.0, 920.0),
    ))
    .map_err(|e| e.to_string())
}

#[tauri::command]
fn reset_session_traffic(state: State<'_, SharedState>) {
    let _ = state.cmd_tx.send(ProviderCommand::ResetSessionTraffic);
}

#[tauri::command]
fn refresh_now(state: State<'_, SharedState>) {
    let _ = state.cmd_tx.send(ProviderCommand::RefreshNow);
}

#[tauri::command]
fn quit_app(app: AppHandle) {
    app.exit(0);
}

fn toggle_window_visibility(app: &AppHandle) {
    if let Some(win) = app.get_webview_window("main") {
        if win.is_visible().unwrap_or(false) {
            let _ = win.hide();
        } else {
            let _ = win.show();
            let _ = win.set_focus();
        }
    }
}

fn setup_tray(app: &AppHandle, initial: &AppSettings) -> tauri::Result<TrayHandles> {
    let zh = initial.language == "zh";
    let toggle_item = MenuItem::with_id(
        app,
        "toggle",
        if zh { "显示 / 隐藏悬浮窗" } else { "Show / Hide Widget" },
        true,
        None::<&str>,
    )?;
    let top_item = CheckMenuItem::with_id(
        app,
        "always_on_top",
        if zh { "窗口置顶" } else { "Always on Top" },
        true,
        initial.always_on_top,
        None::<&str>,
    )?;
    let lock_item = CheckMenuItem::with_id(
        app,
        "locked",
        if zh { "锁定位置" } else { "Lock Position" },
        true,
        initial.locked,
        None::<&str>,
    )?;
    let compact_item = CheckMenuItem::with_id(
        app,
        "compact",
        if zh { "紧凑模式" } else { "Compact Mode" },
        true,
        initial.compact_mode,
        None::<&str>,
    )?;
    let sep1 = PredefinedMenuItem::separator(app)?;
    let reset_item = MenuItem::with_id(
        app,
        "reset_session",
        if zh { "重置本次会话统计" } else { "Reset Session Traffic" },
        true,
        None::<&str>,
    )?;
    let sep2 = PredefinedMenuItem::separator(app)?;
    let quit_item = MenuItem::with_id(
        app,
        "quit",
        if zh { "退出" } else { "Quit" },
        true,
        None::<&str>,
    )?;

    let menu = Menu::with_items(
        app,
        &[
            &toggle_item,
            &top_item,
            &lock_item,
            &compact_item,
            &sep1,
            &reset_item,
            &sep2,
            &quit_item,
        ],
    )?;

    let mut builder = TrayIconBuilder::with_id("main-tray")
        .menu(&menu)
        .tooltip("v2rayN Speed Widget")
        .show_menu_on_left_click(false)
        .on_menu_event(move |app, event| match event.id.as_ref() {
            "toggle" => toggle_window_visibility(app),
            "always_on_top" => {
                if let Some(state) = app.try_state::<SharedState>() {
                    let updated = {
                        let mut s = state.settings.lock().unwrap();
                        s.always_on_top = !s.always_on_top;
                        s.clone()
                    };
                    let _ = settings::save_settings(&updated);
                    if let Some(win) = app.get_webview_window("main") {
                        let _ = win.set_always_on_top(updated.always_on_top);
                    }
                    if let Some(ref tray) = *state.tray.lock().unwrap() {
                        tray.sync_language_and_checks(&updated);
                    }
                    let _ = app.emit("settings://changed", &updated);
                }
            }
            "locked" => {
                if let Some(state) = app.try_state::<SharedState>() {
                    let updated = {
                        let mut s = state.settings.lock().unwrap();
                        s.locked = !s.locked;
                        s.clone()
                    };
                    let _ = settings::save_settings(&updated);
                    if let Some(ref tray) = *state.tray.lock().unwrap() {
                        tray.sync_language_and_checks(&updated);
                    }
                    let _ = app.emit("settings://changed", &updated);
                }
            }
            "compact" => {
                if let Some(state) = app.try_state::<SharedState>() {
                    let updated = {
                        let mut s = state.settings.lock().unwrap();
                        s.compact_mode = !s.compact_mode;
                        s.clone()
                    };
                    let _ = settings::save_settings(&updated);
                    if let Some(ref tray) = *state.tray.lock().unwrap() {
                        tray.sync_language_and_checks(&updated);
                    }
                    let _ = app.emit("settings://changed", &updated);
                }
            }
            "reset_session" => {
                if let Some(state) = app.try_state::<SharedState>() {
                    let _ = state.cmd_tx.send(ProviderCommand::ResetSessionTraffic);
                }
            }
            "quit" => app.exit(0),
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                toggle_window_visibility(tray.app_handle());
            }
        });

    if let Some(icon) = app.default_window_icon() {
        builder = builder.icon(icon.clone());
    }

    builder.build(app)?;
    Ok(TrayHandles {
        toggle: toggle_item,
        always_on_top: top_item,
        locked: lock_item,
        compact: compact_item,
        reset_session: reset_item,
        quit: quit_item,
    })
}

fn position_window_initially(win: &tauri::WebviewWindow, cfg: &AppSettings) {
    if let (Some(x), Some(y)) = (cfg.window_x, cfg.window_y) {
        let _ = win.set_position(PhysicalPosition::new(x, y));
        return;
    }

    if let Ok(Some(monitor)) = win.current_monitor() {
        let work_size = monitor.size();
        let scale = monitor.scale_factor();
        let w = (336.0 * scale) as i32;
        let h = (348.0 * scale) as i32;
        let margin_x = (24.0 * scale) as i32;
        let margin_y = (72.0 * scale) as i32;
        let x = (work_size.width as i32 - w - margin_x).max(0);
        let y = (work_size.height as i32 - h - margin_y).max(0);
        let _ = win.set_position(PhysicalPosition::new(x, y));
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let initial_settings = settings::load_settings();
    let (snapshot_tx, snapshot_rx) = watch::channel(WidgetSnapshot::initial());
    let (cmd_tx, cmd_rx) = mpsc::unbounded_channel::<ProviderCommand>();

    let provider_dir = initial_settings.v2rayn_data_dir.as_ref().map(PathBuf::from);
    let shared_rx_for_loop = snapshot_rx.clone();

    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .manage(SharedState {
            settings: Mutex::new(initial_settings.clone()),
            snapshot_rx,
            cmd_tx,
            tray: Mutex::new(None),
        })
        .invoke_handler(tauri::generate_handler![
            get_snapshot,
            get_settings,
            update_settings,
            set_widget_size,
            reset_session_traffic,
            refresh_now,
            quit_app,
        ])
        .setup(move |app| {
            let handle = app.handle().clone();

            if let Some(win) = app.get_webview_window("main") {
                platform::configure_floating_window(&win);
                let _ = win.set_always_on_top(initial_settings.always_on_top);
                position_window_initially(&win, &initial_settings);

                let move_handle = handle.clone();
                win.on_window_event(move |event| {
                    if let WindowEvent::Moved(pos) = event {
                        if let Some(state) = move_handle.try_state::<SharedState>() {
                            let updated = {
                                let mut s = state.settings.lock().unwrap();
                                s.window_x = Some(pos.x);
                                s.window_y = Some(pos.y);
                                s.clone()
                            };
                            let _ = settings::save_settings(&updated);
                        }
                    }
                });
            }

            if let Ok(handles) = setup_tray(&handle, &initial_settings) {
                if let Some(state) = handle.try_state::<SharedState>() {
                    *state.tray.lock().unwrap() = Some(handles);
                }
            }

            let provider: Box<dyn DataProvider> = Box::new(V2rayNPassiveProvider::new(provider_dir));
            tauri::async_runtime::spawn(async move {
                let _worker = provider.start(snapshot_tx, cmd_rx);
                let mut rx = shared_rx_for_loop;
                while rx.changed().await.is_ok() {
                    let snap = rx.borrow().clone();
                    let _ = handle.emit("telemetry://snapshot", &snap);
                }
            });

            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("error while running v2rayN Speed Widget");
}
