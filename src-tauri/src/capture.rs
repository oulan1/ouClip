use crate::audio::{start_wasapi_pipe_writer, PipeAudioSession};
use crate::media::MediaStore;
use crate::models::{
    AppConfig, AspectMode, AudioMode, CaptureStatus, ClipKind, ClipMeta, CodecPref,
    OverlayPayload, QualityPreset,
};
use crate::ram_calc::{estimate_ram_usage, resolve_target_dimensions};
use crate::ring_buffer::{Fmp4StreamParser, RamRingBuffer};
use crate::sysinfo::{detect_active_game, detect_monitors};
use chrono::Local;
use futures_util::StreamExt;
use parking_lot::Mutex;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use tauri::{AppHandle, Emitter};
use tokio::io::AsyncWriteExt;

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

/// Checks `%LOCALAPPDATA%\ouClip\bin\ffmpeg.exe`, system PATH, and common WinGet locations.
pub fn locate_ffmpeg(bin_dir: &Path) -> Option<PathBuf> {
    let local = bin_dir.join("ffmpeg.exe");
    if local.exists() {
        return Some(local);
    }

    if let Some(path_var) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path_var) {
            let cand = dir.join("ffmpeg.exe");
            if cand.exists() {
                return Some(cand);
            }
        }
    }

    if let Some(local_app) = dirs::data_local_dir() {
        let winget = local_app.join("Microsoft").join("WinGet").join("Links").join("ffmpeg.exe");
        if winget.exists() {
            return Some(winget);
        }
    }

    None
}

pub fn probe_ffmpeg_version(ffmpeg: &Path) -> Option<String> {
    let out = silent_cmd(ffmpeg).args(["-version"]).output().ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let first = text.lines().next()?;
    let ver = first
        .split_whitespace()
        .nth(2)
        .unwrap_or("unknown")
        .to_string();
    Some(ver)
}

/// Probes encoders listed by ffmpeg and smoke-tests hardware encoders with a 1-frame null run.
pub fn probe_supported_encoders(ffmpeg: &Path) -> Vec<String> {
    let Ok(out) = silent_cmd(ffmpeg)
        .args(["-hide_banner", "-encoders"])
        .output()
    else {
        return vec!["libx264".to_string()];
    };
    let text = String::from_utf8_lossy(&out.stdout);

    let candidates = [
        "av1_nvenc",
        "hevc_nvenc",
        "h264_nvenc",
        "av1_amf",
        "hevc_amf",
        "h264_amf",
        "av1_qsv",
        "hevc_qsv",
        "h264_qsv",
        "libx264",
    ];

    let mut working = Vec::new();
    for enc in candidates {
        if !text.contains(enc) {
            continue;
        }
        if enc == "libx264" {
            working.push(enc.to_string());
            continue;
        }
        // Quick 1-frame synthetic smoke test so broken/unsupported GPU drivers never crash capture.
        let ok = silent_cmd(ffmpeg)
            .args([
                "-hide_banner",
                "-loglevel",
                "error",
                "-f",
                "lavfi",
                "-i",
                "color=c=black:s=256x256:r=30:d=0.1",
                "-frames:v",
                "1",
                "-pix_fmt",
                "nv12",
                "-c:v",
                enc,
                "-f",
                "null",
                "-",
            ])
            .status()
            .map(|s| s.success())
            .unwrap_or(false);
        if ok {
            working.push(enc.to_string());
        }
    }

    if working.is_empty() {
        working.push("libx264".to_string());
    }
    working
}

pub fn pick_encoder(cfg: &AppConfig, supported: &[String]) -> String {
    let order: Vec<&str> = match (&cfg.codec, cfg.compress_lossless) {
        (CodecPref::Av1, _) => vec!["av1_nvenc", "av1_amf", "av1_qsv", "hevc_nvenc", "h264_nvenc", "libx264"],
        (CodecPref::Hevc, _) => vec!["hevc_nvenc", "hevc_amf", "hevc_qsv", "av1_nvenc", "h264_nvenc", "libx264"],
        (CodecPref::H264, _) => vec!["h264_nvenc", "h264_amf", "h264_qsv", "libx264"],
        (CodecPref::Auto, true) => vec![
            "av1_nvenc",
            "hevc_nvenc",
            "h264_nvenc",
            "av1_amf",
            "hevc_amf",
            "h264_amf",
            "av1_qsv",
            "hevc_qsv",
            "h264_qsv",
            "libx264",
        ],
        (CodecPref::Auto, false) => vec![
            "h264_nvenc",
            "hevc_nvenc",
            "av1_nvenc",
            "h264_amf",
            "h264_qsv",
            "libx264",
        ],
    };
    for cand in order {
        if supported.iter().any(|e| e == cand) {
            return cand.to_string();
        }
    }
    "libx264".to_string()
}

/// Downloads official Windows static essentials build of ffmpeg and extracts only `ffmpeg.exe`.
pub async fn download_ffmpeg(app: &AppHandle, bin_dir: &Path) -> Result<PathBuf, String> {
    const URL: &str = "https://www.gyan.dev/ffmpeg/builds/ffmpeg-release-essentials.zip";
    tokio::fs::create_dir_all(bin_dir)
        .await
        .map_err(|e| format!("Failed to create bin dir: {e}"))?;

    let client = reqwest::Client::builder()
        .user_agent("ouClip/1.0")
        .timeout(std::time::Duration::from_secs(600))
        .build()
        .map_err(|e| format!("HTTP client error: {e}"))?;

    let resp = client
        .get(URL)
        .send()
        .await
        .map_err(|e| format!("Не удалось скачать ffmpeg: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("Сервер ffmpeg вернул {}", resp.status()));
    }

    let total = resp.content_length().unwrap_or(0);
    let zip_path = std::env::temp_dir().join("ouclip_ffmpeg_dl.zip");
    let mut file = tokio::fs::File::create(&zip_path)
        .await
        .map_err(|e| format!("Temp file error: {e}"))?;

    let mut received: u64 = 0;
    let mut last_pct: u32 = 0;
    let mut stream = resp.bytes_stream();
    while let Some(chunk) = stream.next().await {
        let bytes = chunk.map_err(|e| format!("Ошибка загрузки ffmpeg: {e}"))?;
        file.write_all(&bytes)
            .await
            .map_err(|e| format!("Ошибка записи ffmpeg: {e}"))?;
        received += bytes.len() as u64;
        if total > 0 {
            let pct = ((received as f64 / total as f64) * 95.0) as u32;
            if pct != last_pct {
                last_pct = pct;
                let _ = app.emit("ffmpeg-progress", pct as f32);
            }
        }
    }
    file.flush().await.ok();
    drop(file);

    let dest = bin_dir.join("ffmpeg.exe");
    let zip_clone = zip_path.clone();
    let dest_clone = dest.clone();

    tokio::task::spawn_blocking(move || -> Result<(), String> {
        let zfile = std::fs::File::open(&zip_clone)
            .map_err(|e| format!("Не удалось открыть архив ffmpeg: {e}"))?;
        let mut archive = zip::ZipArchive::new(zfile)
            .map_err(|e| format!("Повреждённый архив ffmpeg: {e}"))?;

        for i in 0..archive.len() {
            let mut entry = archive.by_index(i).map_err(|e| e.to_string())?;
            let name = entry.name().to_lowercase();
            if name.ends_with("/bin/ffmpeg.exe") || name == "ffmpeg.exe" {
                let mut out = std::fs::File::create(&dest_clone)
                    .map_err(|e| format!("Ошибка извлечения ffmpeg.exe: {e}"))?;
                std::io::copy(&mut entry, &mut out)
                    .map_err(|e| format!("Ошибка копирования ffmpeg.exe: {e}"))?;
                let _ = std::fs::remove_file(&zip_clone);
                return Ok(());
            }
        }
        let _ = std::fs::remove_file(&zip_clone);
        Err("ffmpeg.exe не найден внутри архива".to_string())
    })
    .await
    .map_err(|e| format!("Task join error: {e}"))??;

    let _ = app.emit("ffmpeg-progress", 100.0_f32);
    Ok(dest)
}

struct ManualSession {
    init_bytes: Arc<[u8]>,
    fragments: Vec<Arc<[u8]>>,
    started_at_ms: i64,
    game: String,
    process_name: String,
}

struct RuntimeFlags {
    stop_requested: Arc<AtomicBool>,
    restart_requested: Arc<AtomicBool>,
    worker_running: Arc<AtomicBool>,
    native_fallback: AtomicBool,
    buffer_active: AtomicBool,
    recording_active: AtomicBool,
    ffmpeg_downloading: AtomicBool,
    recording_start_ms: AtomicU64,
    pipe_seq: AtomicU64,
}

pub fn probe_has_libplacebo(ffmpeg: &Path) -> bool {
    silent_cmd(ffmpeg)
        .args(["-hide_banner", "-filters"])
        .output()
        .map(|out| String::from_utf8_lossy(&out.stdout).contains("libplacebo"))
        .unwrap_or(false)
}

pub fn probe_has_opencl(ffmpeg: &Path) -> bool {
    let has_filter = silent_cmd(ffmpeg)
        .args(["-hide_banner", "-filters"])
        .output()
        .map(|out| String::from_utf8_lossy(&out.stdout).contains("program_opencl"))
        .unwrap_or(false);
    if !has_filter {
        return false;
    }
    silent_cmd(ffmpeg)
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-init_hw_device",
            "opencl=ocl:0.0",
            "-f",
            "lavfi",
            "-i",
            "color=s=16x16:d=0.04",
            "-frames:v",
            "1",
            "-f",
            "null",
            "-",
        ])
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

