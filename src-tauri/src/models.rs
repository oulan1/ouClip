use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum AspectMode {
    Stretch16x9,
    Original,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum AudioMode {
    SystemOnly,
    SystemAndMic,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum CodecPref {
    Auto,
    Av1,
    Hevc,
    H264,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum QualityPreset {
    High,
    Balanced,
    Compact,
    Custom,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ResolutionPref {
    Native,
    P1440,
    P1080,
    P720,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum BufferMode {
    #[default]
    Ram,
    LowRam,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum MicDenoise {
    Off,
    Light,
    Medium,
    Strong,
    #[serde(rename = "ou", alias = "krisp")]
    Krisp,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MicPreviewResult {
    pub raw_url: String,
    pub filtered_url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ClipKind {
    Replay,
    Manual,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AppConfig {
    pub buffer_seconds: u32,
    pub buffer_mode: BufferMode,
    pub fps: u32,
    pub resolution: ResolutionPref,
    pub monitor_index: u32,
    pub codec: CodecPref,
    pub compress_lossless: bool,
    pub quality_preset: QualityPreset,
    pub manual_bitrate_mbps: u32,
    pub aspect_mode: AspectMode,
    pub audio_mode: AudioMode,
    pub system_device_id: Option<String>,
    pub mic_device_id: Option<String>,
    pub default_system_volume: f32,
    pub default_mic_volume: f32,
    pub mic_denoise: MicDenoise,
    pub no_duplicate_replay: bool,
    pub show_overlay: bool,
    pub replay_hotkey: String,
    pub record_hotkey: String,
    pub toggle_buffer_hotkey: String,
    pub clips_dir: String,
    pub max_storage_gb: f32,
    pub auto_cleanup: bool,
    pub discord_limit_mb: f32,
    pub autostart: bool,
    pub start_minimized: bool,
    pub buffer_enabled_on_start: bool,
    pub last_seen_version: String,
    pub pending_release_notes: Option<String>,
    pub pending_release_version: Option<String>,
}

impl Default for AppConfig {
    fn default() -> Self {
        let clips_dir = dirs::video_dir()
            .or_else(dirs::home_dir)
            .map(|p| p.join("ouClip").to_string_lossy().to_string())
            .unwrap_or_else(|| "C:\\ouClip".to_string());

        Self {
            buffer_seconds: 90,
            buffer_mode: BufferMode::Ram,
            fps: 60,
            resolution: ResolutionPref::Native,
            monitor_index: 0,
            codec: CodecPref::Auto,
            compress_lossless: true,
            quality_preset: QualityPreset::Balanced,
            manual_bitrate_mbps: 18,
            aspect_mode: AspectMode::Stretch16x9,
            audio_mode: AudioMode::SystemAndMic,
            system_device_id: None,
            mic_device_id: None,
            default_system_volume: 1.0,
            default_mic_volume: 1.0,
            mic_denoise: MicDenoise::Krisp,
            no_duplicate_replay: true,
            show_overlay: true,
            replay_hotkey: "Alt+F10".to_string(),
            record_hotkey: "Alt+F9".to_string(),
            toggle_buffer_hotkey: "Alt+F8".to_string(),
            clips_dir,
            max_storage_gb: 50.0,
            auto_cleanup: false,
            discord_limit_mb: 19.5,
            autostart: false,
            start_minimized: false,
            buffer_enabled_on_start: true,
            last_seen_version: String::new(),
            pending_release_notes: None,
            pending_release_version: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ClipMeta {
    pub id: String,
    pub filename: String,
    pub kind: ClipKind,
    pub game: String,
    pub process_name: String,
    /// RFC3339 timestamp with local offset
    pub recorded_at: String,
    pub duration_sec: f64,
    pub size_bytes: u64,
    pub width: u32,
    pub height: u32,
    pub codec: String,
    pub has_mic_track: bool,
    pub mic_muted: bool,
    pub sys_volume: f32,
    pub mic_volume: f32,
    pub original_size_bytes: Option<u64>,
    pub compressed: bool,
    pub video_url: Option<String>,
    pub thumb_url: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AudioDeviceInfo {
    pub id: String,
    pub name: String,
    pub is_default: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MonitorInfo {
    pub index: u32,
    pub name: String,
    pub width: u32,
    pub height: u32,
    pub refresh_hz: u32,
    pub offset_x: i32,
    pub offset_y: i32,
    pub is_primary: bool,
    pub hdr_enabled: bool,
    pub sdr_white_nits: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RecommendedSettings {
    pub buffer_seconds: u32,
    pub fps: u32,
    pub resolution: ResolutionPref,
    pub codec: CodecPref,
    pub compress_lossless: bool,
    pub quality_preset: QualityPreset,
    pub summary: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HardwareInfo {
    pub gpu_name: String,
    pub gpu_vendor: String,
    pub vram_mb: u64,
    pub total_ram_mb: u64,
    pub monitors: Vec<MonitorInfo>,
    pub supported_encoders: Vec<String>,
    pub active_encoder: String,
    pub ffmpeg_path: Option<String>,
    pub ffmpeg_version: Option<String>,
    pub recommended: RecommendedSettings,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CaptureStatus {
    pub buffer_active: bool,
    pub recording_active: bool,
    pub recording_elapsed_sec: f64,
    pub buffer_duration_sec: f64,
    pub buffer_ram_bytes: u64,
    pub audio_ram_bytes: u64,
    pub process_ram_bytes: u64,
    pub active_encoder: String,
    pub resolution_w: u32,
    pub resolution_h: u32,
    pub fps: u32,
    pub ffmpeg_ready: bool,
    pub ffmpeg_downloading: bool,
    pub ffmpeg_download_progress: f32,
    pub last_error: Option<String>,
    pub active_game: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OverlayPayload {
    pub kind: String,
    pub title: String,
    pub subtitle: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpdateInfo {
    pub current_version: String,
    pub latest_version: String,
    pub has_update: bool,
    pub release_notes: String,
    pub download_url: Option<String>,
    pub asset_name: Option<String>,
    pub asset_size: Option<u64>,
    pub html_url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CropRect {
    /// Normalized 0..=1 coordinates relative to frame dimensions
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExportRequest {
    pub clip_id: String,
    pub mode: String, // "discord" | "telegram" | "copy" | "save_new" | "gif"
    pub trim_start: f64,
    pub trim_end: f64,
    pub crop: Option<CropRect>,
    pub mic_muted: bool,
    pub sys_volume: f32,
    pub mic_volume: f32,
    pub discord_limit_mb: Option<f32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExportResult {
    pub ok: bool,
    pub message: String,
    pub output_path: Option<String>,
    pub size_bytes: Option<u64>,
    pub new_clip: Option<ClipMeta>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AudioTracksPayload {
    pub has_mic_track: bool,
    pub system_url: Option<String>,
    pub mic_url: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BootstrapPayload {
    pub app_version: String,
    pub config: AppConfig,
    pub hardware: HardwareInfo,
    pub status: CaptureStatus,
    pub audio_outputs: Vec<AudioDeviceInfo>,
    pub audio_inputs: Vec<AudioDeviceInfo>,
    pub clips: Vec<ClipMeta>,
    pub show_whats_new: bool,
    pub whats_new_version: String,
    pub whats_new_notes: String,
    pub server_port: u16,
    pub hotkey_warnings: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RamEstimate {
    pub estimated_mb: u64,
    pub percent_of_ram: f32,
    pub effective_mbps: f32,
}
