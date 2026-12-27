use crate::models::{
    AudioTracksPayload, ClipKind, ClipMeta, CropRect, ExportRequest, ExportResult,
};
use crate::ram_calc::{compute_discord_video_kbps, even};
use crate::win32::copy_file_to_clipboard;
use chrono::Local;
use parking_lot::Mutex;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use tokio::io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt};
use tokio::net::TcpListener;
use uuid::Uuid;

#[cfg(windows)]
use std::os::windows::process::CommandExt;
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

fn silent_cmd(program: &Path) -> Command {
    let mut cmd = Command::new(program);
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);
    cmd
}

pub struct MediaStore {
    meta_map: Mutex<HashMap<String, ClipMeta>>,
    clips_dir: Mutex<PathBuf>,
    cache_dir: PathBuf,
    server_port: u16,
    server_token: String,
    file_routes: Arc<Mutex<HashMap<String, (PathBuf, &'static str)>>>,
}

impl MediaStore {
    pub fn new(clips_dir: PathBuf, cache_dir: PathBuf) -> Self {
        let _ = std::fs::create_dir_all(&clips_dir);
        let _ = std::fs::create_dir_all(cache_dir.join("thumbs"));
        let _ = std::fs::create_dir_all(cache_dir.join("audio"));
        let _ = std::fs::create_dir_all(cache_dir.join("exports"));

        let server_token = Uuid::new_v4().simple().to_string();
        let file_routes: Arc<Mutex<HashMap<String, (PathBuf, &'static str)>>> =
            Arc::new(Mutex::new(HashMap::new()));

        let port = start_range_server(file_routes.clone(), server_token.clone());

        let store = Self {
            meta_map: Mutex::new(HashMap::new()),
            clips_dir: Mutex::new(clips_dir),
            cache_dir,
            server_port: port,
            server_token,
            file_routes,
        };
        store.load_meta();
        store
    }

    pub fn server_port(&self) -> u16 {
        self.server_port
    }

    pub fn cache_dir(&self) -> PathBuf {
        self.cache_dir.clone()
    }

    pub fn register_temp_audio(&self, key: &str, path: PathBuf) -> String {
        let stamp = Local::now().timestamp_millis();
        format!("{}?v={stamp}", self.register_route(key.to_string(), path, "audio/mp4"))
    }

    pub fn clips_dir(&self) -> PathBuf {
        self.clips_dir.lock().clone()
    }

    pub fn set_clips_dir(&self, new_dir: PathBuf) {
        let _ = std::fs::create_dir_all(&new_dir);
        *self.clips_dir.lock() = new_dir;
        self.load_meta();
    }

    fn meta_path(&self) -> PathBuf {
        self.clips_dir().join(".ouclip-meta.json")
    }

    fn load_meta(&self) {
        let path = self.meta_path();
        if let Ok(content) = std::fs::read_to_string(&path) {
            if let Ok(list) = serde_json::from_str::<Vec<ClipMeta>>(&content) {
                let mut map = self.meta_map.lock();
                map.clear();
                for c in list {
                    map.insert(c.id.clone(), c);
                }
            }
        }
    }

    fn save_meta(&self) {
        let path = self.meta_path();
        let tmp = path.with_extension("json.tmp");
        let list: Vec<ClipMeta> = self.meta_map.lock().values().cloned().collect();
        if let Ok(json) = serde_json::to_string_pretty(&list) {
            if std::fs::write(&tmp, json).is_ok() {
                let _ = std::fs::rename(&tmp, &path);
            }
        }
    }

    fn register_route(&self, key: String, path: PathBuf, mime: &'static str) -> String {
        self.file_routes.lock().insert(key.clone(), (path, mime));
        format!(
            "http://127.0.0.1:{}/media/{}/{}",
            self.server_port, self.server_token, key
        )
    }

    fn decorate_urls(&self, clip: &mut ClipMeta) {
        let video_path = self.clips_dir().join(&clip.filename);
        if video_path.exists() {
            let vkey = format!("v_{}", clip.id);
            clip.video_url = Some(self.register_route(vkey, video_path, "video/mp4"));
        }
        let thumb_path = self.cache_dir.join("thumbs").join(format!("{}.jpg", clip.id));
        if thumb_path.exists() {
            let tkey = format!("t_{}", clip.id);
            clip.thumb_url = Some(self.register_route(tkey, thumb_path, "image/jpeg"));
        }
    }

    pub fn list_clips(&self, ffmpeg: Option<&Path>) -> Vec<ClipMeta> {
        let dir = self.clips_dir();
        let mut dirty = false;

        let mut present_files: HashMap<String, PathBuf> = HashMap::new();
        if let Ok(entries) = std::fs::read_dir(&dir) {
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_file() {
                    let ext = path
                        .extension()
                        .and_then(|e| e.to_str())
                        .unwrap_or("")
                        .to_lowercase();
                    if ext == "mp4" || ext == "mkv" || ext == "mov" {
                        if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
                            if !name.ends_with(".tmp.mp4") {
                                present_files.insert(name.to_string(), path);
                            }
                        }
                    }
                }
            }
        }

        // Remove entries whose files vanished.
        {
            let mut map = self.meta_map.lock();
            let missing: Vec<String> = map
                .iter()
                .filter(|(_, m)| !present_files.contains_key(&m.filename))
                .map(|(k, _)| k.clone())
                .collect();
            for id in missing {
                map.remove(&id);
                dirty = true;
            }
        }

