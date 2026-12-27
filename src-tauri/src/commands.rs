use crate::audio::{list_audio_devices, mic_denoise_filter, record_mic_wav};
use crate::capture::{
    download_ffmpeg, locate_ffmpeg, probe_ffmpeg_version, probe_supported_encoders, CaptureEngine,
};
use crate::media::MediaStore;
use crate::models::{
    AppConfig, AudioDeviceInfo, AudioTracksPayload, BootstrapPayload, CaptureStatus, ClipMeta,
    ExportRequest, ExportResult, HardwareInfo, MicDenoise, MicPreviewResult, RamEstimate,
    UpdateInfo,
};
use crate::ram_calc::estimate_ram_usage;
use crate::sysinfo::build_hardware_info;
use crate::tray::{register_hotkeys, update_tray_labels, TrayHandles};
use crate::updater::{
    check_latest_release, download_update_exe, is_newer_version, schedule_self_replace_and_restart,
    CURRENT_VERSION,
};
use crate::win32::{copy_png_to_clipboard, reveal_in_explorer, set_autostart};
use parking_lot::Mutex;
use std::path::PathBuf;
use std::sync::Arc;
use tauri::{AppHandle, Emitter, Manager, State};

pub struct AppState {
    pub config: Arc<Mutex<AppConfig>>,
    pub config_path: PathBuf,
    pub bin_dir: PathBuf,
    pub media: Arc<MediaStore>,
    pub capture: Arc<CaptureEngine>,
    pub tray: Mutex<Option<TrayHandles>>,
    pub last_deleted: Mutex<Option<ClipMeta>>,
    pub total_ram_mb: u64,
    pub clips_dir_mirror: Arc<Mutex<String>>,
    pub hotkey_warnings: Mutex<Vec<String>>,
}

impl AppState {
    pub fn persist_config(&self) {
        let cfg = self.config.lock().clone();
        if let Some(parent) = self.config_path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Ok(json) = serde_json::to_string_pretty(&cfg) {
            let tmp = self.config_path.with_extension("json.tmp");
            if std::fs::write(&tmp, json).is_ok() {
                let _ = std::fs::rename(&tmp, &self.config_path);
            }
        }
    }

    pub fn hardware_info(&self) -> HardwareInfo {
        build_hardware_info(
            self.capture.ffmpeg_path().map(|p| p.to_string_lossy().to_string()),
            self.capture.ffmpeg_version(),
            self.capture.supported_encoders(),
            self.capture.active_encoder(),
        )
    }

    pub fn rebind_hotkeys(&self, app: &AppHandle) -> Vec<String> {
        let cfg = self.config.lock().clone();
        let cap1 = self.capture.clone();
        let cap2 = self.capture.clone();
        let cap3 = self.capture.clone();
        let warnings = register_hotkeys(
            app,
            &cfg,
            Arc::new(move || cap1.save_replay()),
            Arc::new(move || {
                cap2.toggle_manual_recording();
            }),
            Arc::new(move || {
                cap3.toggle_buffer();
            }),
        );
        *self.hotkey_warnings.lock() = warnings.clone();
        warnings
    }
}

#[tauri::command]
pub fn bootstrap(state: State<'_, Arc<AppState>>) -> BootstrapPayload {
    let cfg = state.config.lock().clone();
    let hardware = state.hardware_info();
    let status = state.capture.status();
    let (audio_outputs, audio_inputs) = list_audio_devices();
    let ff = state.capture.ffmpeg_path();
    let clips = state.media.list_clips(ff.as_deref());

    let show_whats_new = if cfg.last_seen_version.is_empty() {
        false
    } else {
        is_newer_version(&cfg.last_seen_version, CURRENT_VERSION)
    };
    let notes = cfg
        .pending_release_notes
        .clone()
        .unwrap_or_else(|| include_str!("../../CHANGELOG.md").to_string());
    let wn_ver = cfg
        .pending_release_version
        .clone()
        .unwrap_or_else(|| CURRENT_VERSION.to_string());

    BootstrapPayload {
        app_version: CURRENT_VERSION.to_string(),
        config: cfg,
        hardware,
        status,
        audio_outputs,
        audio_inputs,
        clips,
        show_whats_new,
        whats_new_version: wn_ver,
        whats_new_notes: notes,
        server_port: state.media.server_port(),
        hotkey_warnings: state.hotkey_warnings.lock().clone(),
    }
}

