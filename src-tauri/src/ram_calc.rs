use crate::models::{
    AppConfig, AudioMode, BufferMode, CodecPref, QualityPreset, RamEstimate, RecommendedSettings,
    ResolutionPref,
};

pub fn resolve_target_dimensions(
    native_w: u32,
    native_h: u32,
    pref: &ResolutionPref,
) -> (u32, u32) {
    let target_h = match pref {
        ResolutionPref::Native => return (even(native_w.max(640)), even(native_h.max(360))),
        ResolutionPref::P1440 => 1440,
        ResolutionPref::P1080 => 1080,
        ResolutionPref::P720 => 720,
    };
    if native_h == 0 || native_w == 0 {
        return (1920, 1080);
    }
    let scaled_w = ((native_w as f64) * (target_h as f64) / (native_h as f64)).round() as u32;
    (even(scaled_w), even(target_h))
}

pub fn even(v: u32) -> u32 {
    if v % 2 == 0 { v } else { v.saturating_sub(1).max(2) }
}

/// Estimates encoded bitrate (Mbps) for RAM ring buffer budgeting.
pub fn estimate_video_mbps(
    width: u32,
    height: u32,
    fps: u32,
    codec: &CodecPref,
    compress_lossless: bool,
    preset: &QualityPreset,
    manual_mbps: u32,
) -> f32 {
    if matches!(preset, QualityPreset::Custom) {
        return (manual_mbps.clamp(2, 200)) as f32;
    }

    let pixels = (width as f64) * (height as f64);
    let base_1080p60 = match preset {
        QualityPreset::High => 28.0,
        QualityPreset::Balanced => 18.0,
        QualityPreset::Compact => 11.0,
        QualityPreset::Custom => manual_mbps as f64,
    };

    let res_factor = (pixels / (1920.0 * 1080.0)).powf(0.82).clamp(0.45, 3.0);
    let fps_factor = (fps as f64 / 60.0).powf(0.68).clamp(0.55, 2.85);

    let codec_factor = match (codec, compress_lossless) {
        (CodecPref::H264, false) => 1.0,
        (CodecPref::H264, true) => 0.85,
        (CodecPref::Hevc, _) => 0.56,
        (CodecPref::Av1, _) => 0.48,
        (CodecPref::Auto, true) => 0.50,
        (CodecPref::Auto, false) => 0.92,
    };

    (base_1080p60 * res_factor * fps_factor * codec_factor).clamp(2.5, 200.0) as f32
}

pub fn estimate_ram_usage(
    cfg: &AppConfig,
    native_w: u32,
    native_h: u32,
    total_ram_mb: u64,
) -> RamEstimate {
    let (w, h) = resolve_target_dimensions(native_w, native_h, &cfg.resolution);
    let video_mbps = estimate_video_mbps(
        w,
        h,
        cfg.fps,
        &cfg.codec,
        cfg.compress_lossless,
        &cfg.quality_preset,
        cfg.manual_bitrate_mbps,
    );
    let audio_mbps = match cfg.audio_mode {
        AudioMode::SystemOnly => 0.192_f32,
        AudioMode::SystemAndMic => 0.352_f32,
    };
    let effective_mbps = video_mbps + audio_mbps;
    let estimated_mb = match cfg.buffer_mode {
        BufferMode::LowRam => {
            // Only the active ~2s GOP + compact 4:1 IMA-ADPCM audio ring live in RAM.
            let active_gop_bytes = (video_mbps as f64) * 1_000_000.0 / 8.0 * 2.0;
            let adpcm_bytes = match cfg.audio_mode {
                AudioMode::SystemOnly => 48_800.0 * ((cfg.buffer_seconds as f64) + 2.0),
                // System (48 kHz stereo = 48.8 KB/s) + Mic (24 kHz mono = 12.4 KB/s).
                AudioMode::SystemAndMic => (48_800.0 + 12_400.0) * ((cfg.buffer_seconds as f64) + 2.0),
            };
            ((active_gop_bytes + adpcm_bytes) / (1024.0 * 1024.0)).ceil().max(4.0) as u64
        }
        BufferMode::Ram => {
            // Flat GOP arena (~3% overhead) + compact 4:1 IMA-ADPCM audio ring.
            let video_bytes = ((video_mbps as f64) * 1_000_000.0 / 8.0)
                * ((cfg.buffer_seconds as f64) + 2.5)
                * 1.03;
            let adpcm_bytes = match cfg.audio_mode {
                AudioMode::SystemOnly => 48_800.0 * ((cfg.buffer_seconds as f64) + 2.0),
                AudioMode::SystemAndMic => (48_800.0 + 12_400.0) * ((cfg.buffer_seconds as f64) + 2.0),
            };
            ((video_bytes + adpcm_bytes) / (1024.0 * 1024.0)).ceil() as u64
        }
    };
    let percent_of_ram = if total_ram_mb > 0 {
        ((estimated_mb as f32) / (total_ram_mb as f32) * 100.0 * 10.0).round() / 10.0
    } else {
        0.0
    };

    RamEstimate {
        estimated_mb,
        percent_of_ram,
        effective_mbps: (effective_mbps * 10.0).round() / 10.0,
    }
}

