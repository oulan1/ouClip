export type AspectMode = "stretch16x9" | "original";
export type AudioMode = "system_only" | "system_and_mic";
export type BufferMode = "ram" | "low_ram";
export type MicDenoise = "off" | "light" | "medium" | "strong" | "ou";

export interface MicPreviewResult {
  raw_url: string;
  filtered_url: string;
}
export type CodecPref = "auto" | "av1" | "hevc" | "h264";
export type QualityPreset = "high" | "balanced" | "compact" | "custom";
export type ResolutionPref = "native" | "p1440" | "p1080" | "p720";
export type ClipKind = "replay" | "manual";

export interface AppConfig {
  buffer_seconds: number;
  buffer_mode: BufferMode;
  fps: number;
  resolution: ResolutionPref;
  monitor_index: number;
  codec: CodecPref;
  compress_lossless: boolean;
  quality_preset: QualityPreset;
  manual_bitrate_mbps: number;
  aspect_mode: AspectMode;
  audio_mode: AudioMode;
  system_device_id: string | null;
  mic_device_id: string | null;
  default_system_volume: number;
  default_mic_volume: number;
  mic_denoise: MicDenoise;
  no_duplicate_replay: boolean;
  show_overlay: boolean;
  replay_hotkey: string;
  record_hotkey: string;
  toggle_buffer_hotkey: string;
  clips_dir: string;
  max_storage_gb: number;
  auto_cleanup: boolean;
  discord_limit_mb: number;
  autostart: boolean;
  start_minimized: boolean;
  buffer_enabled_on_start: boolean;
  last_seen_version: string;
  pending_release_notes: string | null;
  pending_release_version: string | null;
}

export interface ClipMeta {
  id: string;
  filename: string;
  kind: ClipKind;
  game: string;
  process_name: string;
  recorded_at: string;
  duration_sec: number;
  size_bytes: number;
  width: number;
  height: number;
  codec: string;
  has_mic_track: boolean;
  mic_muted: boolean;
  sys_volume: number;
  mic_volume: number;
  original_size_bytes: number | null;
  compressed: boolean;
  video_url: string | null;
  thumb_url: string | null;
}

export interface AudioDeviceInfo {
  id: string;
  name: string;
  is_default: boolean;
}

export interface MonitorInfo {
  index: number;
  name: string;
  width: number;
  height: number;
  refresh_hz: number;
  offset_x: number;
  offset_y: number;
  is_primary: boolean;
  hdr_enabled: boolean;
  sdr_white_nits: number;
}

export interface RecommendedSettings {
  buffer_seconds: number;
  fps: number;
  resolution: ResolutionPref;
  codec: CodecPref;
  compress_lossless: boolean;
  quality_preset: QualityPreset;
  summary: string;
}

export interface HardwareInfo {
  gpu_name: string;
  gpu_vendor: string;
  vram_mb: number;
  total_ram_mb: number;
  monitors: MonitorInfo[];
  supported_encoders: string[];
  active_encoder: string;
  ffmpeg_path: string | null;
  ffmpeg_version: string | null;
  recommended: RecommendedSettings;
}

export interface CaptureStatus {
  buffer_active: boolean;
  recording_active: boolean;
  recording_elapsed_sec: number;
  buffer_duration_sec: number;
  buffer_ram_bytes: number;
  audio_ram_bytes: number;
  process_ram_bytes: number;
  active_encoder: string;
  resolution_w: number;
  resolution_h: number;
  fps: number;
  ffmpeg_ready: boolean;
  ffmpeg_downloading: boolean;
  ffmpeg_download_progress: number;
  last_error: string | null;
  active_game: string;
}

export interface OverlayPayload {
  kind: string;
  title: string;
  subtitle: string;
}

export interface UpdateInfo {
  current_version: string;
  latest_version: string;
  has_update: boolean;
  release_notes: string;
  download_url: string | null;
  asset_name: string | null;
  asset_size: number | null;
  html_url: string;
}

export interface CropRect {
  x: number;
  y: number;
  w: number;
  h: number;
}

export interface ExportRequest {
  clip_id: string;
  mode: "discord" | "telegram" | "copy" | "save_new" | "gif";
  trim_start: number;
  trim_end: number;
  crop: CropRect | null;
  mic_muted: boolean;
  sys_volume: number;
  mic_volume: number;
  discord_limit_mb: number | null;
}

export interface ExportResult {
  ok: boolean;
  message: string;
  output_path: string | null;
  size_bytes: number | null;
  new_clip: ClipMeta | null;
}

export interface AudioTracksPayload {
  has_mic_track: boolean;
  system_url: string | null;
  mic_url: string | null;
}

export interface BootstrapPayload {
  app_version: string;
  config: AppConfig;
  hardware: HardwareInfo;
  status: CaptureStatus;
  audio_outputs: AudioDeviceInfo[];
  audio_inputs: AudioDeviceInfo[];
  clips: ClipMeta[];
  show_whats_new: boolean;
  whats_new_version: string;
  whats_new_notes: string;
  server_port: number;
  hotkey_warnings: string[];
}

export interface RamEstimate {
  estimated_mb: number;
  percent_of_ram: number;
  effective_mbps: number;
}

export interface ToastMessage {
  id: number;
  text: string;
  tone?: "default" | "success" | "error";
  actionLabel?: string;
  onAction?: () => void;
}
