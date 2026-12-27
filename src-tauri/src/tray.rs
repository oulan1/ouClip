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

/// Normalizes human-friendly hotkey strings (e.g. `Ctrl+Shift+R`, `Win+F10`, `Alt+0`)
/// to canonical `global-hotkey` / `Shortcut::from_str` format (`Control+Shift+KeyR`, `Super+F10`, `Alt+Digit0`).
pub fn normalize_shortcut_str(raw: &str) -> String {
    let parts: Vec<&str> = raw.split('+').map(|p| p.trim()).filter(|p| !p.is_empty()).collect();
    let len = parts.len();
    parts
        .into_iter()
        .enumerate()
        .map(|(idx, p)| {
            let low = p.to_ascii_lowercase();
            let is_last = idx + 1 == len;
            if !is_last {
                return match low.as_str() {
                    "ctrl" | "control" => "Control".to_string(),
                    "alt" | "option" => "Alt".to_string(),
                    "shift" => "Shift".to_string(),
                    "win" | "meta" | "super" | "cmd" => "Super".to_string(),
                    _ => p.to_string(),
                };
            }
            if p.len() == 1 {
                let ch = p.chars().next().unwrap();
                if ch.is_ascii_alphabetic() {
                    return format!("Key{}", ch.to_ascii_uppercase());
                }
                if ch.is_ascii_digit() {
                    return format!("Digit{ch}");
                }
            }
            p.to_string()
        })
        .collect::<Vec<_>>()
        .join("+")
}

pub fn unregister_all_hotkeys(app: &AppHandle) {
    let _ = app.global_shortcut().unregister_all();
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
        let normalized = normalize_shortcut_str(raw);
        if normalized.is_empty() {
            continue;
        }
        match normalized.parse::<Shortcut>() {
            Ok(shortcut) => {
                let cb_clone = cb.clone();
                if let Err(e) = gs.on_shortcut(shortcut, move |_app, _sc, event| {
                    if event.state == ShortcutState::Pressed {
                        cb_clone();
                    }
                }) {
                    let msg = e.to_string();
                    if msg.to_lowercase().contains("already") || msg.to_lowercase().contains("register") {
                        warnings.push(format!(
                            "{label} ({raw}): комбинация занята другой программой (например, NVIDIA Overlay)"
                        ));
                    } else {
                        warnings.push(format!("{label} ({raw}): {msg}"));
                    }
                }
            }
            Err(e) => warnings.push(format!("{label} ({raw}): некорректный формат ({e})")),
        }
    }

    warnings
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_normalize_shortcut_str() {
        assert_eq!(normalize_shortcut_str("Ctrl+Shift+F10"), "Control+Shift+F10");
        assert_eq!(normalize_shortcut_str("win + alt + R"), "Super+Alt+KeyR");
        assert_eq!(normalize_shortcut_str("Ctrl+0"), "Control+Digit0");
        assert_eq!(normalize_shortcut_str("Alt+F10"), "Alt+F10");
        assert_eq!(normalize_shortcut_str("F8"), "F8");
    }
}