        // Discover untracked mp4 files in clips folder.
        let known_files: Vec<String> = self
            .meta_map
            .lock()
            .values()
            .map(|m| m.filename.clone())
            .collect();

        for (fname, path) in &present_files {
            if known_files.contains(fname) {
                continue;
            }
            let size_bytes = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
            let probe = ffmpeg
                .map(|ff| probe_media(ff, path))
                .unwrap_or_default();
            let recorded_at = std::fs::metadata(path)
                .and_then(|m| m.modified())
                .ok()
                .map(|st| chrono::DateTime::<Local>::from(st).to_rfc3339())
                .unwrap_or_else(|| Local::now().to_rfc3339());
            let id = Uuid::new_v4().to_string();
            let kind = if fname.to_lowercase().contains("rec_") {
                ClipKind::Manual
            } else {
                ClipKind::Replay
            };
            let meta = ClipMeta {
                id: id.clone(),
                filename: fname.clone(),
                kind,
                game: "Рабочий стол".to_string(),
                process_name: "imported".to_string(),
                recorded_at,
                duration_sec: probe.duration_sec,
                size_bytes,
                width: probe.width,
                height: probe.height,
                codec: probe.codec,
                has_mic_track: probe.audio_tracks >= 2,
                mic_muted: false,
                sys_volume: 1.0,
                mic_volume: 1.0,
                original_size_bytes: None,
                compressed: false,
                video_url: None,
                thumb_url: None,
            };
            if let Some(ff) = ffmpeg {
                let _ = generate_thumbnail(ff, path, &self.cache_dir.join("thumbs").join(format!("{id}.jpg")), probe.duration_sec);
            }
            self.meta_map.lock().insert(id, meta);
            dirty = true;
        }

        if dirty {
            self.save_meta();
        }

        let mut list: Vec<ClipMeta> = self.meta_map.lock().values().cloned().collect();
        for c in &mut list {
            if let Some(ff) = ffmpeg {
                let tp = self.cache_dir.join("thumbs").join(format!("{}.jpg", c.id));
                let vp = dir.join(&c.filename);
                if !tp.exists() && vp.exists() {
                    let _ = generate_thumbnail(ff, &vp, &tp, c.duration_sec);
                }
            }
            self.decorate_urls(c);
        }

        list.sort_by(|a, b| b.recorded_at.cmp(&a.recorded_at));
        list
    }

    pub fn register_saved_clip(
        &self,
        ffmpeg: &Path,
        filename: String,
        kind: ClipKind,
        game: String,
        process_name: String,
        fallback_duration_sec: f64,
        default_sys_vol: f32,
        default_mic_vol: f32,
    ) -> Result<ClipMeta, String> {
        let path = self.clips_dir().join(&filename);
        let size_bytes = std::fs::metadata(&path)
            .map_err(|e| format!("Clip metadata error: {e}"))?
            .len();
        let probe = probe_media(ffmpeg, &path);
        let id = Uuid::new_v4().to_string();
        let thumb_path = self.cache_dir.join("thumbs").join(format!("{id}.jpg"));
        let duration_sec = if probe.duration_sec > 0.1 {
            probe.duration_sec
        } else {
            fallback_duration_sec
        };
        let _ = generate_thumbnail(ffmpeg, &path, &thumb_path, duration_sec);

        let mut meta = ClipMeta {
            id: id.clone(),
            filename,
            kind,
            game,
            process_name,
            recorded_at: Local::now().to_rfc3339(),
            duration_sec,
            size_bytes,
            width: probe.width,
            height: probe.height,
            codec: probe.codec,
            has_mic_track: probe.audio_tracks >= 2,
            mic_muted: false,
            sys_volume: default_sys_vol,
            mic_volume: default_mic_vol,
            original_size_bytes: None,
            compressed: false,
            video_url: None,
            thumb_url: None,
        };

        self.meta_map.lock().insert(id, meta.clone());
        self.save_meta();
        self.decorate_urls(&mut meta);
        Ok(meta)
    }

    pub fn get_clip_path(&self, clip_id: &str) -> Result<(ClipMeta, PathBuf), String> {
        let meta = self
            .meta_map
            .lock()
            .get(clip_id)
            .cloned()
            .ok_or_else(|| "Клип не найден".to_string())?;
        let path = self.clips_dir().join(&meta.filename);
        if !path.exists() {
            return Err("Видеофайл клипа отсутствует на диске".to_string());
        }
        Ok((meta, path))
    }

    pub fn update_audio_state(
        &self,
        clip_id: &str,
        mic_muted: bool,
        sys_volume: f32,
        mic_volume: f32,
    ) -> Result<ClipMeta, String> {
        let mut updated = {
            let mut map = self.meta_map.lock();
            let entry = map
                .get_mut(clip_id)
                .ok_or_else(|| "Клип не найден".to_string())?;
            entry.mic_muted = mic_muted;
            entry.sys_volume = sys_volume.clamp(0.0, 2.0);
            entry.mic_volume = mic_volume.clamp(0.0, 2.0);
            entry.clone()
        };
        self.save_meta();
        self.decorate_urls(&mut updated);
        Ok(updated)
    }