/// Writes an OpenCL fp16 kernel converting Windows linear scRGB (`rgbaf16le`, `CL_UNORM_INT16`
/// packed bits) directly to BT.709/sRGB with opaque `alpha = 1.0h` (0x3C00, cursor-safe).
/// Avoids `libplacebo`'s internal `pl_queue` stalls (700-1200ms freezes) completely.
pub fn write_hdr_opencl_shader(
    shader_dir: &Path,
    sdr_white_scale: f32,
) -> Result<&'static str, String> {
    std::fs::create_dir_all(shader_dir)
        .map_err(|e| format!("Failed to create shader dir: {e}"))?;
    let scale = sdr_white_scale.clamp(1.0, 12.5);
    let inv = 1.0_f32 / scale;
    let cl = format!(
        "inline float h2f(uint h) {{\n\
             uint s = (h >> 15) & 1u;\n\
             uint e = (h >> 10) & 31u;\n\
             uint m = h & 1023u;\n\
             uint f = (e == 0u) ? (s << 31) : (e == 31u ? ((s << 31) | 0x7F800000u | (m << 13)) : ((s << 31) | ((e + 112u) << 23) | (m << 13)));\n\
             return as_float(f);\n\
         }}\n\
         inline uint f2h(float val) {{\n\
             val = clamp(val, 0.0f, 1.0f);\n\
             uint f = as_uint(val);\n\
             int e = (int)((f >> 23) & 0xFFu) - 112;\n\
             if (e <= 0) return 0u;\n\
             if (e >= 31) return 0x3C00u;\n\
             return ((uint)e << 10) | ((f & 0x7FFFFFu) >> 13);\n\
         }}\n\
         inline float tm(float v) {{\n\
             float c = max(v, 0.0f) * {inv:.6}f;\n\
             if (c > 1.0f) c = c / (1.0f + (c - 1.0f) * 0.25f);\n\
             c = clamp(c, 0.0f, 1.0f);\n\
             return clamp(c <= 0.0031308f ? c * 12.92f : 1.055f * native_powr(c, 0.4166667f) - 0.055f, 0.0f, 1.0f);\n\
         }}\n\
         __kernel void scrgb_to_sdr(__write_only image2d_t dst, unsigned int index, __read_only image2d_t src) {{\n\
             const sampler_t smp = CLK_NORMALIZED_COORDS_FALSE | CLK_ADDRESS_CLAMP_TO_EDGE | CLK_FILTER_NEAREST;\n\
             int2 pos = (int2)(get_global_id(0), get_global_id(1));\n\
             float4 c = read_imagef(src, smp, pos);\n\
             float r = tm(h2f((uint)clamp(rint(c.x * 65535.0f), 0.0f, 65535.0f)));\n\
             float g = tm(h2f((uint)clamp(rint(c.y * 65535.0f), 0.0f, 65535.0f)));\n\
             float b = tm(h2f((uint)clamp(rint(c.z * 65535.0f), 0.0f, 65535.0f)));\n\
             write_imagef(dst, pos, (float4)(f2h(r) * (1.0f/65535.0f), f2h(g) * (1.0f/65535.0f), f2h(b) * (1.0f/65535.0f), 15360.0f * (1.0f/65535.0f)));\n\
         }}\n"
    );
    let path = shader_dir.join("ouclip_hdr.cl");
    std::fs::write(&path, cl).map_err(|e| format!("Failed to write OpenCL HDR shader: {e}"))?;
    Ok("ouclip_hdr.cl")
}

/// Writes an mpv-compatible GLSL hook shader for libplacebo that converts Windows linear scRGB
/// (`1.0 = 80 nits`, SDR white = `sdr_white_scale`) to crisp SDR `[0..1]` with gentle highlight rolloff.
/// Uses a bare filename so ffmpeg filter parsing is immune to Windows drive colons and Unicode paths.
pub fn write_hdr_shader(shader_dir: &Path, sdr_white_scale: f32) -> Result<&'static str, String> {
    std::fs::create_dir_all(shader_dir)
        .map_err(|e| format!("Failed to create shader dir: {e}"))?;
    let scale = sdr_white_scale.clamp(1.0, 12.5);
    let inv = 1.0_f32 / scale;
    let glsl = format!(
        "//!HOOK NATIVE\n\
         //!BIND HOOKED\n\
         //!DESC ouClip scRGB HDR to SDR (opaque alpha, cursor-safe)\n\
         vec4 hook() {{\n\
             vec4 col = HOOKED_texOff(0);\n\
             vec3 c = max(col.rgb, vec3(0.0)) * {inv:.6};\n\
             vec3 soft = c / (vec3(1.0) + max(c - vec3(1.0), vec3(0.0)) * 0.25);\n\
             return vec4(clamp(mix(c, soft, step(vec3(1.0), c)), 0.0, 1.0), 1.0);\n\
         }}\n"
    );
    let path = shader_dir.join("ouclip_hdr.hook");
    std::fs::write(&path, glsl).map_err(|e| format!("Failed to write HDR shader: {e}"))?;
    Ok("ouclip_hdr.hook")
}

pub struct CaptureEngine {
    app: AppHandle,
    media: Arc<MediaStore>,
    config: Arc<Mutex<AppConfig>>,
    ffmpeg_path: Mutex<Option<PathBuf>>,
    ffmpeg_version: Mutex<Option<String>>,
    has_libplacebo: Mutex<bool>,
    has_opencl: Mutex<bool>,
    supported_encoders: Mutex<Vec<String>>,
    active_encoder: Mutex<String>,
    last_error: Mutex<Option<String>>,
    ffmpeg_dl_progress: Mutex<f32>,
    ring: Arc<Mutex<RamRingBuffer>>,
    manual: Arc<Mutex<Option<ManualSession>>>,
    native: Arc<crate::native_capture::NativeState>,
    current_mode: Mutex<(u32, u32, u32)>, // (w, h, hz)
    current_hdr: Mutex<(bool, u32)>,       // (hdr_enabled, sdr_white_nits)
    flags: Arc<RuntimeFlags>,
    child: Mutex<Option<Child>>,
    on_state_change: Mutex<Option<Arc<dyn Fn(bool, bool) + Send + Sync>>>,
    total_ram_mb: u64,
    shader_dir: PathBuf,
}