#[tauri::command]
pub fn set_hotkeys_paused(
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
    paused: bool,
) -> Vec<String> {
    if paused {
        crate::tray::unregister_all_hotkeys(&app);
        Vec::new()
    } else {
        state.rebind_hotkeys(&app)
    }
}

#[tauri::command]
pub fn get_status(state: State<'_, Arc<AppState>>) -> CaptureStatus {
    state.capture.status()
}

#[tauri::command]
pub fn get_clips(state: State<'_, Arc<AppState>>) -> Vec<ClipMeta> {
    let ff = state.capture.ffmpeg_path();
    state.media.list_clips(ff.as_deref())
}

#[tauri::command]
pub fn get_audio_devices() -> (Vec<AudioDeviceInfo>, Vec<AudioDeviceInfo>) {
    list_audio_devices()
}

#[tauri::command]
pub fn estimate_ram(state: State<'_, Arc<AppState>>, config: AppConfig) -> RamEstimate {
    let hw = state.hardware_info();
    let mon = hw
        .monitors
        .get(config.monitor_index as usize)
        .or_else(|| hw.monitors.first());
    let (w, h) = mon.map(|m| (m.width, m.height)).unwrap_or((1920, 1080));
    estimate_ram_usage(&config, w, h, state.total_ram_mb)
}

#[tauri::command]
pub fn save_config(
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
    config: AppConfig,
) -> Result<Vec<String>, String> {
    let old = state.config.lock().clone();
    let dir_changed = old.clips_dir != config.clips_dir;
    let hotkey_changed = old.replay_hotkey != config.replay_hotkey
        || old.record_hotkey != config.record_hotkey
        || old.toggle_buffer_hotkey != config.toggle_buffer_hotkey;
    let autostart_changed =
        old.autostart != config.autostart || old.start_minimized != config.start_minimized;

    *state.config.lock() = config.clone();
    *state.clips_dir_mirror.lock() = config.clips_dir.clone();
    state.persist_config();

    if dir_changed {
        state.media.set_clips_dir(PathBuf::from(&config.clips_dir));
    }

    if autostart_changed {
        let _ = set_autostart(config.autostart, config.start_minimized);
    }

    state.capture.apply_config_update(&old, config.clone());

    let warnings = if hotkey_changed {
        state.rebind_hotkeys(&app)
    } else {
        Vec::new()
    };

    if let Some(th) = state.tray.lock().as_ref() {
        let st = state.capture.status();
        update_tray_labels(th, st.recording_active, st.buffer_active);
    }

    Ok(warnings)
}

#[tauri::command]
pub fn trigger_save_replay(state: State<'_, Arc<AppState>>) {
    state.capture.save_replay();
}

#[tauri::command]
pub fn trigger_toggle_record(state: State<'_, Arc<AppState>>) -> bool {
    state.capture.toggle_manual_recording()
}

#[tauri::command]
pub fn trigger_toggle_buffer(state: State<'_, Arc<AppState>>) -> bool {
    state.capture.toggle_buffer()
}

#[tauri::command]
pub fn prepare_audio_tracks(
    state: State<'_, Arc<AppState>>,
    clip_id: String,
) -> Result<AudioTracksPayload, String> {
    let ff = state
        .capture
        .ffmpeg_path()
        .ok_or_else(|| "ffmpeg.exe не найден".to_string())?;
    state.media.prepare_audio_tracks(&ff, &clip_id)
}

#[tauri::command]
pub fn save_clip_audio_state(
    state: State<'_, Arc<AppState>>,
    clip_id: String,
    mic_muted: bool,
    sys_volume: f32,
    mic_volume: f32,
) -> Result<ClipMeta, String> {
    state
        .media
        .update_audio_state(&clip_id, mic_muted, sys_volume, mic_volume)
}

#[tauri::command]
pub fn rename_clip_game(
    state: State<'_, Arc<AppState>>,
    clip_id: String,
    game: String,
) -> Result<ClipMeta, String> {
    state.media.rename_clip_game(&clip_id, game)
}

#[tauri::command]
pub fn delete_clip(state: State<'_, Arc<AppState>>, clip_id: String) -> Result<ClipMeta, String> {
    if let Some(prev) = state.last_deleted.lock().take() {
        state.media.purge_trash_item(&prev.id);
    }
    let meta = state.media.soft_delete_clip(&clip_id)?;
    *state.last_deleted.lock() = Some(meta.clone());
    Ok(meta)
}

#[tauri::command]
pub fn undo_delete_clip(state: State<'_, Arc<AppState>>) -> Result<Option<ClipMeta>, String> {
    let Some(meta) = state.last_deleted.lock().take() else {
        return Ok(None);
    };
    let restored = state.media.restore_clip(meta)?;
    Ok(Some(restored))
}