    pub fn rename_clip_game(&self, clip_id: &str, game: String) -> Result<ClipMeta, String> {
        let clean = game.trim();
        if clean.is_empty() {
            return Err("Название не может быть пустым".to_string());
        }
        let mut updated = {
            let mut map = self.meta_map.lock();
            let entry = map
                .get_mut(clip_id)
                .ok_or_else(|| "Клип не найден".to_string())?;
            entry.game = clean.to_string();
            entry.clone()
        };
        self.save_meta();
        self.decorate_urls(&mut updated);
        Ok(updated)
    }

    /// Soft-deletes a clip by moving it into cache trash so Undo works reliably.
    pub fn soft_delete_clip(&self, clip_id: &str) -> Result<ClipMeta, String> {
        let meta = self
            .meta_map
            .lock()
            .remove(clip_id)
            .ok_or_else(|| "Клип не найден".to_string())?;
        let src = self.clips_dir().join(&meta.filename);
        let trash_dir = self.cache_dir.join("trash");
        let _ = std::fs::create_dir_all(&trash_dir);
        if src.exists() {
            let dst = trash_dir.join(format!("{}.mp4", meta.id));
            if std::fs::rename(&src, &dst).is_err() {
                let _ = std::fs::copy(&src, &dst);
                let _ = std::fs::remove_file(&src);
            }
        }
        self.save_meta();
        Ok(meta)
    }

    pub fn restore_clip(&self, meta: ClipMeta) -> Result<ClipMeta, String> {
        let trash = self.cache_dir.join("trash").join(format!("{}.mp4", meta.id));
        let dst = self.clips_dir().join(&meta.filename);
        if trash.exists() {
            if std::fs::rename(&trash, &dst).is_err() {
                std::fs::copy(&trash, &dst).map_err(|e| format!("Restore error: {e}"))?;
                let _ = std::fs::remove_file(&trash);
            }
        }
        let mut restored = meta.clone();
        self.meta_map.lock().insert(meta.id.clone(), meta);
        self.save_meta();
        self.decorate_urls(&mut restored);
        Ok(restored)
    }

    pub fn purge_trash_item(&self, clip_id: &str) {
        let trash = self.cache_dir.join("trash").join(format!("{clip_id}.mp4"));
        let _ = std::fs::remove_file(trash);
        let _ = std::fs::remove_file(self.cache_dir.join("thumbs").join(format!("{clip_id}.jpg")));
        let _ = std::fs::remove_file(self.cache_dir.join("audio").join(format!("{clip_id}_t0.m4a")));
        let _ = std::fs::remove_file(self.cache_dir.join("audio").join(format!("{clip_id}_t1.m4a")));
    }

    /// Extracts Track 0 (System) and Track 1 (Mic) via `-c copy` for synchronized Web Audio preview.
    pub fn prepare_audio_tracks(
        &self,
        ffmpeg: &Path,
        clip_id: &str,
    ) -> Result<AudioTracksPayload, String> {
        let (meta, video_path) = self.get_clip_path(clip_id)?;
        if !meta.has_mic_track {
            return Ok(AudioTracksPayload {
                has_mic_track: false,
                system_url: None,
                mic_url: None,
            });
        }

        let audio_dir = self.cache_dir.join("audio");
        let t0 = audio_dir.join(format!("{clip_id}_t0.m4a"));
        let t1 = audio_dir.join(format!("{clip_id}_t1.m4a"));

        if !t0.exists() {
            let status = silent_cmd(ffmpeg)
                .args(["-hide_banner", "-loglevel", "error", "-y", "-i"])
                .arg(&video_path)
                .args(["-map", "0:a:0", "-c:a", "copy", "-movflags", "+faststart"])
                .arg(&t0)
                .status()
                .map_err(|e| format!("ffmpeg extract t0 failed: {e}"))?;
            if !status.success() {
                return Err("Не удалось извлечь дорожку системы".to_string());
            }
        }

        if !t1.exists() {
            let status = silent_cmd(ffmpeg)
                .args(["-hide_banner", "-loglevel", "error", "-y", "-i"])
                .arg(&video_path)
                .args(["-map", "0:a:1", "-c:a", "copy", "-movflags", "+faststart"])
                .arg(&t1)
                .status()
                .map_err(|e| format!("ffmpeg extract t1 failed: {e}"))?;
            if !status.success() {
                return Err("Не удалось извлечь дорожку микрофона".to_string());
            }
        }

        let sys_url = self.register_route(format!("a0_{clip_id}"), t0, "audio/mp4");
        let mic_url = self.register_route(format!("a1_{clip_id}"), t1, "audio/mp4");

        Ok(AudioTracksPayload {
            has_mic_track: true,
            system_url: Some(sys_url),
            mic_url: Some(mic_url),
        })
    }

    pub fn enforce_storage_limit(&self, max_gb: f32) -> u32 {
        let max_bytes = (max_gb.max(1.0) as f64 * 1024.0 * 1024.0 * 1024.0) as u64;
        let mut list: Vec<ClipMeta> = self.meta_map.lock().values().cloned().collect();
        list.sort_by(|a, b| a.recorded_at.cmp(&b.recorded_at)); // oldest first

        let mut total: u64 = list.iter().map(|c| c.size_bytes).sum();
        let mut deleted = 0u32;

        for clip in list {
            if total <= max_bytes {
                break;
            }
            let p = self.clips_dir().join(&clip.filename);
            let _ = std::fs::remove_file(p);
            self.meta_map.lock().remove(&clip.id);
            self.purge_trash_item(&clip.id);
            total = total.saturating_sub(clip.size_bytes);
            deleted += 1;
        }
        if deleted > 0 {
            self.save_meta();
        }
        deleted
    }

