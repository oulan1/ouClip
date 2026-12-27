use crate::models::AppConfig;
use crate::win32::reveal_in_explorer;
use parking_lot::Mutex;
use std::path::PathBuf;
use std::sync::Arc;
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Manager};
use tauri_plugin_global_shortcut::{GlobalShortcutExt, Shortcut, ShortcutState};

pub struct TrayHandles {
    pub record_item: MenuItem<tauri::Wry>,
    pub buffer_item: MenuItem<tauri::Wry>,
    pub _icon: tauri::tray::TrayIcon<tauri::Wry>,
}

pub fn build_tray(
    app: &AppHandle,
    on_save_replay: Arc<dyn Fn() + Send + Sync + 'static>,
    on_toggle_record: Arc<dyn Fn() + Send + Sync + 'static>,
    on_toggle_buffer: Arc<dyn Fn() + Send + Sync + 'static>,
    clips_dir: Arc<Mutex<String>>,
) -> Result<TrayHandles, String> {
    let open_item =
        MenuItem::with_id(app, "open", "Открыть ouClip", true, None::<&str>).map_err(|e| e.to_string())?;
    let save_item =
        MenuItem::with_id(app, "save", "Сохранить откат", true, None::<&str>).map_err(|e| e.to_string())?;
    let record_item =
        MenuItem::with_id(app, "record", "Начать запись", true, None::<&str>).map_err(|e| e.to_string())?;
    let buffer_item =
        MenuItem::with_id(app, "buffer", "Выключить буфер", true, None::<&str>).map_err(|e| e.to_string())?;
    let folder_item =
        MenuItem::with_id(app, "folder", "Папка клипов", true, None::<&str>).map_err(|e| e.to_string())?;
    let sep = PredefinedMenuItem::separator(app).map_err(|e| e.to_string())?;
    let quit_item =
        MenuItem::with_id(app, "quit", "Выход", true, None::<&str>).map_err(|e| e.to_string())?;

    let menu = Menu::with_items(
        app,
        &[
            &open_item,
            &sep,
            &save_item,
            &record_item,
            &buffer_item,
            &folder_item,
            &sep,
            &quit_item,
        ],
    )
    .map_err(|e| e.to_string())?;

    let icon = app
        .default_window_icon()
        .cloned()
        .ok_or_else(|| "Missing default app icon".to_string())?;

    let tray = TrayIconBuilder::with_id("ouclip-tray")
        .tooltip("ouClip — Instant Replay")
        .icon(icon)
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(move |app, event| match event.id.as_ref() {
            "open" => {
                if let Some(w) = app.get_webview_window("main") {
                    let _ = w.show();
                    let _ = w.unminimize();
                    let _ = w.set_focus();
                }
            }
            "save" => on_save_replay(),
            "record" => on_toggle_record(),
            "buffer" => on_toggle_buffer(),
            "folder" => {
                let dir = PathBuf::from(clips_dir.lock().clone());
                let _ = reveal_in_explorer(&dir);
            }
            "quit" => {
                app.exit(0);
            }
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                let app = tray.app_handle();
                if let Some(w) = app.get_webview_window("main") {
                    let _ = w.show();
                    let _ = w.unminimize();
                    let _ = w.set_focus();
                }
            }
        })
        .build(app)
        .map_err(|e| e.to_string())?;

    Ok(TrayHandles {
        record_item,
        buffer_item,
        _icon: tray,
    })
}

pub fn update_tray_labels(handles: &TrayHandles, recording: bool, buffer_active: bool) {
    let _ = handles.record_item.set_text(if recording {
        "Остановить запись"
    } else {
        "Начать запись"
    });
    let _ = handles.buffer_item.set_text(if buffer_active {
        "Выключить буфер"
    } else {
        "Включить буфер"
    });
}

pub fn register_hotkeys(
    app: &AppHandle,
    cfg: &AppConfig,
    on_save_replay: Arc<dyn Fn() + Send + Sync + 'static>,
    on_toggle_record: Arc<dyn Fn() + Send + Sync + 'static>,
    on_toggle_buffer: Arc<dyn Fn() + Send + Sync + 'static>,
) -> Vec<String> {
    let gs = app.global_shortcut();
    let _ = gs.unregister_all();

    let mut warnings = Vec::new();

    let entries: Vec<(&str, &str, Arc<dyn Fn() + Send + Sync + 'static>)> = vec![
        ("Откат", &cfg.replay_hotkey, on_save_replay),
        ("Запись", &cfg.record_hotkey, on_toggle_record),
        ("Буфер", &cfg.toggle_buffer_hotkey, on_toggle_buffer),
    ];

    for (label, raw, cb) in entries {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            continue;
        }
        match trimmed.parse::<Shortcut>() {
            Ok(shortcut) => {
                let cb_clone = cb.clone();
                if let Err(e) = gs.on_shortcut(shortcut, move |_app, _sc, event| {
                    if event.state == ShortcutState::Pressed {
                        cb_clone();
                    }
                }) {
                    warnings.push(format!("{label} ({trimmed}): {e}"));
                }
            }
            Err(e) => warnings.push(format!("{label} ({trimmed}): неверный хоткей ({e})")),
        }
    }

    warnings
}