impl CaptureEngine {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        app: AppHandle,
        media: Arc<MediaStore>,
        config: Arc<Mutex<AppConfig>>,
        ffmpeg_path: Option<PathBuf>,
        ffmpeg_version: Option<String>,
        supported_encoders: Vec<String>,
        total_ram_mb: u64,
        shader_dir: PathBuf,
    ) -> Arc<Self> {
        let cfg = config.lock().clone();
        let active_encoder = pick_encoder(&cfg, &supported_encoders);
        let has_lp = ffmpeg_path
            .as_deref()
            .map(probe_has_libplacebo)
            .unwrap_or(false);
        let has_ocl = ffmpeg_path
            .as_deref()
            .map(probe_has_opencl)
            .unwrap_or(false);
        let max_ram = ((total_ram_mb as f64) * 0.25).clamp(256.0, 6144.0) as u64 * 1024 * 1024;
        let ring_spill = if cfg.buffer_mode == crate::models::BufferMode::LowRam {
            Some(media.cache_dir().join("ring"))
        } else {
            None
        };

        let engine = Arc::new(Self {
            app,
            media,
            config,
            ffmpeg_path: Mutex::new(ffmpeg_path),
            ffmpeg_version: Mutex::new(ffmpeg_version),
            has_libplacebo: Mutex::new(has_lp),
            has_opencl: Mutex::new(has_ocl),
            supported_encoders: Mutex::new(supported_encoders),
            active_encoder: Mutex::new(active_encoder),
            last_error: Mutex::new(None),
            ffmpeg_dl_progress: Mutex::new(0.0),
            ring: Arc::new(Mutex::new(RamRingBuffer::new(cfg.buffer_seconds, max_ram))),
            manual: Arc::new(Mutex::new(None)),
            native: Arc::new(crate::native_capture::NativeState::new(
                cfg.buffer_seconds,
                max_ram,
                ring_spill,
            )),
            current_mode: Mutex::new((2560, 1440, 60)),
            current_hdr: Mutex::new((false, 80)),
            flags: Arc::new(RuntimeFlags {
                stop_requested: Arc::new(AtomicBool::new(false)),
                restart_requested: Arc::new(AtomicBool::new(false)),
                worker_running: Arc::new(AtomicBool::new(false)),
                native_fallback: AtomicBool::new(false),
                buffer_active: AtomicBool::new(false),
                recording_active: AtomicBool::new(false),
                ffmpeg_downloading: AtomicBool::new(false),
                recording_start_ms: AtomicU64::new(0),
                pipe_seq: AtomicU64::new(1),
            }),
            child: Mutex::new(None),
            on_state_change: Mutex::new(None),
            total_ram_mb,
            shader_dir,
        });

        // Start DXGI resolution/mode change watcher (e.g., CS2 16:9 <-> 4:3).
        let watcher = engine.clone();
        std::thread::spawn(move || watcher.mode_watch_loop());

        engine
    }

    pub fn set_state_callback(&self, cb: Arc<dyn Fn(bool, bool) + Send + Sync>) {
        *self.on_state_change.lock() = Some(cb);
    }

    pub fn set_ffmpeg(&self, path: PathBuf, version: Option<String>, encoders: Vec<String>) {
        let cfg = self.config.lock().clone();
        let active = pick_encoder(&cfg, &encoders);
        let has_lp = probe_has_libplacebo(&path);
        let has_ocl = probe_has_opencl(&path);
        *self.ffmpeg_path.lock() = Some(path);
        *self.ffmpeg_version.lock() = version;
        *self.has_libplacebo.lock() = has_lp;
        *self.has_opencl.lock() = has_ocl;
        *self.supported_encoders.lock() = encoders;
        *self.active_encoder.lock() = active;
        *self.last_error.lock() = None;
    }

    pub fn ffmpeg_path(&self) -> Option<PathBuf> {
        self.ffmpeg_path.lock().clone()
    }

    pub fn ffmpeg_version(&self) -> Option<String> {
        self.ffmpeg_version.lock().clone()
    }

    pub fn supported_encoders(&self) -> Vec<String> {
        self.supported_encoders.lock().clone()
    }

    pub fn active_encoder(&self) -> String {
        self.active_encoder.lock().clone()
    }

    pub fn set_downloading(&self, active: bool, progress: f32) {
        self.flags.ffmpeg_downloading.store(active, Ordering::SeqCst);
        *self.ffmpeg_dl_progress.lock() = progress;
    }

    pub fn status(&self) -> CaptureStatus {
        let (buf_dur, buf_ram) = if self.native.active.load(Ordering::SeqCst) {
            self.native.video_ring.lock().stats()
        } else {
            self.ring.lock().stats()
        };
        let audio_ram = if self.native.active.load(Ordering::SeqCst) {
            self.native.sys_pcm.lock().ram_bytes() + self.native.mic_pcm.lock().ram_bytes()
        } else {
            0
        };
        let process_ram = crate::sysinfo::detect_process_ram_bytes();
        let (w, h, _hz) = *self.current_mode.lock();
        let cfg = self.config.lock().clone();
        let rec_active = self.flags.recording_active.load(Ordering::SeqCst);
        let rec_elapsed = if rec_active {
            let start = self.flags.recording_start_ms.load(Ordering::SeqCst) as i64;
            let now = Local::now().timestamp_millis();
            ((now - start).max(0) as f64) / 1000.0
        } else {
            0.0
        };
        let (game, _) = detect_active_game();

        CaptureStatus {
            buffer_active: self.flags.buffer_active.load(Ordering::SeqCst),
            recording_active: rec_active,
            recording_elapsed_sec: rec_elapsed,
            buffer_duration_sec: buf_dur,
            buffer_ram_bytes: buf_ram,
            audio_ram_bytes: audio_ram,
            process_ram_bytes: process_ram,
            active_encoder: self.active_encoder.lock().clone(),
            resolution_w: w,
            resolution_h: h,
            fps: cfg.fps,
            ffmpeg_ready: self.ffmpeg_path.lock().is_some(),
            ffmpeg_downloading: self.flags.ffmpeg_downloading.load(Ordering::SeqCst),
            ffmpeg_download_progress: *self.ffmpeg_dl_progress.lock(),
            last_error: self.last_error.lock().clone(),
            active_game: game,
        }
    }

    fn emit_status(&self) {
        let st = self.status();
        let _ = self.app.emit("capture-status", &st);
        if let Some(cb) = self.on_state_change.lock().clone() {
            cb(st.recording_active, st.buffer_active);
        }
    }

    fn emit_overlay(&self, kind: &str, title: &str, subtitle: &str) {
        if !self.config.lock().show_overlay {
            return;
        }
        let payload = OverlayPayload {
            kind: kind.to_string(),
            title: title.to_string(),
            subtitle: subtitle.to_string(),
        };
        let _ = self.app.emit("overlay-notify", payload);
    }

    pub fn apply_config_update(self: &Arc<Self>, old_cfg: &AppConfig, new_cfg: AppConfig) {
        let needs_restart = old_cfg.fps != new_cfg.fps
            || old_cfg.resolution != new_cfg.resolution
            || old_cfg.monitor_index != new_cfg.monitor_index
            || old_cfg.codec != new_cfg.codec
            || old_cfg.compress_lossless != new_cfg.compress_lossless
            || old_cfg.quality_preset != new_cfg.quality_preset
            || old_cfg.manual_bitrate_mbps != new_cfg.manual_bitrate_mbps
            || old_cfg.aspect_mode != new_cfg.aspect_mode
            || old_cfg.audio_mode != new_cfg.audio_mode
            || old_cfg.system_device_id != new_cfg.system_device_id
            || old_cfg.mic_device_id != new_cfg.mic_device_id
            || old_cfg.mic_denoise != new_cfg.mic_denoise
            || old_cfg.buffer_mode != new_cfg.buffer_mode;

        *self.config.lock() = new_cfg.clone();

        let enc = pick_encoder(&new_cfg, &self.supported_encoders.lock());
        *self.active_encoder.lock() = enc;

        let max_ram = ((self.total_ram_mb as f64) * 0.25).clamp(256.0, 6144.0) as u64 * 1024 * 1024;
        let ring_spill = if new_cfg.buffer_mode == crate::models::BufferMode::LowRam {
            Some(self.media.cache_dir().join("ring"))
        } else {
            None
        };
        self.ring.lock().set_limits(new_cfg.buffer_seconds, max_ram);
        self.native.video_ring.lock().set_limits(new_cfg.buffer_seconds, max_ram);
        self.native.video_ring.lock().set_disk_spill(ring_spill);
        self.native.sys_pcm.lock().set_max_seconds(new_cfg.buffer_seconds);
        self.native.mic_pcm.lock().set_max_seconds(new_cfg.buffer_seconds);
        self.native.mic_pcm.lock().set_enabled(new_cfg.audio_mode == AudioMode::SystemAndMic);
        self.flags.native_fallback.store(false, Ordering::SeqCst);

        if needs_restart
            && (self.flags.buffer_active.load(Ordering::SeqCst)
                || self.flags.recording_active.load(Ordering::SeqCst))
        {
            self.restart_pipeline();
        } else {
            self.emit_status();
        }
    }

    pub fn start_buffer(self: &Arc<Self>) {
        if self.flags.buffer_active.load(Ordering::SeqCst) {
            return;
        }
        if self.ffmpeg_path.lock().is_none() {
            *self.last_error.lock() = Some("ffmpeg.exe не найден".to_string());
            self.emit_status();
            return;
        }
        self.flags.buffer_active.store(true, Ordering::SeqCst);
        self.flags.stop_requested.store(false, Ordering::SeqCst);
        *self.last_error.lock() = None;
        self.spawn_worker_if_needed();
        self.emit_status();
    }

    pub fn stop_buffer(&self) {
        self.flags.buffer_active.store(false, Ordering::SeqCst);
        if !self.flags.recording_active.load(Ordering::SeqCst) {
            self.flags.stop_requested.store(true, Ordering::SeqCst);
            self.kill_child();
        }
        self.emit_status();
    }

    pub fn toggle_buffer(self: &Arc<Self>) -> bool {
        if self.flags.buffer_active.load(Ordering::SeqCst) {
            self.stop_buffer();
            self.emit_overlay("buffer", "Буфер приостановлен", "Нажми Alt+F8 чтобы включить");
            false
        } else {
            self.start_buffer();
            self.emit_overlay("buffer", "Откат активен", "Мгновенный повтор включён");
            true
        }
    }

    pub fn toggle_manual_recording(self: &Arc<Self>) -> bool {
        if self.flags.recording_active.load(Ordering::SeqCst) {
            self.stop_manual_recording();
            false
        } else {
            self.start_manual_recording();
            true
        }
    }

    pub fn start_manual_recording(self: &Arc<Self>) {
        if self.flags.recording_active.load(Ordering::SeqCst) {
            return;
        }
        if self.ffmpeg_path.lock().is_none() {
            *self.last_error.lock() = Some("ffmpeg.exe не найден".to_string());
            self.emit_status();
            return;
        }
        let (game, proc_name) = detect_active_game();
        let now_ms = Local::now().timestamp_millis();
        self.flags.recording_start_ms.store(now_ms as u64, Ordering::SeqCst);
        self.flags.recording_active.store(true, Ordering::SeqCst);
        self.flags.stop_requested.store(false, Ordering::SeqCst);

        // Copy current init segment immediately if the replay buffer is already running;
        // otherwise `capture_loop` populates it when the new ffmpeg session emits `moov`.
        let existing_init = self
            .ring
            .lock()
            .current_init()
            .unwrap_or_else(|| Arc::from(Vec::new()));

        *self.manual.lock() = Some(ManualSession {
            init_bytes: existing_init,
            fragments: Vec::new(),
            started_at_ms: now_ms,
            game: game.clone(),
            process_name: proc_name.clone(),
        });
        let (nc, nw, nh, nf) = self.native.video_ring.lock().stream_info();
        *self.native.manual.lock() = Some(crate::native_capture::NativeManualSession {
            codec: nc,
            width: nw,
            height: nh,
            fps: nf,
            start_ts_ms: now_ms,
            bytes: Vec::new(),
            metas: Vec::new(),
            game: game.clone(),
            process_name: proc_name,
        });

        self.spawn_worker_if_needed();
        self.emit_overlay("rec_start", "Запись начата", &game);
        self.emit_status();
    }

    pub fn stop_manual_recording(self: &Arc<Self>) {
        if !self.flags.recording_active.load(Ordering::SeqCst) {
            return;
        }
        self.flags.recording_active.store(false, Ordering::SeqCst);
        let native_sess = self.native.manual.lock().take();
        let session = self.manual.lock().take();
        let keep_running = self.flags.buffer_active.load(Ordering::SeqCst);
        if !keep_running {
            self.flags.stop_requested.store(true, Ordering::SeqCst);
            self.kill_child();
        }
        self.emit_status();

        if let Some(ns) = native_sess {
            if !ns.metas.is_empty() {
                let end_ms = Local::now().timestamp_millis();
                let elapsed = ((end_ms - ns.start_ts_ms).max(1000) as f64) / 1000.0;
                let with_mic = self.config.lock().audio_mode == AudioMode::SystemAndMic;
                let sys_pcm = self.native.sys_pcm.lock().snapshot_range(ns.start_ts_ms, end_ms);
                let mic_pcm = if with_mic {
                    Some(self.native.mic_pcm.lock().snapshot_range(ns.start_ts_ms, end_ms))
                } else {
                    None
                };
                let engine = self.clone();
                std::thread::spawn(move || {
                    match engine.finalize_native_mp4(
                        ns.codec,
                        ns.width,
                        ns.height,
                        ns.fps,
                        ns.bytes,
                        ns.metas,
                        sys_pcm,
                        mic_pcm,
                        ClipKind::Manual,
                        ns.game,
                        ns.process_name,
                        elapsed,
                    ) {
                        Ok(meta) => {
                            engine.emit_overlay(
                                "rec_saved",
                                "Запись сохранена",
                                &format_dur(meta.duration_sec),
                            );
                            let _ = engine.app.emit("clip-saved", &meta);
                        }
                        Err(e) => {
                            let _ = engine.app.emit("app-toast", format!("Ошибка сохранения записи: {e}"));
                        }
                    }
                });
                return;
            }
        }

        if let Some(sess) = session {
            if sess.init_bytes.is_empty() || sess.fragments.is_empty() {
                self.emit_overlay("info", "Запись отменена", "Недостаточно кадров");
                return;
            }
            let elapsed = ((Local::now().timestamp_millis() - sess.started_at_ms).max(1000) as f64) / 1000.0;
            let engine = self.clone();
            std::thread::spawn(move || {
                match engine.finalize_mp4(
                    sess.init_bytes,
                    sess.fragments,
                    ClipKind::Manual,
                    sess.game,
                    sess.process_name,
                    elapsed,
                ) {
                    Ok(meta) => {
                        engine.emit_overlay(
                            "rec_saved",
                            "Запись сохранена",
                            &format_dur(meta.duration_sec),
                        );
                        let _ = engine.app.emit("clip-saved", &meta);
                    }
                    Err(e) => {
                        let _ = engine.app.emit("app-toast", format!("Ошибка сохранения записи: {e}"));
                    }
                }
            });
        }
    }

    pub fn save_replay(self: &Arc<Self>) {
        let cfg = self.config.lock().clone();
        let now_ms = Local::now().timestamp_millis();

        if self.native.active.load(Ordering::SeqCst) {
            let snap = self.native.video_ring.lock().snapshot_replay(
                now_ms,
                cfg.buffer_seconds,
                cfg.no_duplicate_replay,
            );
            let Some(snapshot) = snap else {
                self.emit_overlay("info", "Буфер пока пуст", "Подожди пару секунд");
                return;
            };
            if snapshot.skipped_as_duplicate {
                self.emit_overlay("info", "Дубль пропущен", "Прошло меньше 2 сек с прошлого отката");
                return;
            }
            let with_mic = cfg.audio_mode == AudioMode::SystemAndMic;
            let sys_pcm = self
                .native
                .sys_pcm
                .lock()
                .snapshot_range(snapshot.start_ts_ms, snapshot.end_ts_ms);
            let mic_pcm = if with_mic {
                Some(
                    self.native
                        .mic_pcm
                        .lock()
                        .snapshot_range(snapshot.start_ts_ms, snapshot.end_ts_ms),
                )
            } else {
                None
            };
            let (game, proc_name) = detect_active_game();
            let engine = self.clone();
            std::thread::spawn(move || {
                match engine.finalize_native_mp4(
                    snapshot.codec,
                    snapshot.width,
                    snapshot.height,
                    snapshot.fps,
                    snapshot.bytes,
                    snapshot.metas,
                    sys_pcm,
                    mic_pcm,
                    ClipKind::Replay,
                    game,
                    proc_name,
                    snapshot.duration_sec,
                ) {
                    Ok(meta) => {
                        engine.emit_overlay(
                            "replay_saved",
                            "Откат сохранён",
                            &format_dur(meta.duration_sec),
                        );
                        let _ = engine.app.emit("clip-saved", &meta);
                    }
                    Err(e) => {
                        let _ = engine.app.emit("app-toast", format!("Ошибка сохранения отката: {e}"));
                    }
                }
            });
            return;
        }

        let snap = self
            .ring
            .lock()
            .snapshot_replay(now_ms, cfg.buffer_seconds, cfg.no_duplicate_replay);

        let Some(snapshot) = snap else {
            self.emit_overlay("info", "Буфер пока пуст", "Подожди пару секунд");
            return;
        };

        if snapshot.skipped_as_duplicate {
            self.emit_overlay("info", "Дубль пропущен", "Прошло меньше 2 сек с прошлого отката");
            return;
        }

        let (game, proc_name) = detect_active_game();
        let engine = self.clone();
        // Run remux in a detached background thread so capture loop never blocks.
        std::thread::spawn(move || {
            match engine.finalize_mp4(
                snapshot.init_bytes,
                snapshot.fragments,
                ClipKind::Replay,
                game,
                proc_name,
                snapshot.duration_sec,
            ) {
                Ok(meta) => {
                    engine.emit_overlay(
                        "replay_saved",
                        "Откат сохранён",
                        &format_dur(meta.duration_sec),
                    );
                    let _ = engine.app.emit("clip-saved", &meta);
                }
                Err(e) => {
                    let _ = engine.app.emit("app-toast", format!("Ошибка сохранения отката: {e}"));
                }
            }
        });
    }

    fn finalize_mp4(
        &self,
        init_bytes: Arc<[u8]>,
        fragments: Vec<Arc<[u8]>>,
        kind: ClipKind,
        game: String,
        process_name: String,
        fallback_dur: f64,
    ) -> Result<ClipMeta, String> {
        let ffmpeg = self
            .ffmpeg_path
            .lock()
            .clone()
            .ok_or_else(|| "ffmpeg.exe не найден".to_string())?;
        let clips_dir = self.media.clips_dir();
        std::fs::create_dir_all(&clips_dir)
            .map_err(|e| format!("Не удалось создать папку клипов: {e}"))?;

        let prefix = match kind {
            ClipKind::Replay => "replay",
            ClipKind::Manual => "rec",
        };
        let filename = format!(
            "ouClip_{}_{}_{}.mp4",
            prefix,
            crate::media::sanitize_filename(&game),
            Local::now().format("%Y%m%d_%H%M%S")
        );
        let out_path = clips_dir.join(&filename);
        let tmp_path = clips_dir.join(format!("{filename}.tmp.mp4"));

        // Remux fMP4 fragments cleanly into a faststart seekable MP4 without re-encoding.
        let mut child = silent_cmd(&ffmpeg)
            .args([
                "-hide_banner",
                "-loglevel",
                "error",
                "-y",
                "-f",
                "mp4",
                "-fflags",
                "+genpts",
                "-i",
                "pipe:0",
                "-map",
                "0",
                "-c",
                "copy",
                "-movflags",
                "+faststart",
            ])
            .arg(&tmp_path)
            .stdin(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("ffmpeg remux spawn error: {e}"))?;

        if let Some(mut stdin) = child.stdin.take() {
            let _ = stdin.write_all(&init_bytes);
            for frag in &fragments {
                if stdin.write_all(frag).is_err() {
                    break;
                }
            }
            let _ = stdin.flush();
            drop(stdin);
        }

        let output = child
            .wait_with_output()
            .map_err(|e| format!("ffmpeg remux wait error: {e}"))?;
        if !output.status.success() || !tmp_path.exists() {
            let err = String::from_utf8_lossy(&output.stderr);
            let _ = std::fs::remove_file(&tmp_path);
            return Err(format!("ffmpeg remux error: {}", err.trim()));
        }

        std::fs::rename(&tmp_path, &out_path)
            .map_err(|e| format!("Не удалось переименовать файл: {e}"))?;

        let cfg = self.config.lock().clone();
        let meta = self.media.register_saved_clip(
            &ffmpeg,
            filename,
            kind,
            game,
            process_name,
            fallback_dur,
            cfg.default_system_volume,
            cfg.default_mic_volume,
        )?;

        if cfg.auto_cleanup {
            let _ = self.media.enforce_storage_limit(cfg.max_storage_gb);
        }

        Ok(meta)
    }

    #[allow(clippy::too_many_arguments)]
    fn finalize_native_mp4(
        &self,
        codec: crate::native_capture::NativeCodec,
        width: u32,
        height: u32,
        fps: u32,
        bytes: Vec<u8>,
        metas: Vec<crate::native_capture::PacketMeta>,
        sys_pcm: Vec<u8>,
        mic_pcm: Option<Vec<u8>>,
        kind: ClipKind,
        game: String,
        process_name: String,
        fallback_dur: f64,
    ) -> Result<ClipMeta, String> {
        let ffmpeg = self
            .ffmpeg_path
            .lock()
            .clone()
            .ok_or_else(|| "ffmpeg.exe не найден".to_string())?;
        let clips_dir = self.media.clips_dir();
        std::fs::create_dir_all(&clips_dir)
            .map_err(|e| format!("Не удалось создать папку клипов: {e}"))?;

        let prefix = match kind {
            ClipKind::Replay => "replay",
            ClipKind::Manual => "rec",
        };
        let filename = format!(
            "ouClip_{}_{}_{}.mp4",
            prefix,
            crate::media::sanitize_filename(&game),
            Local::now().format("%Y%m%d_%H%M%S")
        );
        let out_path = clips_dir.join(&filename);
        let tmp_path = clips_dir.join(format!("{filename}.tmp.mp4"));
        let cfg = self.config.lock().clone();

        crate::native_capture::mux_native_to_mp4(
            &ffmpeg,
            &self.media.cache_dir(),
            &cfg,
            codec,
            width,
            height,
            fps,
            &bytes,
            &metas,
            &sys_pcm,
            mic_pcm.as_deref(),
            &tmp_path,
        )?;

        std::fs::rename(&tmp_path, &out_path)
            .map_err(|e| format!("Не удалось переименовать файл: {e}"))?;

        let meta = self.media.register_saved_clip(
            &ffmpeg,
            filename,
            kind,
            game,
            process_name,
            fallback_dur,
            cfg.default_system_volume,
            cfg.default_mic_volume,
        )?;

        if cfg.auto_cleanup {
            let _ = self.media.enforce_storage_limit(cfg.max_storage_gb);
        }

        Ok(meta)
    }

    pub fn restart_pipeline(self: &Arc<Self>) {
        self.flags.restart_requested.store(true, Ordering::SeqCst);
        self.kill_child();
    }

    fn kill_child(&self) {
        if let Some(mut child) = self.child.lock().take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }

    fn spawn_worker_if_needed(self: &Arc<Self>) {
        if self.flags.worker_running.swap(true, Ordering::SeqCst) {
            return;
        }
        let engine = self.clone();
        std::thread::spawn(move || {
            struct WorkerGuard(Arc<AtomicBool>);
            impl Drop for WorkerGuard {
                fn drop(&mut self) {
                    self.0.store(false, Ordering::SeqCst);
                }
            }
            let _guard = WorkerGuard(engine.flags.worker_running.clone());
            engine.capture_loop();
        });
    }

    fn mode_watch_loop(self: Arc<Self>) {
        loop {
            std::thread::sleep(std::time::Duration::from_millis(350));
            let active = self.flags.buffer_active.load(Ordering::SeqCst)
                || self.flags.recording_active.load(Ordering::SeqCst);
            if !active {
                continue;
            }
            let monitors = detect_monitors();
            let idx = self.config.lock().monitor_index as usize;
            let mon = monitors.get(idx).or_else(|| monitors.first());
            if let Some(m) = mon {
                let next_mode = (m.width, m.height, m.refresh_hz);
                let next_hdr = (m.hdr_enabled, m.sdr_white_nits);
                let prev_mode = *self.current_mode.lock();
                let prev_hdr = *self.current_hdr.lock();
                if prev_mode != next_mode || prev_hdr != next_hdr {
                    *self.current_mode.lock() = next_mode;
                    *self.current_hdr.lock() = next_hdr;
                    // Mode or HDR state switch detected (e.g., 16:9 <-> 4:3 or Win+Alt+B): restart cleanly.
                    std::thread::sleep(std::time::Duration::from_millis(200));
                    self.restart_pipeline();
                }
            }
        }
    }

    fn capture_loop(self: Arc<Self>) {
        loop {
            if self.flags.stop_requested.load(Ordering::SeqCst) {
                break;
            }
            let want_active = self.flags.buffer_active.load(Ordering::SeqCst)
                || self.flags.recording_active.load(Ordering::SeqCst);
            if !want_active {
                break;
            }

            self.flags.restart_requested.store(false, Ordering::SeqCst);
            let Some(ffmpeg) = self.ffmpeg_path.lock().clone() else {
                *self.last_error.lock() = Some("ffmpeg.exe не найден".to_string());
                self.emit_status();
                break;
            };

            let cfg = self.config.lock().clone();
            let monitors = detect_monitors();
            let mon = monitors
                .get(cfg.monitor_index as usize)
                .or_else(|| monitors.first())
                .cloned();
            let Some(mon) = mon else {
                std::thread::sleep(std::time::Duration::from_millis(500));
                continue;
            };
            *self.current_mode.lock() = (mon.width, mon.height, mon.refresh_hz);
            *self.current_hdr.lock() = (mon.hdr_enabled, mon.sdr_white_nits);

            // Primary path: native zero-copy DXGI + D3D11 HLSL (HDR/SDR -> NV12) + Media Foundation HW MFT.
            // Uses ~0.5-1.5% CPU, no running ffmpeg.exe process, true 120-240 FPS even with HDR ON.
            #[cfg(windows)]
            if !self.flags.native_fallback.load(Ordering::SeqCst) {
                let engine_ref = self.clone();
                let res = crate::native_capture::run_native_session(
                    &cfg,
                    mon.index,
                    mon.sdr_white_nits,
                    self.total_ram_mb,
                    &self.native,
                    &self.flags.stop_requested,
                    &self.flags.restart_requested,
                    move |enc_label| {
                        *engine_ref.active_encoder.lock() = enc_label;
                        *engine_ref.last_error.lock() = None;
                        let (nc, nw, nh, nf) = engine_ref.native.video_ring.lock().stream_info();
                        if let Some(m) = engine_ref.native.manual.lock().as_mut() {
                            if m.metas.is_empty() {
                                m.codec = nc;
                                m.width = nw;
                                m.height = nh;
                                m.fps = nf;
                            }
                        }
                        engine_ref.emit_status();
                    },
                );
                match res {
                    Ok(()) => {
                        if self.flags.stop_requested.load(Ordering::SeqCst) {
                            break;
                        }
                        if self.flags.restart_requested.load(Ordering::SeqCst) {
                            std::thread::sleep(std::time::Duration::from_millis(120));
                            continue;
                        }
                        // Unexpected exit (e.g. mode/HDR switch) — retry native cleanly.
                        std::thread::sleep(std::time::Duration::from_millis(250));
                        continue;
                    }
                    Err(err) => {
                        eprintln!("[ouClip] Native DXGI/MFT unavailable ({err}), using ffmpeg fallback");
                        self.native.active.store(false, Ordering::SeqCst);
                        self.flags.native_fallback.store(true, Ordering::SeqCst);
                    }
                }
            }

            let has_lp = *self.has_libplacebo.lock();
            let has_ocl = *self.has_opencl.lock();
            let hdr_backend = if mon.hdr_enabled {
                let scale = (mon.sdr_white_nits as f32 / 80.0).clamp(1.0, 12.5);
                if has_ocl {
                    if let Ok(f) = write_hdr_opencl_shader(&self.shader_dir, scale) {
                        HdrBackend::OpenCl(f)
                    } else if has_lp {
                        write_hdr_shader(&self.shader_dir, scale)
                            .map(HdrBackend::Libplacebo)
                            .unwrap_or(HdrBackend::Zscale)
                    } else {
                        HdrBackend::Zscale
                    }
                } else if has_lp {
                    write_hdr_shader(&self.shader_dir, scale)
                        .map(HdrBackend::Libplacebo)
                        .unwrap_or(HdrBackend::Zscale)
                } else {
                    HdrBackend::Zscale
                }
            } else {
                HdrBackend::Zscale
            };

            let encoder = pick_encoder(&cfg, &self.supported_encoders.lock());
            *self.active_encoder.lock() = encoder.clone();

            let seq = self.flags.pipe_seq.fetch_add(1, Ordering::SeqCst);
            let pid = std::process::id();
            let sys_pipe_name = format!(r"\\.\pipe\ouclip_sys_{pid}_{seq}");
            let mic_pipe_name = format!(r"\\.\pipe\ouclip_mic_{pid}_{seq}");
            let with_mic = cfg.audio_mode == AudioMode::SystemAndMic;

            let mut audio_sessions: Vec<PipeAudioSession> = Vec::new();
            audio_sessions.push(start_wasapi_pipe_writer(
                sys_pipe_name.clone(),
                true,
                cfg.system_device_id.clone(),
            ));
            if with_mic {
                audio_sessions.push(start_wasapi_pipe_writer(
                    mic_pipe_name.clone(),
                    false,
                    cfg.mic_device_id.clone(),
                ));
            }
            // Brief wait so named pipes are created before ffmpeg opens them.
            std::thread::sleep(std::time::Duration::from_millis(80));

            let args = build_capture_args(
                &cfg,
                mon.index,
                mon.width,
                mon.height,
                mon.hdr_enabled,
                mon.sdr_white_nits,
                hdr_backend,
                &encoder,
                &sys_pipe_name,
                if with_mic { Some(&mic_pipe_name) } else { None },
            );

            let mut cmd = silent_cmd(&ffmpeg);
            if matches!(hdr_backend, HdrBackend::OpenCl(_) | HdrBackend::Libplacebo(_)) {
                cmd.current_dir(&self.shader_dir);
            }
            let spawned = cmd
                .args(&args)
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn();

            let mut child = match spawned {
                Ok(c) => c,
                Err(e) => {
                    *self.last_error.lock() = Some(format!("Ошибка запуска захвата: {e}"));
                    for s in audio_sessions {
                        s.stop();
                    }
                    self.emit_status();
                    std::thread::sleep(std::time::Duration::from_secs(2));
                    continue;
                }
            };

            let stdout = child.stdout.take();
            let stderr = child.stderr.take();
            *self.child.lock() = Some(child);
            *self.last_error.lock() = None;
            self.emit_status();

            // Drain stderr so pipe never fills and capture last message for diagnostics.
            let stderr_buf = Arc::new(Mutex::new(String::new()));
            let stderr_clone = stderr_buf.clone();
            let stderr_thread = stderr.map(|mut err| {
                std::thread::spawn(move || {
                    let mut tmp = [0u8; 2048];
                    loop {
                        match err.read(&mut tmp) {
                            Ok(0) | Err(_) => break,
                            Ok(n) => {
                                let text = String::from_utf8_lossy(&tmp[..n]);
                                let mut s = stderr_clone.lock();
                                s.push_str(&text);
                                if s.len() > 2048 {
                                    let drain_to = s.len() - 1024;
                                    s.drain(0..drain_to);
                                }
                            }
                        }
                    }
                })
            });

            if let Some(mut out) = stdout {
                let mut parser = Fmp4StreamParser::new();
                let mut init_accum = Vec::<u8>::new();
                let mut init_done = false;
                let mut pending_moof: Option<Vec<u8>> = None;
                let mut read_buf = vec![0u8; 64 * 1024];

                loop {
                    match out.read(&mut read_buf) {
                        Ok(0) | Err(_) => break,
                        Ok(n) => {
                            let boxes = parser.push(&read_buf[..n]);
                            for bx in boxes {
                                match &bx.kind {
                                    b"ftyp" | b"moov" => {
                                        if !init_done {
                                            init_accum.extend_from_slice(&bx.bytes);
                                            if &bx.kind == b"moov" {
                                                init_done = true;
                                                let init_arc = self
                                                    .ring
                                                    .lock()
                                                    .start_epoch(std::mem::take(&mut init_accum));
                                                if let Some(m) = self.manual.lock().as_mut() {
                                                    if m.init_bytes.is_empty() {
                                                        m.init_bytes = init_arc;
                                                    }
                                                }
                                            }
                                        }
                                    }
                                    b"moof" => {
                                        pending_moof = Some(bx.bytes);
                                    }
                                    b"mdat" => {
                                        if let Some(mut moof) = pending_moof.take() {
                                            moof.extend_from_slice(&bx.bytes);
                                            let now_ms = Local::now().timestamp_millis();
                                            let (pushed, cur_init) = {
                                                let mut rb = self.ring.lock();
                                                (rb.push_fragment(moof, now_ms), rb.current_init())
                                            };
                                            if let Some(frag) = pushed {
                                                if let Some(m) = self.manual.lock().as_mut() {
                                                    if m.init_bytes.is_empty() {
                                                        if let Some(init) = cur_init {
                                                            m.init_bytes = init;
                                                        }
                                                    }
                                                    if !m.init_bytes.is_empty() {
                                                        m.fragments.push(frag.bytes);
                                                    }
                                                }
                                            }
                                        }
                                    }
                                    _ => {}
                                }
                            }
                        }
                    }
                }
            }

            // Stop audio writers and collect child process.
            for s in audio_sessions {
                s.stop();
            }
            self.kill_child();
            if let Some(th) = stderr_thread {
                let _ = th.join();
            }

            if self.flags.stop_requested.load(Ordering::SeqCst) {
                break;
            }

            if self.flags.restart_requested.load(Ordering::SeqCst) {
                // Clean restart requested by config or resolution change.
                std::thread::sleep(std::time::Duration::from_millis(120));
                continue;
            }

            // Unexpected exit (e.g. DXGI_ERROR_ACCESS_LOST during fullscreen game Alt+Tab / 4:3 switch).
            let err_txt = stderr_buf.lock().trim().to_string();
            if !err_txt.is_empty() {
                *self.last_error.lock() = Some(format!(
                    "Перезапуск захвата: {}",
                    err_txt.lines().last().unwrap_or("DXGI mode change")
                ));
            }
            self.emit_status();
            std::thread::sleep(std::time::Duration::from_millis(350));
        }

        self.emit_status();
    }
}