    pub fn extract_frame_png(
        &self,
        ffmpeg: &Path,
        clip_id: &str,
        timestamp_sec: f64,
    ) -> Result<Vec<u8>, String> {
        let (_, path) = self.get_clip_path(clip_id)?;
        let out = silent_cmd(ffmpeg)
            .args(["-hide_banner", "-loglevel", "error", "-ss"])
            .arg(format!("{:.3}", timestamp_sec.max(0.0)))
            .arg("-i")
            .arg(&path)
            .args(["-frames:v", "1", "-f", "image2pipe", "-vcodec", "png", "pipe:1"])
            .output()
            .map_err(|e| format!("ffmpeg frame capture failed: {e}"))?;
        if !out.status.success() || out.stdout.is_empty() {
            return Err("Не удалось извлечь кадр".to_string());
        }
        Ok(out.stdout)
    }

    /// Compresses original video file in-place via AV1/HEVC NVENC while keeping ALL audio tracks intact.
    pub fn compress_in_place(
        &self,
        ffmpeg: &Path,
        clip_id: &str,
        supported_encoders: &[String],
    ) -> Result<(ClipMeta, u64), String> {
        let (meta, src_path) = self.get_clip_path(clip_id)?;
        let old_size = std::fs::metadata(&src_path).map(|m| m.len()).unwrap_or(meta.size_bytes);

        let encoder = if supported_encoders.iter().any(|e| e == "av1_nvenc") {
            "av1_nvenc"
        } else if supported_encoders.iter().any(|e| e == "hevc_nvenc") {
            "hevc_nvenc"
        } else if supported_encoders.iter().any(|e| e == "hevc_amf") {
            "hevc_amf"
        } else if supported_encoders.iter().any(|e| e == "hevc_qsv") {
            "hevc_qsv"
        } else {
            "libx264"
        };

        let tmp = src_path.with_extension("compress.tmp.mp4");
        let mut cmd = silent_cmd(ffmpeg);
        cmd.args(["-hide_banner", "-loglevel", "error", "-y", "-i"])
            .arg(&src_path)
            .args(["-map", "0:v:0", "-map", "0:a?", "-c:a", "copy", "-c:v", encoder]);

        match encoder {
            "av1_nvenc" | "hevc_nvenc" => {
                cmd.args(["-preset", "p5", "-rc", "vbr", "-cq", "26", "-b:v", "0"]);
            }
            "libx264" => {
                cmd.args(["-preset", "fast", "-crf", "24"]);
            }
            _ => {
                cmd.args(["-b:v", "6M"]);
            }
        }
        cmd.args(["-movflags", "+faststart"]).arg(&tmp);

        let status = cmd
            .status()
            .map_err(|e| format!("Ошибка сжатия: {e}"))?;
        if !status.success() || !tmp.exists() {
            let _ = std::fs::remove_file(&tmp);
            return Err("ffmpeg завершился с ошибкой при сжатии".to_string());
        }

        let new_size = std::fs::metadata(&tmp).map(|m| m.len()).unwrap_or(old_size);
        if new_size >= old_size {
            let _ = std::fs::remove_file(&tmp);
            return Err("Видео уже оптимально сжато — размер не уменьшился".to_string());
        }

        std::fs::rename(&tmp, &src_path).map_err(|e| format!("Не удалось заменить файл: {e}"))?;
        let saved_bytes = old_size.saturating_sub(new_size);

        let mut updated = {
            let mut map = self.meta_map.lock();
            let entry = map.get_mut(clip_id).ok_or_else(|| "Клип не найден".to_string())?;
            if entry.original_size_bytes.is_none() {
                entry.original_size_bytes = Some(old_size);
            }
            entry.size_bytes = new_size;
            entry.compressed = true;
            entry.codec = encoder.to_string();
            entry.clone()
        };
        self.save_meta();
        self.decorate_urls(&mut updated);
        Ok((updated, saved_bytes))
    }

