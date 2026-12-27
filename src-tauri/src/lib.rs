pub mod audio;
pub mod capture;
pub mod commands;
pub mod media;
pub mod models;
pub mod native_capture;
pub mod ram_calc;
pub mod ring_buffer;
pub mod sysinfo;
pub mod tray;
pub mod updater;
pub mod win32;

use capture::{locate_ffmpeg, probe_ffmpeg_version, probe_supported_encoders, CaptureEngine};
use commands::AppState;
use media::MediaStore;
use models::AppConfig;
use parking_lot::Mutex;
use std::path::PathBuf;
use std::sync::Arc;
use sysinfo::detect_total_ram_mb;
use tauri::{Emitter, Manager, WindowEvent};
use tray::{build_tray, update_tray_labels, TrayHandles};
use updater::{check_latest_release, CURRENT_VERSION};
use win32::{apply_overlay_win32_flags, position_overlay_bottom_right};

fn load_config(path: &PathBuf) -> AppConfig {
    let mut cfg = std::fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str::<AppConfig>(&s).ok())
        .unwrap_or_default();

    // First-ever launch: initialize last_seen_version so "What's New" only triggers after actual updates.
    if cfg.last_seen_version.is_empty() && !path.exists() {
        cfg.last_seen_version = CURRENT_VERSION.to_string();
    }
    cfg
}