#[derive(Clone, Copy)]
enum HdrBackend<'a> {
    OpenCl(&'a str),
    Libplacebo(&'a str),
    Zscale,
}

#[allow(clippy::too_many_arguments)]
fn build_capture_args(
    cfg: &AppConfig,
    monitor_index: u32,
    mon_w: u32,
    mon_h: u32,
    hdr_enabled: bool,
    sdr_white_nits: u32,
    hdr_backend: HdrBackend<'_>,
    encoder: &str,
    sys_pipe: &str,
    mic_pipe: Option<&str>,
) -> Vec<String> {
    let fps = cfg.fps.clamp(15, 240);
    let (target_w, target_h) = resolve_target_dimensions(mon_w, mon_h, &cfg.resolution);
    let is_non_16x9 = (mon_w as f64 / mon_h.max(1) as f64) < 1.6;

    // When 4:3 stretched is selected, target is normalized to clean 16:9 with setsar=1:1.
    let (out_w, out_h, needs_scale) = if cfg.aspect_mode == AspectMode::Stretch16x9 && is_non_16x9 {
        let base_h = match cfg.resolution {
            crate::models::ResolutionPref::P720 => 720,
            crate::models::ResolutionPref::P1080 => 1080,
            crate::models::ResolutionPref::P1440 => 1440,
            crate::models::ResolutionPref::Native => mon_h.max(720),
        };
        let stretch_w = (((base_h as f64) * 16.0 / 9.0).round() as u32) & !1;
        let stretch_h = base_h & !1;
        (stretch_w, stretch_h, true)
    } else {
        (target_w, target_h, target_w != mon_w || target_h != mon_h)
    };

    let ddagrab_input = if hdr_enabled {
        format!("ddagrab=output_idx={monitor_index}:framerate={fps}:dup_frames=1:output_fmt=16bit")
    } else {
        format!("ddagrab=output_idx={monitor_index}:framerate={fps}:dup_frames=1")
    };

    let vf = if hdr_enabled {
        match hdr_backend {
            HdrBackend::OpenCl(cl_file) => {
                // Fast OpenCL fp16 scRGB -> sRGB kernel with opaque alpha=1.0h (no libplacebo pl_queue stalls).
                let scale_prefix = if needs_scale {
                    format!("{out_w}:{out_h}:")
                } else {
                    String::new()
                };
                format!(
                    "hwdownload,format=rgbaf16le,hwupload=derive_device=opencl,program_opencl=source={cl_file}:kernel=scrgb_to_sdr,hwdownload,format=rgbaf16le,scale={scale_prefix}flags=neighbor,format=nv12,setsar=1:1"
                )
            }
            HdrBackend::Libplacebo(shader) => {
                // Fallback when OpenCL is unavailable: pass rgbaf16le directly into libplacebo.
                let size_opt = if needs_scale {
                    format!(":w={out_w}:h={out_h}")
                } else {
                    String::new()
                };
                format!(
                    "hwdownload,format=rgbaf16le,libplacebo=custom_shader_path={shader}:tonemapping=clip:peak_detect=0:dithering=none:upscaler=bilinear:downscaler=bilinear{size_opt}:colorspace=bt709:color_primaries=bt709:color_trc=bt709:range=tv:format=nv12,setsar=1:1"
                )
            }
            HdrBackend::Zscale => {
                let npl = sdr_white_nits.clamp(80, 1000);
                let scale_part = if needs_scale {
                    format!(",scale={out_w}:{out_h}:flags=fast_bilinear")
                } else {
                    String::new()
                };
                format!(
                    "hwdownload,format=rgbaf16le,format=gbrpf32le,zscale=t=linear:npl={npl},tonemap=hable:desat=0,zscale=t=bt709:m=bt709:r=tv{scale_part},setsar=1:1,format=nv12"
                )
            }
        }
    } else if needs_scale {
        format!("hwdownload,format=bgra,scale={out_w}:{out_h}:flags=fast_bilinear,setsar=1:1,format=nv12")
    } else {
        "setsar=1:1".to_string()
    };

    let mut args = vec![
        "-hide_banner".to_string(),
        "-loglevel".to_string(),
        "warning".to_string(),
    ];
    if hdr_enabled && matches!(hdr_backend, HdrBackend::OpenCl(_)) {
        args.extend(["-init_hw_device".to_string(), "opencl=ocl:0.0".to_string()]);
    }
    args.extend([
        "-f".to_string(),
        "lavfi".to_string(),
        "-i".to_string(),
        ddagrab_input,
        // Track 0: System loopback raw PCM (disable probing/buffering so ddagrab never stalls for 4.3s blocks!)
        "-probesize".to_string(),
        "32".to_string(),
        "-analyzeduration".to_string(),
        "0".to_string(),
        "-fflags".to_string(),
        "+nobuffer".to_string(),
        "-thread_queue_size".to_string(),
        "4096".to_string(),
        "-f".to_string(),
        "f32le".to_string(),
        "-ar".to_string(),
        "48000".to_string(),
        "-ac".to_string(),
        "2".to_string(),
        "-i".to_string(),
        sys_pipe.to_string(),
    ]);

    if let Some(mp) = mic_pipe {
        args.extend([
            "-probesize".to_string(),
            "32".to_string(),
            "-analyzeduration".to_string(),
            "0".to_string(),
            "-fflags".to_string(),
            "+nobuffer".to_string(),
            "-thread_queue_size".to_string(),
            "4096".to_string(),
            "-f".to_string(),
            "f32le".to_string(),
            "-ar".to_string(),
            "48000".to_string(),
            "-ac".to_string(),
            "2".to_string(),
            "-i".to_string(),
            mp.to_string(),
        ]);
    }

    let filter_threads = std::thread::available_parallelism()
        .map(|n| n.get().clamp(4, 16))
        .unwrap_or(8)
        .to_string();
    args.extend([
        "-filter_threads".to_string(),
        filter_threads,
        "-vf".to_string(),
        vf,
        "-fps_mode".to_string(),
        "cfr".to_string(),
        "-r".to_string(),
        fps.to_string(),
        "-map".to_string(),
        "0:v:0".to_string(),
        "-map".to_string(),
        "1:a:0".to_string(),
    ]);

    if mic_pipe.is_some() {
        args.extend(["-map".to_string(), "2:a:0".to_string()]);
    }

    // Video encoder parameters (1-second IDR GOP for crisp instant replay slicing).
    let gop = fps.to_string();
    args.extend(["-c:v".to_string(), encoder.to_string(), "-g".to_string(), gop]);

    let cq = match cfg.quality_preset {
        QualityPreset::High => 21,
        QualityPreset::Balanced => 24,
        QualityPreset::Compact => 28,
        QualityPreset::Custom => 24,
    };

    match encoder {
        "av1_nvenc" | "hevc_nvenc" | "h264_nvenc" => {
            let preset = if fps >= 120 { "p1" } else { "p2" };
            args.extend([
                "-bf".to_string(),
                "0".to_string(),
                "-forced-idr".to_string(),
                "1".to_string(),
                "-zerolatency".to_string(),
                "1".to_string(),
                "-preset".to_string(),
                preset.to_string(),
            ]);
            if matches!(cfg.quality_preset, QualityPreset::Custom) {
                let kbps = cfg.manual_bitrate_mbps.clamp(2, 200) * 1000;
                args.extend([
                    "-rc".to_string(),
                    "vbr".to_string(),
                    "-b:v".to_string(),
                    format!("{kbps}k"),
                    "-maxrate".to_string(),
                    format!("{}k", (kbps as f64 * 1.2) as u32),
                    "-bufsize".to_string(),
                    format!("{}k", kbps * 2),
                ]);
            } else {
                args.extend([
                    "-rc".to_string(),
                    "vbr".to_string(),
                    "-cq".to_string(),
                    cq.to_string(),
                    "-b:v".to_string(),
                    "0".to_string(),
                ]);
            }
        }
        "libx264" => {
            args.extend([
                "-preset".to_string(),
                "ultrafast".to_string(),
                "-tune".to_string(),
                "zerolatency".to_string(),
                "-crf".to_string(),
                cq.to_string(),
            ]);
        }
        "av1_amf" | "hevc_amf" | "h264_amf" => {
            let est = estimate_ram_usage(cfg, mon_w, mon_h, 16384);
            let kbps = ((est.effective_mbps * 1000.0) as u32).clamp(2500, 60000);
            args.extend([
                "-usage".to_string(),
                "ultralowlatency".to_string(),
                "-quality".to_string(),
                "speed".to_string(),
                "-b:v".to_string(),
                format!("{kbps}k"),
            ]);
        }
        "av1_qsv" | "hevc_qsv" | "h264_qsv" => {
            let est = estimate_ram_usage(cfg, mon_w, mon_h, 16384);
            let kbps = ((est.effective_mbps * 1000.0) as u32).clamp(2500, 60000);
            args.extend([
                "-preset".to_string(),
                "veryfast".to_string(),
                "-async_depth".to_string(),
                "1".to_string(),
                "-b:v".to_string(),
                format!("{kbps}k"),
            ]);
        }
        _ => {
            let est = estimate_ram_usage(cfg, mon_w, mon_h, 16384);
            let kbps = ((est.effective_mbps * 1000.0) as u32).clamp(2500, 60000);
            args.extend(["-b:v".to_string(), format!("{kbps}k")]);
        }
    }

    // Explicitly tag SDR BT.709 color space so players (WebView2, Discord, Telegram, VLC) render accurate colors.
    args.extend([
        "-color_primaries".to_string(),
        "bt709".to_string(),
        "-color_trc".to_string(),
        "bt709".to_string(),
        "-colorspace".to_string(),
        "bt709".to_string(),
        "-color_range".to_string(),
        "tv".to_string(),
    ]);

    // Audio tracks metadata + encoding
    args.extend([
        "-c:a".to_string(),
        "aac".to_string(),
        "-b:a:0".to_string(),
        "192k".to_string(),
        "-metadata:s:a:0".to_string(),
        "title=System".to_string(),
    ]);
    if mic_pipe.is_some() {
        if let Some(af) = crate::audio::mic_denoise_filter(&cfg.mic_denoise) {
            args.extend(["-filter:a:1".to_string(), af]);
        }
        args.extend([
            "-b:a:1".to_string(),
            "160k".to_string(),
            "-metadata:s:a:1".to_string(),
            "title=Microphone".to_string(),
        ]);
    }

    // Output fragmented MP4 directly to stdout (RAM only, supports AV1/HEVC/H.264 + 2x AAC).
    args.extend([
        "-muxdelay".to_string(),
        "0".to_string(),
        "-muxpreload".to_string(),
        "0".to_string(),
        "-frag_duration".to_string(),
        "1000000".to_string(),
        "-movflags".to_string(),
        "frag_keyframe+empty_moov+default_base_moof".to_string(),
        "-f".to_string(),
        "mp4".to_string(),
        "pipe:1".to_string(),
    ]);

    args
}

fn format_dur(sec: f64) -> String {
    let s = sec.round() as u64;
    let m = s / 60;
    let r = s % 60;
    if m > 0 {
        format!("{m} мин {r:02} сек")
    } else {
        format!("{r} сек")
    }
}