    pub fn export_clip(
        &self,
        ffmpeg: &Path,
        req: &ExportRequest,
        supported_encoders: &[String],
    ) -> Result<ExportResult, String> {
        let (meta, src_path) = self.get_clip_path(&req.clip_id)?;
        let start = req.trim_start.max(0.0);
        let end = if req.trim_end > start + 0.1 {
            req.trim_end.min(meta.duration_sec.max(start + 0.2))
        } else {
            meta.duration_sec.max(start + 0.5)
        };
        let duration = (end - start).max(0.2);

        let has_crop = req
            .crop
            .as_ref()
            .map(|c| c.w < 0.995 || c.h < 0.995 || c.x > 0.005 || c.y > 0.005)
            .unwrap_or(false);
        let audio_modified = (req.sys_volume - 1.0).abs() > 0.01
            || (req.mic_volume - 1.0).abs() > 0.01
            || (meta.has_mic_track && req.mic_muted);

        let h264_enc = pick_h264_encoder(supported_encoders);
        let exports_dir = self.cache_dir.join("exports");
        let _ = std::fs::create_dir_all(&exports_dir);

        let safe_stem = format!(
            "ouClip_{}_{}",
            sanitize_filename(&meta.game),
            Local::now().format("%Y%m%d_%H%M%S")
        );

        match req.mode.as_str() {
            "discord" => {
                let limit_mb = req.discord_limit_mb.unwrap_or(19.5).clamp(2.0, 500.0);
                let out_path = exports_dir.join(format!("{safe_stem}_discord.mp4"));
                let audio_kbps = if duration > 90.0 { 96 } else { 128 };
                let (mut v_kbps, max_h) = compute_discord_video_kbps(duration, limit_mb, audio_kbps);

                for attempt in 0..2 {
                    encode_export(
                        ffmpeg,
                        &src_path,
                        &out_path,
                        start,
                        duration,
                        req.crop.as_ref().filter(|_| has_crop),
                        &meta,
                        req.mic_muted,
                        req.sys_volume,
                        req.mic_volume,
                        h264_enc,
                        Some(v_kbps),
                        max_h,
                        audio_kbps,
                        None,
                    )?;
                    let sz = std::fs::metadata(&out_path).map(|m| m.len()).unwrap_or(0);
                    let limit_bytes = (limit_mb as f64 * 1024.0 * 1024.0) as u64;
                    if sz <= limit_bytes || attempt == 1 {
                        copy_file_to_clipboard(&out_path)?;
                        return Ok(ExportResult {
                            ok: true,
                            message: format!(
                                "Готово ({:.1} МБ)! Нажми Ctrl + V в Discord",
                                sz as f64 / (1024.0 * 1024.0)
                            ),
                            output_path: Some(out_path.to_string_lossy().to_string()),
                            size_bytes: Some(sz),
                            new_clip: None,
                        });
                    }
                    // Slightly over budget: trim bitrate for second pass.
                    v_kbps = ((v_kbps as f64) * 0.86).max(180.0) as u32;
                }
                unreachable!()
            }
            "telegram" => {
                let out_path = exports_dir.join(format!("{safe_stem}_tg.mp4"));
                encode_export(
                    ffmpeg,
                    &src_path,
                    &out_path,
                    start,
                    duration,
                    req.crop.as_ref().filter(|_| has_crop),
                    &meta,
                    req.mic_muted,
                    req.sys_volume,
                    req.mic_volume,
                    h264_enc,
                    None,
                    Some(1080),
                    128,
                    Some(24),
                )?;
                let sz = std::fs::metadata(&out_path).map(|m| m.len()).unwrap_or(0);
                copy_file_to_clipboard(&out_path)?;
                Ok(ExportResult {
                    ok: true,
                    message: format!(
                        "Готово ({:.1} МБ)! Нажми Ctrl + V в Telegram",
                        sz as f64 / (1024.0 * 1024.0)
                    ),
                    output_path: Some(out_path.to_string_lossy().to_string()),
                    size_bytes: Some(sz),
                    new_clip: None,
                })
            }
            "copy" => {
                let full_range = start < 0.15 && end >= meta.duration_sec - 0.15;
                let target = if full_range && !has_crop && !audio_modified {
                    src_path.clone()
                } else {
                    let out_path = exports_dir.join(format!("{safe_stem}_copy.mp4"));
                    encode_export(
                        ffmpeg,
                        &src_path,
                        &out_path,
                        start,
                        duration,
                        req.crop.as_ref().filter(|_| has_crop),
                        &meta,
                        req.mic_muted,
                        req.sys_volume,
                        req.mic_volume,
                        h264_enc,
                        None,
                        None,
                        160,
                        Some(21),
                    )?;
                    out_path
                };
                let sz = std::fs::metadata(&target).map(|m| m.len()).unwrap_or(0);
                copy_file_to_clipboard(&target)?;
                Ok(ExportResult {
                    ok: true,
                    message: "Файл скопирован в буфер обмена (Ctrl + V)".to_string(),
                    output_path: Some(target.to_string_lossy().to_string()),
                    size_bytes: Some(sz),
                    new_clip: None,
                })
            }
            "save_new" => {
                let filename = format!("{safe_stem}_edit.mp4");
                let out_path = self.clips_dir().join(&filename);
                if !has_crop && !audio_modified {
                    // Fast stream copy without re-encoding.
                    let status = silent_cmd(ffmpeg)
                        .args(["-hide_banner", "-loglevel", "error", "-y", "-ss"])
                        .arg(format!("{start:.3}"))
                        .arg("-i")
                        .arg(&src_path)
                        .args(["-t", &format!("{duration:.3}")])
                        .args(["-map", "0", "-c", "copy", "-movflags", "+faststart"])
                        .arg(&out_path)
                        .status()
                        .map_err(|e| format!("ffmpeg copy failed: {e}"))?;
                    if !status.success() {
                        return Err("Не удалось сохранить обрезанный клип".to_string());
                    }
                } else {
                    encode_export(
                        ffmpeg,
                        &src_path,
                        &out_path,
                        start,
                        duration,
                        req.crop.as_ref().filter(|_| has_crop),
                        &meta,
                        req.mic_muted,
                        req.sys_volume,
                        req.mic_volume,
                        h264_enc,
                        None,
                        None,
                        192,
                        Some(21),
                    )?;
                }
                let new_clip = self.register_saved_clip(
                    ffmpeg,
                    filename,
                    meta.kind.clone(),
                    meta.game.clone(),
                    meta.process_name.clone(),
                    duration,
                    1.0,
                    1.0,
                )?;
                let sz = new_clip.size_bytes;
                Ok(ExportResult {
                    ok: true,
                    message: "Новый клип сохранён в галерею".to_string(),
                    output_path: Some(out_path.to_string_lossy().to_string()),
                    size_bytes: Some(sz),
                    new_clip: Some(new_clip),
                })
            }
            "gif" => {
                let gif_dur = duration.min(20.0);
                let out_path = exports_dir.join(format!("{safe_stem}.gif"));
                let mut vf_parts = vec!["fps=15".to_string()];
                if let Some(c) = req.crop.as_ref().filter(|_| has_crop) {
                    let cw = even((c.w * meta.width as f64).round().max(32.0) as u32);
                    let ch = even((c.h * meta.height as f64).round().max(32.0) as u32);
                    let cx = (c.x * meta.width as f64).round().max(0.0) as u32;
                    let cy = (c.y * meta.height as f64).round().max(0.0) as u32;
                    vf_parts.push(format!("crop={cw}:{ch}:{cx}:{cy}"));
                }
                vf_parts.push("scale=640:-1:flags=lanczos".to_string());
                let chain = vf_parts.join(",");
                let filter = format!(
                    "{chain},split[s0][s1];[s0]palettegen=max_colors=128:stats_mode=diff[p];[s1][p]paletteuse=dither=bayer"
                );
                let status = silent_cmd(ffmpeg)
                    .args(["-hide_banner", "-loglevel", "error", "-y", "-ss"])
                    .arg(format!("{start:.3}"))
                    .arg("-i")
                    .arg(&src_path)
                    .args(["-t", &format!("{gif_dur:.3}"), "-vf", &filter])
                    .arg(&out_path)
                    .status()
                    .map_err(|e| format!("ffmpeg gif failed: {e}"))?;
                if !status.success() {
                    return Err("Не удалось создать GIF".to_string());
                }
                let sz = std::fs::metadata(&out_path).map(|m| m.len()).unwrap_or(0);
                copy_file_to_clipboard(&out_path)?;
                Ok(ExportResult {
                    ok: true,
                    message: format!(
                        "GIF готов ({:.1} МБ) и скопирован в буфер!",
                        sz as f64 / (1024.0 * 1024.0)
                    ),
                    output_path: Some(out_path.to_string_lossy().to_string()),
                    size_bytes: Some(sz),
                    new_clip: None,
                })
            }
            other => Err(format!("Неизвестный режим экспорта: {other}")),
        }
    }
}