#[tauri::command]
pub async fn export_clip(
    state: State<'_, Arc<AppState>>,
    request: ExportRequest,
) -> Result<ExportResult, String> {
    let ff = state
        .capture
        .ffmpeg_path()
        .ok_or_else(|| "ffmpeg.exe не найден".to_string())?;
    let encoders = state.capture.supported_encoders();
    let media = state.media.clone();

    tokio::task::spawn_blocking(move || media.export_clip(&ff, &request, &encoders))
        .await
        .map_err(|e| format!("Task join error: {e}"))?
}

#[tauri::command]
pub async fn compress_clip_in_place(
    state: State<'_, Arc<AppState>>,
    clip_id: String,
) -> Result<(ClipMeta, u64), String> {
    let ff = state
        .capture
        .ffmpeg_path()
        .ok_or_else(|| "ffmpeg.exe не найден".to_string())?;
    let encoders = state.capture.supported_encoders();
    let media = state.media.clone();

    tokio::task::spawn_blocking(move || media.compress_in_place(&ff, &clip_id, &encoders))
        .await
        .map_err(|e| format!("Task join error: {e}"))?
}

#[tauri::command]
pub async fn capture_frame_to_clipboard(
    state: State<'_, Arc<AppState>>,
    clip_id: String,
    timestamp_sec: f64,
) -> Result<(), String> {
    let ff = state
        .capture
        .ffmpeg_path()
        .ok_or_else(|| "ffmpeg.exe не найден".to_string())?;
    let media = state.media.clone();
    let png = tokio::task::spawn_blocking(move || media.extract_frame_png(&ff, &clip_id, timestamp_sec))
        .await
        .map_err(|e| format!("Task join error: {e}"))??;
    copy_png_to_clipboard(&png)
}

#[tauri::command]
pub fn open_clip_folder(state: State<'_, Arc<AppState>>, clip_id: Option<String>) -> Result<(), String> {
    if let Some(id) = clip_id {
        let (_, path) = state.media.get_clip_path(&id)?;
        reveal_in_explorer(&path)
    } else {
        reveal_in_explorer(&state.media.clips_dir())
    }
}

#[tauri::command]
pub async fn ensure_ffmpeg(app: AppHandle, state: State<'_, Arc<AppState>>) -> Result<HardwareInfo, String> {
    if let Some(existing) = locate_ffmpeg(&state.bin_dir) {
        let ver = probe_ffmpeg_version(&existing);
        let encs = probe_supported_encoders(&existing);
        state.capture.set_ffmpeg(existing, ver, encs);
        return Ok(state.hardware_info());
    }

    state.capture.set_downloading(true, 0.0);
    let _ = app.emit("capture-status", state.capture.status());

    let res = download_ffmpeg(&app, &state.bin_dir).await;
    state.capture.set_downloading(false, 100.0);

    let path = res?;
    let ver = probe_ffmpeg_version(&path);
    let path_clone = path.clone();
    let encs = tokio::task::spawn_blocking(move || probe_supported_encoders(&path_clone))
        .await
        .unwrap_or_else(|_| vec!["libx264".to_string()]);
    state.capture.set_ffmpeg(path, ver, encs);

    if state.config.lock().buffer_enabled_on_start {
        state.capture.start_buffer();
    }
    Ok(state.hardware_info())
}

#[tauri::command]
pub async fn check_updates() -> Result<UpdateInfo, String> {
    check_latest_release().await
}

#[tauri::command]
pub async fn install_update(
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
    download_url: String,
    latest_version: String,
    release_notes: String,
    asset_size: Option<u64>,
) -> Result<(), String> {
    let exe_path = download_update_exe(&app, &download_url, asset_size).await?;
    {
        let mut cfg = state.config.lock();
        cfg.pending_release_notes = Some(release_notes);
        cfg.pending_release_version = Some(latest_version);
    }
    state.persist_config();

    schedule_self_replace_and_restart(&exe_path)?;
    app.exit(0);
    Ok(())
}

#[tauri::command]
pub fn mark_whats_new_seen(state: State<'_, Arc<AppState>>) {
    {
        let mut cfg = state.config.lock();
        cfg.last_seen_version = CURRENT_VERSION.to_string();
        cfg.pending_release_notes = None;
        cfg.pending_release_version = None;
    }
    state.persist_config();
}

#[tauri::command]
pub fn window_minimize(app: AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.minimize();
    }
}