pub fn build_recommendations(
    gpu_name: &str,
    total_ram_mb: u64,
    native_w: u32,
    native_h: u32,
    refresh_hz: u32,
    supported_encoders: &[String],
) -> RecommendedSettings {
    let has_av1 = supported_encoders.iter().any(|e| e == "av1_nvenc");
    let has_hevc = supported_encoders
        .iter()
        .any(|e| e == "hevc_nvenc" || e == "hevc_amf" || e == "hevc_qsv");
    let has_hw = supported_encoders.iter().any(|e| e != "libx264");

    let ram_gb = total_ram_mb as f64 / 1024.0;
    let buffer_seconds = if ram_gb >= 24.0 {
        120
    } else if ram_gb >= 14.0 {
        90
    } else {
        60
    };

    let resolution = if native_h >= 1440 && has_hw && ram_gb >= 16.0 {
        ResolutionPref::Native
    } else if native_h > 1080 {
        ResolutionPref::P1080
    } else {
        ResolutionPref::Native
    };

    let fps = if refresh_hz >= 120 && has_hw {
        60
    } else if refresh_hz >= 60 {
        60
    } else {
        30
    };

    let (codec, quality_preset, summary) = if has_av1 {
        (
            CodecPref::Auto,
            QualityPreset::Balanced,
            format!(
                "{gpu_name}: AV1 · {}×{} · {fps} FPS · {buffer_seconds} с — минимальный вес",
                native_w, native_h
            ),
        )
    } else if has_hevc {
        (
            CodecPref::Hevc,
            QualityPreset::Balanced,
            format!(
                "{gpu_name}: HEVC · {fps} FPS · {buffer_seconds} с — компактный размер и чёткая картинка"
            ),
        )
    } else {
        (
            CodecPref::H264,
            QualityPreset::Compact,
            format!(
                "{gpu_name}: H.264 · {fps} FPS · {buffer_seconds} с — стабильный захват"
            ),
        )
    };

    RecommendedSettings {
        buffer_seconds,
        fps,
        resolution,
        codec,
        compress_lossless: has_av1 || has_hevc,
        quality_preset,
        summary,
    }
}

/// Computes video bitrate (kbps) to fit a clip under `limit_mb` for Discord.
pub fn compute_discord_video_kbps(duration_sec: f64, limit_mb: f32, audio_kbps: u32) -> (u32, Option<u32>) {
    let dur = duration_sec.max(0.5);
    // Reserve 6% container overhead so final file stays strictly below limit_mb.
    let total_bits = (limit_mb.max(1.0) as f64) * 1024.0 * 1024.0 * 8.0 * 0.94;
    let total_kbps = total_bits / dur / 1000.0;
    let video_kbps = (total_kbps - audio_kbps as f64).max(180.0).min(24_000.0) as u32;

    // Suggest height cap when bitrate is tight so compression artifacts stay low.
    let max_h = if video_kbps < 900 {
        Some(480)
    } else if video_kbps < 2_200 {
        Some(720)
    } else if video_kbps < 5_000 {
        Some(1080)
    } else {
        None
    };

    (video_kbps, max_h)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_ram_estimate_scales_with_duration_and_codec() {
        let mut cfg = AppConfig::default();
        cfg.buffer_seconds = 60;
        cfg.codec = CodecPref::Av1;
        let av1 = estimate_ram_usage(&cfg, 2560, 1440, 32768);

        cfg.codec = CodecPref::H264;
        cfg.compress_lossless = false;
        let h264 = estimate_ram_usage(&cfg, 2560, 1440, 32768);

        assert!(h264.estimated_mb > av1.estimated_mb);
        assert!(av1.percent_of_ram > 0.0 && av1.percent_of_ram < 5.0);

        cfg.buffer_seconds = 120;
        let h264_2x = estimate_ram_usage(&cfg, 2560, 1440, 32768);
        assert!(h264_2x.estimated_mb > h264.estimated_mb);
    }

    #[test]
    fn test_resolve_target_dimensions_keeps_even() {
        assert_eq!(resolve_target_dimensions(1280, 960, &ResolutionPref::P1080), (1440, 1080));
        assert_eq!(resolve_target_dimensions(2560, 1440, &ResolutionPref::Native), (2560, 1440));
        assert_eq!(resolve_target_dimensions(1921, 1081, &ResolutionPref::Native), (1920, 1080));
    }

    #[test]
    fn test_discord_bitrate_fits_budget() {
        let (kbps, max_h) = compute_discord_video_kbps(30.0, 19.5, 128);
        let projected_mb = ((kbps + 128) as f64 * 1000.0 * 30.0) / 8.0 / (1024.0 * 1024.0);
        assert!(projected_mb <= 19.5, "projected {projected_mb} MB exceeded 19.5 MB");
        assert!(kbps > 3500);
        assert!(max_h.is_none() || max_h == Some(1080));

        let (low_kbps, low_h) = compute_discord_video_kbps(180.0, 9.5, 96);
        assert!(low_kbps < 500);
        assert_eq!(low_h, Some(480));
    }

    #[test]
    fn test_ram_estimate_supports_240_fps() {
        let mut cfg = AppConfig::default();
        cfg.buffer_seconds = 60;
        cfg.fps = 120;
        let f120 = estimate_ram_usage(&cfg, 2560, 1440, 32768);
        cfg.fps = 240;
        let f240 = estimate_ram_usage(&cfg, 2560, 1440, 32768);
        assert!(f240.estimated_mb > f120.estimated_mb);
    }

    #[test]
    fn test_recommendations_pick_av1_on_rtx_5060() {
        let encs = vec!["av1_nvenc".to_string(), "hevc_nvenc".to_string(), "h264_nvenc".to_string()];
        let rec = build_recommendations("NVIDIA GeForce RTX 5060", 32768, 2560, 1440, 239, &encs);
        assert_eq!(rec.buffer_seconds, 120);
        assert!(rec.compress_lossless);
        assert_eq!(rec.fps, 60);
    }
}
