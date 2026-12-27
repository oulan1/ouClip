import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import type {
  AppConfig,
  AudioDeviceInfo,
  AudioTracksPayload,
  BootstrapPayload,
  CaptureStatus,
  ClipMeta,
  ExportRequest,
  ExportResult,
  HardwareInfo,
  MicDenoise,
  MicPreviewResult,
  RamEstimate,
  UpdateInfo,
} from "../types";

export const isTauriEnv = (): boolean =>
  typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;

// Clean preview mocks used solely when inspecting UI in a standalone browser.
const MOCK_CONFIG: AppConfig = {
  buffer_seconds: 90,
  buffer_mode: "ram",
  fps: 60,
  resolution: "native",
  monitor_index: 0,
  codec: "auto",
  compress_lossless: true,
  quality_preset: "balanced",
  manual_bitrate_mbps: 18,
  aspect_mode: "stretch16x9",
  audio_mode: "system_and_mic",
  system_device_id: "default",
  mic_device_id: "mic1",
  default_system_volume: 1.0,
  default_mic_volume: 1.0,
  mic_denoise: "ou",
  no_duplicate_replay: true,
  show_overlay: true,
  replay_hotkey: "Alt+F10",
  record_hotkey: "Alt+F9",
  toggle_buffer_hotkey: "Alt+F8",
  clips_dir: "C:\\Users\\User\\Videos\\ouClip",
  max_storage_gb: 50,
  auto_cleanup: false,
  discord_limit_mb: 19.5,
  autostart: true,
  start_minimized: false,
  buffer_enabled_on_start: true,
  last_seen_version: "1.0.0",
  pending_release_notes: null,
  pending_release_version: null,
};

function makeMockClips(): ClipMeta[] {
  const now = new Date();
  const makeDate = (daysAgo: number, hh: number, mm: number) => {
    const d = new Date(now);
    d.setDate(d.getDate() - daysAgo);
    d.setHours(hh, mm, 0, 0);
    return d.toISOString();
  };
  return [
    {
      id: "m1",
      filename: "ouClip_replay_CS2_20261227_221500.mp4",
      kind: "replay",
      game: "Counter-Strike 2",
      process_name: "cs2.exe",
      recorded_at: makeDate(0, 22, 15),
      duration_sec: 48,
      size_bytes: 54 * 1024 * 1024,
      width: 2560,
      height: 1440,
      codec: "av1_nvenc",
      has_mic_track: true,
      mic_muted: false,
      sys_volume: 1.0,
      mic_volume: 1.0,
      original_size_bytes: null,
      compressed: false,
      video_url: null,
      thumb_url: null,
    },
    {
      id: "m2",
      filename: "ouClip_replay_CS2_20261227_214200.mp4",
      kind: "replay",
      game: "Counter-Strike 2",
      process_name: "cs2.exe",
      recorded_at: makeDate(0, 21, 42),
      duration_sec: 35,
      size_bytes: 38 * 1024 * 1024,
      width: 2560,
      height: 1440,
      codec: "av1_nvenc",
      has_mic_track: true,
      mic_muted: true,
      sys_volume: 1.0,
      mic_volume: 0.85,
      original_size_bytes: 79 * 1024 * 1024,
      compressed: true,
      video_url: null,
      thumb_url: null,
    },
    {
      id: "m3",
      filename: "ouClip_rec_Dota2_20261227_191000.mp4",
      kind: "manual",
      game: "Dota 2",
      process_name: "dota2.exe",
      recorded_at: makeDate(0, 19, 10),
      duration_sec: 142,
      size_bytes: 164 * 1024 * 1024,
      width: 2560,
      height: 1440,
      codec: "av1_nvenc",
      has_mic_track: false,
      mic_muted: false,
      sys_volume: 1.0,
      mic_volume: 1.0,
      original_size_bytes: null,
      compressed: false,
      video_url: null,
      thumb_url: null,
    },
    {
      id: "m4",
      filename: "ouClip_replay_RDR2_20261226_230400.mp4",
      kind: "replay",
      game: "Red Dead Redemption 2",
      process_name: "RDR2.exe",
      recorded_at: makeDate(1, 23, 4),
      duration_sec: 89,
      size_bytes: 96 * 1024 * 1024,
      width: 2560,
      height: 1440,
      codec: "av1_nvenc",
      has_mic_track: true,
      mic_muted: false,
      sys_volume: 1.0,
      mic_volume: 1.0,
      original_size_bytes: null,
      compressed: false,
      video_url: null,
      thumb_url: null,
    },
    {
      id: "m5",
      filename: "ouClip_replay_VALORANT_20261226_184000.mp4",
      kind: "replay",
      game: "VALORANT",
      process_name: "VALORANT-Win64-Shipping.exe",
      recorded_at: makeDate(1, 18, 40),
      duration_sec: 27,
      size_bytes: 29 * 1024 * 1024,
      width: 2560,
      height: 1440,
      codec: "av1_nvenc",
      has_mic_track: true,
      mic_muted: false,
      sys_volume: 1.0,
      mic_volume: 1.0,
      original_size_bytes: null,
      compressed: false,
      video_url: null,
      thumb_url: null,
    },
    {
      id: "m6",
      filename: "ouClip_rec_Desktop_20261225_142000.mp4",
      kind: "manual",
      game: "Рабочий стол",
      process_name: "explorer.exe",
      recorded_at: makeDate(2, 14, 20),
      duration_sec: 64,
      size_bytes: 22 * 1024 * 1024,
      width: 2560,
      height: 1440,
      codec: "av1_nvenc",
      has_mic_track: false,
      mic_muted: false,
      sys_volume: 1.0,
      mic_volume: 1.0,
      original_size_bytes: null,
      compressed: false,
      video_url: null,
      thumb_url: null,
    },
  ];
}