#[tauri::command]
pub fn window_toggle_maximize(app: AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        if w.is_maximized().unwrap_or(false) {
            let _ = w.unmaximize();
        } else {
            let _ = w.maximize();
        }
    }
}

#[tauri::command]
pub fn window_set_fullscreen(app: AppHandle, fullscreen: bool) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.set_fullscreen(fullscreen);
    }
}

fn encode_mic_preview_file(
    ffmpeg: &std::path::Path,
    raw_wav: &std::path::Path,
    out_m4a: &std::path::Path,
    denoise: Option<&MicDenoise>,
) -> Result<(), String> {
    let mut cmd = std::process::Command::new(ffmpeg);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    cmd.args(["-hide_banner", "-loglevel", "error", "-y", "-i"])
        .arg(raw_wav);
    if let Some(level) = denoise {
        if let Some(af) = mic_denoise_filter(level) {
            cmd.args(["-af", &af]);
        }
    }
    cmd.args(["-c:a", "aac", "-b:a", "160k", "-movflags", "+faststart"])
        .arg(out_m4a);
    let status = cmd
        .status()
        .map_err(|e| format!("ffmpeg mic preview error: {e}"))?;
    if !status.success() {
        return Err("Не удалось обработать запись микрофона".to_string());
    }
    Ok(())
}

#[tauri::command]
pub async fn record_mic_preview(
    state: State<'_, Arc<AppState>>,
    device_id: Option<String>,
    denoise: MicDenoise,
) -> Result<MicPreviewResult, String> {
    let ff = state
        .capture
        .ffmpeg_path()
        .ok_or_else(|| "ffmpeg.exe не найден".to_string())?;
    let cache = state.media.cache_dir();
    let raw_wav = cache.join("mic_preview_raw.wav");
    let raw_m4a = cache.join("mic_preview_raw.m4a");
    let clean_m4a = cache.join("mic_preview_clean.m4a");
    let wav_clone = raw_wav.clone();
    let raw_m4a_clone = raw_m4a.clone();
    let clean_m4a_clone = clean_m4a.clone();

    tokio::task::spawn_blocking(move || -> Result<(), String> {
        record_mic_wav(device_id, &wav_clone, 5.0)?;
        encode_mic_preview_file(&ff, &wav_clone, &raw_m4a_clone, None)?;
        encode_mic_preview_file(&ff, &wav_clone, &clean_m4a_clone, Some(&denoise))?;
        Ok(())
    })
    .await
    .map_err(|e| format!("Task join error: {e}"))??;

    Ok(MicPreviewResult {
        raw_url: state.media.register_temp_audio("mic_prev_raw", raw_m4a),
        filtered_url: state.media.register_temp_audio("mic_prev_clean", clean_m4a),
    })
}

#[tauri::command]
pub async fn render_mic_preview(
    state: State<'_, Arc<AppState>>,
    denoise: MicDenoise,
) -> Result<Option<String>, String> {
    let raw_wav = state.media.cache_dir().join("mic_preview_raw.wav");
    if !raw_wav.exists() {
        return Ok(None);
    }
    let ff = state
        .capture
        .ffmpeg_path()
        .ok_or_else(|| "ffmpeg.exe не найден".to_string())?;
    let clean_m4a = state.media.cache_dir().join("mic_preview_clean.m4a");
    let clean_clone = clean_m4a.clone();

    tokio::task::spawn_blocking(move || {
        encode_mic_preview_file(&ff, &raw_wav, &clean_clone, Some(&denoise))
    })
    .await
    .map_err(|e| format!("Task join error: {e}"))??;

    Ok(Some(
        state.media.register_temp_audio("mic_prev_clean", clean_m4a),
    ))
}

#[tauri::command]
pub fn window_hide_to_tray(app: AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.hide();
    }
}

#[tauri::command]
pub fn overlay_set_visible(app: AppHandle, visible: bool) {
    if let Some(ov) = app.get_webview_window("overlay") {
        if visible {
            crate::win32::position_overlay_bottom_right(&ov);
            let _ = ov.show();
            let _ = crate::win32::apply_overlay_win32_flags(&ov);
        } else {
            let _ = ov.hide();
        }
    }
}

#[tauri::command]
pub fn test_overlay(app: AppHandle) {
    let payload = crate::models::OverlayPayload {
        kind: "replay_saved".to_string(),
        title: "Откат сохранён".to_string(),
        subtitle: "Невидим на записи · 45 сек".to_string(),
    };
    let _ = app.emit("overlay-notify", payload);
}