fn pick_h264_encoder(supported: &[String]) -> &'static str {
    if supported.iter().any(|e| e == "h264_nvenc") {
        "h264_nvenc"
    } else if supported.iter().any(|e| e == "h264_amf") {
        "h264_amf"
    } else if supported.iter().any(|e| e == "h264_qsv") {
        "h264_qsv"
    } else {
        "libx264"
    }
}

#[allow(clippy::too_many_arguments)]
fn encode_export(
    ffmpeg: &Path,
    src_path: &Path,
    out_path: &Path,
    start: f64,
    duration: f64,
    crop: Option<&CropRect>,
    meta: &ClipMeta,
    mic_muted: bool,
    sys_volume: f32,
    mic_volume: f32,
    encoder: &str,
    target_video_kbps: Option<u32>,
    max_height: Option<u32>,
    audio_kbps: u32,
    cq: Option<u32>,
) -> Result<(), String> {
    let mut v_filters = Vec::new();
    if let Some(c) = crop {
        let w = meta.width.max(2) as f64;
        let h = meta.height.max(2) as f64;
        let cw = even((c.w * w).round().max(32.0) as u32);
        let ch = even((c.h * h).round().max(32.0) as u32);
        let cx = ((c.x * w).round().max(0.0) as u32).min(meta.width.saturating_sub(cw));
        let cy = ((c.y * h).round().max(0.0) as u32).min(meta.height.saturating_sub(ch));
        v_filters.push(format!("crop={cw}:{ch}:{cx}:{cy}"));
    }
    if let Some(mh) = max_height {
        v_filters.push(format!("scale=-2:'min({mh},ih)'"));
    }
    v_filters.push("format=yuv420p".to_string());
    let v_chain = v_filters.join(",");

    let mut fc_parts = vec![format!("[0:v:0]{v_chain}[vout]")];
    if meta.has_mic_track && !mic_muted && mic_volume > 0.005 {
        fc_parts.push(format!("[0:a:0]volume={sys_volume:.3}[a0]"));
        fc_parts.push(format!("[0:a:1]volume={mic_volume:.3}[a1]"));
        fc_parts.push(
            "[a0][a1]amix=inputs=2:duration=first:dropout_transition=0:normalize=0[aout]"
                .to_string(),
        );
    } else {
        fc_parts.push(format!("[0:a:0]volume={sys_volume:.3}[aout]"));
    }
    let filter_complex = fc_parts.join(";");

    let mut cmd = silent_cmd(ffmpeg);
    cmd.args(["-hide_banner", "-loglevel", "error", "-y", "-ss"])
        .arg(format!("{start:.3}"))
        .arg("-i")
        .arg(src_path)
        .args(["-t", &format!("{duration:.3}")])
        .args(["-filter_complex", &filter_complex])
        .args(["-map", "[vout]", "-map", "[aout]"])
        .args(["-c:v", encoder]);

    if let Some(kbps) = target_video_kbps {
        let k = format!("{kbps}k");
        let max_k = format!("{}k", (kbps as f64 * 1.15) as u32);
        let buf_k = format!("{}k", kbps * 2);
        match encoder {
            "h264_nvenc" => {
                cmd.args(["-preset", "p4", "-rc", "vbr", "-b:v", &k, "-maxrate", &max_k, "-bufsize", &buf_k]);
            }
            "libx264" => {
                cmd.args(["-preset", "veryfast", "-b:v", &k, "-maxrate", &max_k, "-bufsize", &buf_k]);
            }
            _ => {
                cmd.args(["-b:v", &k, "-maxrate", &max_k, "-bufsize", &buf_k]);
            }
        }
    } else {
        let q = cq.unwrap_or(23).to_string();
        match encoder {
            "h264_nvenc" => {
                cmd.args(["-preset", "p4", "-rc", "vbr", "-cq", &q, "-b:v", "0"]);
            }
            "libx264" => {
                cmd.args(["-preset", "veryfast", "-crf", &q]);
            }
            _ => {
                cmd.args(["-b:v", "8M"]);
            }
        }
    }

    cmd.args([
        "-c:a",
        "aac",
        "-b:a",
        &format!("{audio_kbps}k"),
        "-ac",
        "2",
        "-movflags",
        "+faststart",
    ])
    .arg(out_path);

    let output = cmd
        .output()
        .map_err(|e| format!("Не удалось запустить ffmpeg: {e}"))?;
    if !output.status.success() {
        let err = String::from_utf8_lossy(&output.stderr);
        return Err(format!("Ошибка экспорта ffmpeg: {}", err.trim()));
    }
    Ok(())
}