const MOCK_HW: HardwareInfo = {
  gpu_name: "NVIDIA GeForce RTX 5060",
  gpu_vendor: "nvidia",
  vram_mb: 8192,
  total_ram_mb: 32563,
  monitors: [
    {
      index: 0,
      name: "Монитор 1 (Основной, DISPLAY1)",
      width: 2560,
      height: 1440,
      refresh_hz: 239,
      offset_x: 0,
      offset_y: 0,
      is_primary: true,
      hdr_enabled: true,
      sdr_white_nits: 360,
    },
  ],
  supported_encoders: ["av1_nvenc", "hevc_nvenc", "h264_nvenc", "libx264"],
  active_encoder: "av1_nvenc",
  ffmpeg_path: "ffmpeg.exe",
  ffmpeg_version: "8.0.1",
  recommended: {
    buffer_seconds: 120,
    fps: 60,
    resolution: "native",
    codec: "auto",
    compress_lossless: true,
    quality_preset: "balanced",
    summary:
      "NVIDIA GeForce RTX 5060: AV1 NVENC (CQ 24) · 2560×1440 · 60 FPS · 120 с — минимальный вес и 0% нагрузки на CPU",
  },
};

export const ipc = {
  async bootstrap(): Promise<BootstrapPayload> {
    if (isTauriEnv()) return invoke<BootstrapPayload>("bootstrap");
    return {
      app_version: "1.0.0",
      config: { ...MOCK_CONFIG },
      hardware: MOCK_HW,
      status: {
        buffer_active: true,
        recording_active: false,
        recording_elapsed_sec: 0,
        buffer_duration_sec: 90,
        buffer_ram_bytes: 178 * 1024 * 1024,
  audio_ram_bytes: 6 * 1024 * 1024,
  process_ram_bytes: 142 * 1024 * 1024,
        active_encoder: "av1_nvenc",
        resolution_w: 2560,
        resolution_h: 1440,
        fps: 60,
        ffmpeg_ready: true,
        ffmpeg_downloading: false,
        ffmpeg_download_progress: 100,
        last_error: null,
        active_game: "Counter-Strike 2",
      },
      audio_outputs: [
        { id: "default", name: "Наушники (Realtek Audio)", is_default: true },
        { id: "out2", name: "Монитор HDMI (NVIDIA Audio)", is_default: false },
      ],
      audio_inputs: [
        { id: "mic1", name: "Микрофон (USB Audio Device)", is_default: true },
        { id: "mic2", name: "Voicemod Virtual Mic", is_default: false },
      ],
      clips: makeMockClips(),
      show_whats_new: false,
      whats_new_version: "1.0.0",
      whats_new_notes:
        "- Первый релиз ouClip\n- Аппаратный захват ddagrab + AV1 NVENC\n- Умный кольцевой буфер в ОЗУ\n- Невидимый Win32-оверлей",
      server_port: 0,
      hotkey_warnings: [],
    };
  },

  async getStatus(): Promise<CaptureStatus> {
    if (isTauriEnv()) return invoke<CaptureStatus>("get_status");
    return (await this.bootstrap()).status;
  },

  async getClips(): Promise<ClipMeta[]> {
    if (isTauriEnv()) return invoke<ClipMeta[]>("get_clips");
    return makeMockClips();
  },

  async getAudioDevices(): Promise<[AudioDeviceInfo[], AudioDeviceInfo[]]> {
    if (isTauriEnv()) return invoke<[AudioDeviceInfo[], AudioDeviceInfo[]]>("get_audio_devices");
    const b = await this.bootstrap();
    return [b.audio_outputs, b.audio_inputs];
  },

  async estimateRam(config: AppConfig): Promise<RamEstimate> {
    if (isTauriEnv()) return invoke<RamEstimate>("estimate_ram", { config });
    const baseMbps =
      config.quality_preset === "custom"
        ? config.manual_bitrate_mbps
        : config.quality_preset === "high"
          ? 28
          : config.quality_preset === "compact"
            ? 11
            : 18;
    const resMult =
      config.resolution === "p720"
        ? 0.55
        : config.resolution === "p1080"
          ? 1.0
          : 1.55;
    const fpsMult = Math.pow(config.fps / 60, 0.68);
    const codecMult =
      config.codec === "h264" && !config.compress_lossless
        ? 1.0
        : config.codec === "hevc"
          ? 0.56
          : 0.48;
    const eff = +(baseMbps * resMult * fpsMult * codecMult + 0.35).toFixed(1);
    const mb = Math.ceil(((eff * 1_000_000) / 8) * (config.buffer_seconds + 4) * 1.14 / (1024 * 1024));
    return {
      estimated_mb: mb,
      percent_of_ram: +((mb / 32563) * 100).toFixed(1),
      effective_mbps: eff,
    };
  },

  async saveConfig(config: AppConfig): Promise<string[]> {
    if (isTauriEnv()) return invoke<string[]>("save_config", { config });
    return [];
  },

  async setHotkeysPaused(paused: boolean): Promise<string[]> {
    if (isTauriEnv()) return invoke<string[]>("set_hotkeys_paused", { paused });
    return [];
  },

  async saveReplay(): Promise<void> {
    if (isTauriEnv()) return invoke("trigger_save_replay");
  },

  async toggleRecord(): Promise<boolean> {
    if (isTauriEnv()) return invoke<boolean>("trigger_toggle_record");
    return true;
  },

  async toggleBuffer(): Promise<boolean> {
    if (isTauriEnv()) return invoke<boolean>("trigger_toggle_buffer");
    return true;
  },

  async prepareAudioTracks(clipId: string): Promise<AudioTracksPayload> {
    if (isTauriEnv()) return invoke<AudioTracksPayload>("prepare_audio_tracks", { clipId });
    return { has_mic_track: true, system_url: null, mic_url: null };
  },

  async saveClipAudioState(
    clipId: string,
    micMuted: boolean,
    sysVolume: number,
    micVolume: number
  ): Promise<ClipMeta> {
    if (isTauriEnv()) {
      return invoke<ClipMeta>("save_clip_audio_state", {
        clipId,
        micMuted,
        sysVolume,
        micVolume,
      });
    }
    const found = makeMockClips().find((c) => c.id === clipId) ?? makeMockClips()[0];
    return { ...found, mic_muted: micMuted, sys_volume: sysVolume, mic_volume: micVolume };
  },

  async renameClipGame(clipId: string, game: string): Promise<ClipMeta> {
    if (isTauriEnv()) return invoke<ClipMeta>("rename_clip_game", { clipId, game });
    const found = makeMockClips().find((c) => c.id === clipId) ?? makeMockClips()[0];
    return { ...found, game };
  },

  async deleteClip(clipId: string): Promise<ClipMeta> {
    if (isTauriEnv()) return invoke<ClipMeta>("delete_clip", { clipId });
    return makeMockClips().find((c) => c.id === clipId) ?? makeMockClips()[0];
  },

  async undoDeleteClip(): Promise<ClipMeta | null> {
    if (isTauriEnv()) return invoke<ClipMeta | null>("undo_delete_clip");
    return null;
  },

  async exportClip(request: ExportRequest): Promise<ExportResult> {
    if (isTauriEnv()) return invoke<ExportResult>("export_clip", { request });
    return {
      ok: true,
      message:
        request.mode === "discord"
          ? "Готово (18.4 МБ)! Нажми Ctrl + V в Discord"
          : request.mode === "telegram"
            ? "Готово (14.2 МБ)! Нажми Ctrl + V в Telegram"
            : "Готово!",
      output_path: null,
      size_bytes: 18 * 1024 * 1024,
      new_clip: null,
    };
  },

  async compressClipInPlace(clipId: string): Promise<[ClipMeta, number]> {
    if (isTauriEnv()) return invoke<[ClipMeta, number]>("compress_clip_in_place", { clipId });
    const found = makeMockClips().find((c) => c.id === clipId) ?? makeMockClips()[0];
    return [{ ...found, compressed: true, size_bytes: found.size_bytes / 2 }, found.size_bytes / 2];
  },

  async captureFrame(clipId: string, timestampSec: number): Promise<void> {
    if (isTauriEnv()) {
      return invoke("capture_frame_to_clipboard", { clipId, timestampSec });
    }
  },

  async openClipFolder(clipId?: string): Promise<void> {
    if (isTauriEnv()) return invoke("open_clip_folder", { clipId: clipId ?? null });
  },

  async ensureFfmpeg(): Promise<HardwareInfo> {
    if (isTauriEnv()) return invoke<HardwareInfo>("ensure_ffmpeg");
    return MOCK_HW;
  },

  async checkUpdates(): Promise<UpdateInfo> {
    if (isTauriEnv()) return invoke<UpdateInfo>("check_updates");
    return {
      current_version: "1.0.0",
      latest_version: "1.0.0",
      has_update: false,
      release_notes: "",
      download_url: null,
      asset_name: null,
      asset_size: null,
      html_url: "https://github.com/oulan1/ouClip/releases",
    };
  },

  async installUpdate(info: UpdateInfo): Promise<void> {
    if (isTauriEnv()) {
      return invoke("install_update", {
        downloadUrl: info.download_url,
        latestVersion: info.latest_version,
        releaseNotes: info.release_notes,
        assetSize: info.asset_size,
      });
    }
  },

  async markWhatsNewSeen(): Promise<void> {
    if (isTauriEnv()) return invoke("mark_whats_new_seen");
  },

  async pickFolder(): Promise<string | null> {
    if (!isTauriEnv()) return null;
    try {
      const res = await invoke<string | null>("plugin:dialog|open", {
        options: { directory: true, multiple: false, title: "Выберите папку для клипов" },
      });
      return typeof res === "string" ? res : null;
    } catch {
      return null;
    }
  },

  minimize: () => (isTauriEnv() ? invoke("window_minimize") : Promise.resolve()),
  toggleMaximize: () => (isTauriEnv() ? invoke("window_toggle_maximize") : Promise.resolve()),
  setFullscreen: (fullscreen: boolean) =>
    isTauriEnv() ? invoke("window_set_fullscreen", { fullscreen }) : Promise.resolve(),
  async recordMicPreview(
    deviceId: string | null,
    denoise: MicDenoise
  ): Promise<MicPreviewResult> {
    if (isTauriEnv()) {
      return invoke<MicPreviewResult>("record_mic_preview", { deviceId, denoise });
    }
    return { raw_url: "", filtered_url: "" };
  },
  async renderMicPreview(denoise: MicDenoise): Promise<string | null> {
    if (isTauriEnv()) {
      return invoke<string | null>("render_mic_preview", { denoise });
    }
    return null;
  },
  hideToTray: () => (isTauriEnv() ? invoke("window_hide_to_tray") : Promise.resolve()),
  overlaySetVisible: (visible: boolean) =>
    isTauriEnv() ? invoke("overlay_set_visible", { visible }) : Promise.resolve(),
  testOverlay: () => (isTauriEnv() ? invoke("test_overlay") : Promise.resolve()),

  async on<T>(event: string, handler: (payload: T) => void): Promise<UnlistenFn> {
    if (!isTauriEnv()) return () => {};
    return listen<T>(event, (e) => handler(e.payload));
  },
};