pub fn run() {
    let app_data = dirs::data_local_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("ouClip");
    let config_path = app_data.join("config.json");
    let bin_dir = app_data.join("bin");
    let cache_dir = app_data.join("cache");
    let shader_dir = app_data.join("shaders");
    let _ = std::fs::create_dir_all(&app_data);
    let _ = std::fs::create_dir_all(&shader_dir);

    let cfg = load_config(&config_path);
    let clips_dir = PathBuf::from(&cfg.clips_dir);
    let total_ram_mb = detect_total_ram_mb();

    let start_minimized = std::env::args().any(|a| a == "--minimized") || cfg.start_minimized;

    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            if let Some(w) = app.get_webview_window("main") {
                let _ = w.show();
                let _ = w.unminimize();
                let _ = w.set_focus();
            }
        }))
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_global_shortcut::Builder::new().build())
        .setup(move |app| {
            let handle = app.handle().clone();

            // Configure invisible click-through Win32 overlay window.
            if let Some(overlay) = app.get_webview_window("overlay") {
                position_overlay_bottom_right(&overlay);
                let _ = apply_overlay_win32_flags(&overlay);
                let _ = overlay.hide();
            }

            if start_minimized {
                if let Some(main_win) = app.get_webview_window("main") {
                    let _ = main_win.hide();
                }
            }

            let media = Arc::new(MediaStore::new(clips_dir.clone(), cache_dir.clone()));
            let existing_ff = locate_ffmpeg(&bin_dir);
            let ff_ver = existing_ff.as_deref().and_then(probe_ffmpeg_version);
            // Start fast with fallback list so app.manage(state) executes immediately;
            // probe hardware encoders asynchronously right after managing state.
            let initial_encs = vec![
                "av1_nvenc".to_string(),
                "hevc_nvenc".to_string(),
                "h264_nvenc".to_string(),
                "libx264".to_string(),
            ];

            let config_arc = Arc::new(Mutex::new(cfg.clone()));
            let clips_dir_mirror = Arc::new(Mutex::new(cfg.clips_dir.clone()));

            let capture = CaptureEngine::new(
                handle.clone(),
                media.clone(),
                config_arc.clone(),
                existing_ff.clone(),
                ff_ver.clone(),
                initial_encs,
                total_ram_mb,
                shader_dir.clone(),
            );

            let state = Arc::new(AppState {
                config: config_arc.clone(),
                config_path: config_path.clone(),
                bin_dir: bin_dir.clone(),
                media,
                capture: capture.clone(),
                tray: Mutex::new(None),
                last_deleted: Mutex::new(None),
                total_ram_mb,
                clips_dir_mirror: clips_dir_mirror.clone(),
                hotkey_warnings: Mutex::new(Vec::new()),
            });

            // CRITICAL: Register state FIRST so early frontend bootstrap() IPC calls never fail!
            app.manage(state.clone());

            // Persist initial config if absent.
            if !config_path.exists() {
                state.persist_config();
            }

            // Build system tray.
            let c1 = capture.clone();
            let c2 = capture.clone();
            let c3 = capture.clone();
            if let Ok(tray_handles) = build_tray(
                &handle,
                Arc::new(move || c1.save_replay()),
                Arc::new(move || {
                    c2.toggle_manual_recording();
                }),
                Arc::new(move || {
                    c3.toggle_buffer();
                }),
                clips_dir_mirror,
            ) {
                let tray_arc = Arc::new(tray_handles);
                let tray_cb = tray_arc.clone();
                capture.set_state_callback(Arc::new(move |rec, buf| {
                    update_tray_labels(&tray_cb, rec, buf);
                }));
                *state.tray.lock() = Some(TrayHandles {
                    record_item: tray_arc.record_item.clone(),
                    buffer_item: tray_arc.buffer_item.clone(),
                    _icon: tray_arc._icon.clone(),
                });
            }

            // Register global hotkeys and record any conflicts (e.g. NVIDIA Overlay owning Alt+F10).
            let hk_warnings = state.rebind_hotkeys(&handle);
            *state.hotkey_warnings.lock() = hk_warnings;

            // Probe hardware encoders on a background thread so UI launches instantaneously,
            // then start Instant Replay buffer automatically once encoders are verified.
            if let Some(ff_path) = existing_ff {
                let cap_bg = capture.clone();
                let st_bg = state.clone();
                let h_bg = handle.clone();
                let auto_buf = cfg.buffer_enabled_on_start;
                std::thread::spawn(move || {
                    let encs = probe_supported_encoders(&ff_path);
                    cap_bg.set_ffmpeg(ff_path, ff_ver, encs);
                    let _ = h_bg.emit("hardware-updated", st_bg.hardware_info());
                    if auto_buf {
                        cap_bg.start_buffer();
                    } else {
                        let _ = h_bg.emit("capture-status", cap_bg.status());
                    }
                });
            }

            // Periodic background update checks (startup + every 4 hours).
            let upd_handle = handle.clone();
            tauri::async_runtime::spawn(async move {
                tokio::time::sleep(std::time::Duration::from_secs(4)).await;
                loop {
                    if let Ok(info) = check_latest_release().await {
                        if info.has_update {
                            let _ = upd_handle.emit("update-available", info);
                        }
                    }
                    tokio::time::sleep(std::time::Duration::from_secs(4 * 3600)).await;
                }
            });

            // Intercept close button to minimize to tray instead of quitting.
            if let Some(main_win) = app.get_webview_window("main") {
                let win_clone = main_win.clone();
                main_win.on_window_event(move |event| {
                    if let WindowEvent::CloseRequested { api, .. } = event {
                        api.prevent_close();
                        let _ = win_clone.hide();
                    }
                });
            }

            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::bootstrap,
            commands::get_status,
            commands::get_clips,
            commands::get_audio_devices,
            commands::estimate_ram,
            commands::save_config,
            commands::set_hotkeys_paused,
            commands::trigger_save_replay,
            commands::trigger_toggle_record,
            commands::trigger_toggle_buffer,
            commands::prepare_audio_tracks,
            commands::save_clip_audio_state,
            commands::rename_clip_game,
            commands::delete_clip,
            commands::undo_delete_clip,
            commands::export_clip,
            commands::compress_clip_in_place,
            commands::capture_frame_to_clipboard,
            commands::open_clip_folder,
            commands::ensure_ffmpeg,
            commands::check_updates,
            commands::install_update,
            commands::mark_whats_new_seen,
            commands::window_minimize,
            commands::window_toggle_maximize,
            commands::window_set_fullscreen,
            commands::record_mic_preview,
            commands::render_mic_preview,
            commands::window_hide_to_tray,
            commands::overlay_set_visible,
            commands::test_overlay,
        ])
        .run(tauri::generate_context!())
        .expect("error while running ouClip");
}