#[derive(Default)]
struct ProbeInfo {
    duration_sec: f64,
    width: u32,
    height: u32,
    codec: String,
    audio_tracks: u32,
}

fn probe_media(ffmpeg: &Path, path: &Path) -> ProbeInfo {
    let Ok(out) = silent_cmd(ffmpeg)
        .args(["-hide_banner", "-i"])
        .arg(path)
        .output()
    else {
        return ProbeInfo::default();
    };
    let text = String::from_utf8_lossy(&out.stderr);
    let mut info = ProbeInfo::default();

    for line in text.lines() {
        let l = line.trim();
        if let Some(pos) = l.find("Duration: ") {
            let rest = &l[pos + 10..];
            if let Some(end) = rest.find(',') {
                let dur = &rest[..end];
                let parts: Vec<&str> = dur.split(':').collect();
                if parts.len() == 3 {
                    let h: f64 = parts[0].parse().unwrap_or(0.0);
                    let m: f64 = parts[1].parse().unwrap_or(0.0);
                    let s: f64 = parts[2].parse().unwrap_or(0.0);
                    info.duration_sec = h * 3600.0 + m * 60.0 + s;
                }
            }
        }
        if l.starts_with("Stream #") && l.contains("Video:") {
            if let Some(vpos) = l.find("Video: ") {
                let after = &l[vpos + 7..];
                if let Some(codec) = after.split([',', ' ']).next() {
                    info.codec = codec.to_string();
                }
            }
            // Extract WxH token like 2560x1440
            for token in l.split([',', ' ']) {
                if let Some((ws, hs)) = token.split_once('x') {
                    if let (Ok(w), Ok(h)) = (ws.parse::<u32>(), hs.parse::<u32>()) {
                        if w >= 160 && h >= 120 {
                            info.width = w;
                            info.height = h;
                            break;
                        }
                    }
                }
            }
        }
        if l.starts_with("Stream #") && l.contains("Audio:") {
            info.audio_tracks += 1;
        }
    }
    info
}

fn generate_thumbnail(ffmpeg: &Path, src: &Path, dst: &Path, duration_sec: f64) -> Result<(), String> {
    let seek = (duration_sec * 0.15).clamp(0.0, 5.0);
    let status = silent_cmd(ffmpeg)
        .args(["-hide_banner", "-loglevel", "error", "-y", "-ss"])
        .arg(format!("{seek:.2}"))
        .arg("-i")
        .arg(src)
        .args([
            "-frames:v",
            "1",
            "-vf",
            "scale=480:-2:flags=fast_bilinear",
            "-q:v",
            "5",
        ])
        .arg(dst)
        .status()
        .map_err(|e| format!("thumb failed: {e}"))?;
    if !status.success() {
        return Err("thumb generation failed".to_string());
    }
    Ok(())
}

pub fn sanitize_filename(raw: &str) -> String {
    let s: String = raw
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let trimmed = s.trim_matches('_');
    if trimmed.is_empty() {
        "clip".to_string()
    } else {
        trimmed.chars().take(32).collect()
    }
}

/// Tiny loopback HTTP server supporting `Range: bytes=...` and CORS for smooth WebView2 + Web Audio playback.
fn start_range_server(
    routes: Arc<Mutex<HashMap<String, (PathBuf, &'static str)>>>,
    token: String,
) -> u16 {
    let std_listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind media server");
    std_listener.set_nonblocking(true).ok();
    let port = std_listener.local_addr().map(|a| a.port()).unwrap_or(0);

    std::thread::spawn(move || {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("media server runtime");
        rt.block_on(async move {
            let Ok(listener) = TcpListener::from_std(std_listener) else {
                return;
            };
            loop {
                let Ok((mut stream, _)) = listener.accept().await else {
                    continue;
                };
                let routes = routes.clone();
                let token = token.clone();
                tokio::spawn(async move {
                    let mut buf = vec![0u8; 4096];
                    let Ok(n) = stream.read(&mut buf).await else {
                        return;
                    };
                    if n == 0 {
                        return;
                    }
                    let req = String::from_utf8_lossy(&buf[..n]);
                    let mut lines = req.lines();
                    let Some(first) = lines.next() else {
                        return;
                    };
                    let mut parts = first.split_whitespace();
                    let method = parts.next().unwrap_or("");
                    let path = parts.next().unwrap_or("");

                    if method == "OPTIONS" {
                        let resp = "HTTP/1.1 204 No Content\r\nAccess-Control-Allow-Origin: *\r\nAccess-Control-Allow-Methods: GET, HEAD, OPTIONS\r\nAccess-Control-Allow-Headers: Range\r\n\r\n";
                        let _ = stream.write_all(resp.as_bytes()).await;
                        return;
                    }

                    let prefix = format!("/media/{token}/");
                    let Some(key) = path.strip_prefix(&prefix) else {
                        let _ = stream.write_all(b"HTTP/1.1 403 Forbidden\r\n\r\n").await;
                        return;
                    };
                    let clean_key = key.split('?').next().unwrap_or(key);
                    let entry = routes.lock().get(clean_key).cloned();
                    let Some((file_path, mime)) = entry else {
                        let _ = stream.write_all(b"HTTP/1.1 404 Not Found\r\n\r\n").await;
                        return;
                    };

                    let range_header = lines
                        .find(|l| l.to_ascii_lowercase().starts_with("range:"))
                        .and_then(|l| l.split_once(':').map(|(_, v)| v.trim().to_string()));

                    let Ok(mut file) = tokio::fs::File::open(&file_path).await else {
                        let _ = stream.write_all(b"HTTP/1.1 404 Not Found\r\n\r\n").await;
                        return;
                    };
                    let Ok(meta) = file.metadata().await else {
                        return;
                    };
                    let total = meta.len();
                    if total == 0 {
                        let _ = stream.write_all(b"HTTP/1.1 204 No Content\r\n\r\n").await;
                        return;
                    }

                    let (start, end, partial) = if let Some(rh) = range_header {
                        parse_range(&rh, total)
                    } else {
                        (0, total - 1, false)
                    };
                    let content_len = end.saturating_sub(start) + 1;

                    let header = if partial {
                        format!(
                            "HTTP/1.1 206 Partial Content\r\n\
                             Content-Type: {mime}\r\n\
                             Accept-Ranges: bytes\r\n\
                             Content-Range: bytes {start}-{end}/{total}\r\n\
                             Content-Length: {content_len}\r\n\
                             Access-Control-Allow-Origin: *\r\n\
                             Cache-Control: no-store\r\n\r\n"
                        )
                    } else {
                        format!(
                            "HTTP/1.1 200 OK\r\n\
                             Content-Type: {mime}\r\n\
                             Accept-Ranges: bytes\r\n\
                             Content-Length: {content_len}\r\n\
                             Access-Control-Allow-Origin: *\r\n\
                             Cache-Control: no-store\r\n\r\n"
                        )
                    };

                    if stream.write_all(header.as_bytes()).await.is_err() {
                        return;
                    }
                    if method == "HEAD" {
                        return;
                    }

                    if file.seek(std::io::SeekFrom::Start(start)).await.is_err() {
                        return;
                    }
                    let mut remaining = content_len;
                    let mut chunk = vec![0u8; 64 * 1024];
                    while remaining > 0 {
                        let want = (chunk.len() as u64).min(remaining) as usize;
                        match file.read(&mut chunk[..want]).await {
                            Ok(0) => break,
                            Ok(r) => {
                                if stream.write_all(&chunk[..r]).await.is_err() {
                                    break;
                                }
                                remaining -= r as u64;
                            }
                            Err(_) => break,
                        }
                    }
                });
            }
        });
    });

    port
}

fn parse_range(header: &str, total: u64) -> (u64, u64, bool) {
    let Some(spec) = header.strip_prefix("bytes=") else {
        return (0, total - 1, false);
    };
    let part = spec.split(',').next().unwrap_or(spec).trim();
    let Some((a, b)) = part.split_once('-') else {
        return (0, total - 1, false);
    };
    if a.is_empty() {
        let suffix: u64 = b.parse().unwrap_or(0).min(total);
        return (total.saturating_sub(suffix), total - 1, true);
    }
    let start: u64 = a.parse().unwrap_or(0).min(total - 1);
    let end: u64 = if b.is_empty() {
        (start + 4 * 1024 * 1024 - 1).min(total - 1)
    } else {
        b.parse().unwrap_or(total - 1).min(total - 1)
    };
    (start, end.max(start), true)
}
