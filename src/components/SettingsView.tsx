import { useEffect, useRef, useState } from "react";
import {
  AlertTriangle,
  Cpu,
  Eye,
  FolderOpen,
  HardDrive,
  Mic,
  Play,
  RefreshCw,
  Sparkles,
  Square,
  Volume2,
  Video,
} from "lucide-react";
import { HotkeyRecorder } from "./HotkeyRecorder";
import { formatBufferLabel, humanEncoderLabel } from "../lib/format";
import { ipc } from "../lib/ipc";
import { M3Select, M3Switch, SettingRow } from "./M3Controls";
import type {
  AppConfig,
  AspectMode,
  AudioDeviceInfo,
  AudioMode,
  BufferMode,
  CodecPref,
  HardwareInfo,
  MicDenoise,
  MicPreviewResult,
  QualityPreset,
  RamEstimate,
  ResolutionPref,
  UpdateInfo,
} from "../types";

interface SettingsViewProps {
  config: AppConfig;
  hardware: HardwareInfo;
  appVersion: string;
  audioOutputs: AudioDeviceInfo[];
  audioInputs: AudioDeviceInfo[];
  updateInfo: UpdateInfo | null;
  hotkeyWarnings: string[];
  onUpdateConfig: (next: AppConfig) => void;
  onUpdateHotkeys: (next: AppConfig) => void;
  onCheckUpdates: () => Promise<void>;
  onOpenWhatsNew: () => void;
  onToast: (text: string, tone?: "default" | "success" | "error") => void;
}

const BUFFER_OPTIONS = [15, 30, 60, 90, 120, 180, 300];
const FPS_OPTIONS = [30, 60, 120, 144, 165, 240];
const DISCORD_PRESETS = [9.5, 19.5, 49];

export function SettingsView({
  config,
  hardware,
  appVersion,
  audioOutputs,
  audioInputs,
  updateInfo,
  hotkeyWarnings,
  onUpdateConfig,
  onUpdateHotkeys,
  onCheckUpdates,
  onOpenWhatsNew,
  onToast,
}: SettingsViewProps) {
  const [ramEst, setRamEst] = useState<RamEstimate>({
    estimated_mb: 160,
    percent_of_ram: 0.5,
    effective_mbps: 10,
  });
  const [checkingUpdate, setCheckingUpdate] = useState(false);
  const [micPreview, setMicPreview] = useState<MicPreviewResult | null>(null);
  const [micRecording, setMicRecording] = useState(false);
  const [micCountdown, setMicCountdown] = useState(0);
  const [micRendering, setMicRendering] = useState(false);
  const [micPlayingMode, setMicPlayingMode] = useState<"raw" | "filtered" | null>(null);
  const micAudioRef = useRef<HTMLAudioElement>(null);
  const micCountdownRef = useRef<number | null>(null);

  const selectedMonitor =
    hardware.monitors.find((m) => m.index === config.monitor_index) ??
    hardware.monitors[config.monitor_index];
  void selectedMonitor;
  const showHdrFpsWarning = false;

  useEffect(() => {
    return () => {
      if (micCountdownRef.current !== null) {
        window.clearInterval(micCountdownRef.current);
      }
      micAudioRef.current?.pause();
    };
  }, []);

  const stopMicPreviewAudio = () => {
    const el = micAudioRef.current;
    if (el) {
      el.pause();
      el.currentTime = 0;
    }
    setMicPlayingMode(null);
  };

  const playMicPreview = (mode: "raw" | "filtered", overrideUrl?: string) => {
    if (!micPreview && !overrideUrl) return;
    if (!overrideUrl && micPlayingMode === mode) {
      stopMicPreviewAudio();
      return;
    }
    const url = overrideUrl ?? (mode === "raw" ? micPreview?.raw_url : micPreview?.filtered_url);
    const el = micAudioRef.current;
    if (!el || !url) return;
    el.pause();
    el.src = url;
    el.currentTime = 0;
    setMicPlayingMode(mode);
    void el.play().catch((err) => {
      setMicPlayingMode(null);
      onToast(`Не удалось воспроизвести запись: ${err}`, "error");
    });
  };

  const handleRecordMicPreview = async () => {
    if (micRecording) return;
    stopMicPreviewAudio();
    setMicRecording(true);
    setMicCountdown(5);
    let left = 5;
    micCountdownRef.current = window.setInterval(() => {
      left -= 1;
      setMicCountdown(Math.max(0, left));
      if (left <= 0 && micCountdownRef.current !== null) {
        window.clearInterval(micCountdownRef.current);
        micCountdownRef.current = null;
      }
    }, 1000);
    try {
      const res = await ipc.recordMicPreview(config.mic_device_id, config.mic_denoise);
      setMicPreview(res);
      onToast("Тест микрофона готов — сравни оригинал и фильтр", "success");
    } catch (e) {
      onToast(`Ошибка теста микрофона: ${e}`, "error");
    } finally {
      if (micCountdownRef.current !== null) {
        window.clearInterval(micCountdownRef.current);
        micCountdownRef.current = null;
      }
      setMicRecording(false);
      setMicCountdown(0);
    }
  };

  const handleDenoiseChange = async (level: MicDenoise) => {
    patch({ mic_denoise: level });
    if (!micPreview) return;
    const wasPlayingFiltered = micPlayingMode === "filtered";
    setMicRendering(true);
    try {
      const nextUrl = await ipc.renderMicPreview(level);
      if (nextUrl) {
        setMicPreview((prev) => (prev ? { ...prev, filtered_url: nextUrl } : prev));
        if (wasPlayingFiltered) {
          playMicPreview("filtered", nextUrl);
        }
      }
    } catch (e) {
      onToast(`Не удалось применить фильтр: ${e}`, "error");
    } finally {
      setMicRendering(false);
    }
  };

  useEffect(() => {
    let active = true;
    ipc.estimateRam(config).then((res) => {
      if (active) setRamEst(res);
    });
    return () => {
      active = false;
    };
  }, [
    config.buffer_seconds,
    config.buffer_mode,
    config.fps,
    config.resolution,
    config.codec,
    config.compress_lossless,
    config.quality_preset,
    config.manual_bitrate_mbps,
    config.audio_mode,
    config.monitor_index,
  ]);

  const patch = (partial: Partial<AppConfig>) => {
    onUpdateConfig({ ...config, ...partial });
  };

  const applyRecommended = () => {
    const r = hardware.recommended;
    patch({
      buffer_seconds: r.buffer_seconds,
      fps: r.fps,
      resolution: r.resolution,
      codec: r.codec,
      compress_lossless: r.compress_lossless,
      quality_preset: r.quality_preset,
    });
    onToast("Оптимальные настройки под ваш ПК применены", "success");
  };

  const pickClipsFolder = async () => {
    const chosen = await ipc.pickFolder();
    if (chosen) {
      patch({ clips_dir: chosen });
      onToast("Папка сохранения клипов обновлена", "success");
    }
  };

  const runUpdateCheck = async () => {
    setCheckingUpdate(true);
    try {
      await onCheckUpdates();
    } finally {
      setCheckingUpdate(false);
    }
  };

  return (
    <div className="m3-scroll h-full px-5 py-4">
      <div className="mx-auto max-w-[940px] space-y-4 pb-10">
        {/* Hardware Advisor Card */}
        <section
          className="anim-fade-up relative focus-within:z-20 rounded-[20px] border p-5"
          style={{
            background:
              "linear-gradient(135deg, rgba(79,55,139,0.42) 0%, rgba(33,31,38,0.95) 100%)",
            borderColor: "rgba(208, 188, 255, 0.25)",
          }}
        >
          <div className="flex flex-wrap items-start justify-between gap-4">
            <div className="min-w-0 flex-1 space-y-1.5">
              <div className="flex items-center gap-2">
                <Cpu size={18} style={{ color: "var(--md-sys-color-primary)" }} />
                <h2
                  className="text-[16px] font-semibold"
                  style={{ color: "var(--md-sys-color-on-surface)" }}
                >
                  Рекомендации под ваш ПК
                </h2>
              </div>
              <p
                className="text-[13px] leading-relaxed"
                style={{ color: "var(--md-sys-color-on-surface-variant)" }}
              >
                {hardware.recommended.summary}
              </p>
              <div className="flex flex-wrap gap-2 pt-1 text-[11.5px]">
                <span
                  className="rounded-full px-2.5 py-0.5"
                  style={{
                    backgroundColor: "rgba(20,18,24,0.55)",
                    color: "var(--md-sys-color-on-surface-variant)",
                  }}
                >
                  ОЗУ: {(hardware.total_ram_mb / 1024).toFixed(1)} ГБ
                </span>
                <span
                  className="rounded-full px-2.5 py-0.5"
                  style={{
                    backgroundColor: "rgba(20,18,24,0.55)",
                    color: "var(--md-sys-color-on-surface-variant)",
                  }}
                >
                  Энкодер: {humanEncoderLabel(hardware.active_encoder)}
                </span>
                {hardware.monitors[0] && (
                  <span
                    className="rounded-full px-2.5 py-0.5"
                    style={{
                      backgroundColor: "rgba(20,18,24,0.55)",
                      color: "var(--md-sys-color-on-surface-variant)",
                    }}
                  >
                    {hardware.monitors[0].width}×{hardware.monitors[0].height} @{" "}
                    {hardware.monitors[0].refresh_hz} Гц
                  </span>
                )}
                {hardware.monitors[0]?.hdr_enabled && (
                  <span
                    className="rounded-full px-2.5 py-0.5 font-medium"
                    style={{
                      backgroundColor: "rgba(208,188,255,0.16)",
                      color: "var(--md-sys-color-primary)",
                    }}
                  >
                    HDR → SDR ({hardware.monitors[0].sdr_white_nits} нит)
                  </span>
                )}
              </div>
            </div>

            <button
              type="button"
              onClick={applyRecommended}
              className="m3-state inline-flex h-9 shrink-0 items-center gap-2 rounded-full px-4 text-[13px] font-semibold"
              style={{
                backgroundColor: "var(--md-sys-color-primary)",
                color: "var(--md-sys-color-on-primary)",
              }}
            >
              <Sparkles size={15} />
              Применить оптимальные
            </button>
          </div>
        </section>

        {/* Video, Replay Buffer & Live RAM Estimate */}
        <section
          className="anim-fade-up relative focus-within:z-20 rounded-[20px] border p-5"
          style={{
            backgroundColor: "var(--md-sys-color-surface-container-low)",
            borderColor: "rgba(208, 188, 255, 0.08)",
          }}
        >
          <div className="mb-3 flex flex-wrap items-center justify-between gap-2">
            <div className="flex items-center gap-2">
              <Video size={17} style={{ color: "var(--md-sys-color-primary)" }} />
              <h3 className="text-[15px] font-semibold">Видео и буфер отката</h3>
            </div>
            <div
              className="inline-flex items-center gap-2 rounded-full border px-3 py-1 text-[12.5px] font-semibold tabular-nums"
              style={{
                backgroundColor: "var(--md-sys-color-surface-container-high)",
                borderColor: "rgba(208, 188, 255, 0.25)",
                color: "var(--md-sys-color-primary)",
              }}
            >
              ≈ {ramEst.estimated_mb} МБ ОЗУ
              <span className="font-normal text-[#CAC4D0]">
                ({ramEst.percent_of_ram}% · ~{ramEst.effective_mbps} Мбит/с)
              </span>
            </div>
          </div>

          <div
            className="divide-y divide-[rgba(208,188,255,0.10)]"
          >
            <SettingRow
              title="Длительность отката"
              description={
                config.buffer_mode === "low_ram"
                  ? "В ОЗУ держится только активная 1 с — остальное во временном кэше (автоудаление)"
                  : "Буфер хранится только в оперативной памяти (не изнашивает SSD)"
              }
              control={
                <div className="flex flex-wrap justify-end gap-1">
                  {BUFFER_OPTIONS.map((sec) => (
                    <button
                      key={sec}
                      type="button"
                      onClick={() => patch({ buffer_seconds: sec })}
                      className="m3-state h-8 rounded-full border px-2.5 text-[12px] font-medium"
                      style={{
                        backgroundColor:
                          config.buffer_seconds === sec
                            ? "var(--md-sys-color-primary-container)"
                            : "transparent",
                        color:
                          config.buffer_seconds === sec
                            ? "var(--md-sys-color-on-primary-container)"
                            : "var(--md-sys-color-on-surface-variant)",
                        borderColor:
                          config.buffer_seconds === sec
                            ? "transparent"
                            : "var(--md-sys-color-outline-variant)",
                      }}
                    >
                      {formatBufferLabel(sec)}
                    </button>
                  ))}
                </div>
              }
            />

            <SettingRow
              title="Режим буфера"
              description="«Ультра-низкое ОЗУ» работает как ShadowPlay (~10–25 МБ ОЗУ даже на 5 мин 1440p120)"
              control={
                <M3Select<BufferMode>
                  className="min-w-[260px]"
                  value={config.buffer_mode}
                  ariaLabel="Режим буфера"
                  onChange={(v) => patch({ buffer_mode: v })}
                  options={[
                    { value: "ram", label: "Только ОЗУ (0 износа SSD)" },
                    { value: "low_ram", label: "Ультра-низкое ОЗУ (как ShadowPlay)" },
                  ]}
                />
              }
            />

            <SettingRow
              title="Сжимать без потери качества"
              description="Аппаратный AV1 / HEVC NVENC (CQ 22–25) — вес ~в 2 раза меньше при визуально той же картинке"
              control={
                <M3Switch
                  checked={config.compress_lossless}
                  onChange={(v) => patch({ compress_lossless: v })}
                  label="Сжимать без потери качества"
                />
              }
            />

            <SettingRow
              title="Не дублировать прошлый откат"
              description="Если нажать откат повторно раньше конца буфера, сохранится только новый отрезок"
              control={
                <M3Switch
                  checked={config.no_duplicate_replay}
                  onChange={(v) => patch({ no_duplicate_replay: v })}
                  label="Не дублировать прошлый откат"
                />
              }
            />

            <SettingRow
              title="Монитор"
              control={
                <M3Select
                  className="min-w-[260px]"
                  value={config.monitor_index}
                  ariaLabel="Монитор"
                  onChange={(v) => patch({ monitor_index: v })}
                  options={hardware.monitors.map((m) => ({
                    value: m.index,
                    label: `${m.name} · ${m.width}×${m.height}`,
                  }))}
                />
              }
            />

            <SettingRow
              title="Разрешение записи"
              control={
                <M3Select<ResolutionPref>
                  className="min-w-[160px]"
                  value={config.resolution}
                  ariaLabel="Разрешение записи"
                  onChange={(v) => patch({ resolution: v })}
                  options={[
                    { value: "native", label: "Родное" },
                    { value: "p1440", label: "1440p" },
                    { value: "p1080", label: "1080p" },
                    { value: "p720", label: "720p" },
                  ]}
                />
              }
            />

            <SettingRow
              title="Частота кадров (FPS)"
              control={
                  <div className="flex flex-wrap justify-end gap-1">
                  {FPS_OPTIONS.map((f) => (
                    <button
                      key={f}
                      type="button"
                      onClick={() => patch({ fps: f })}
                      className="m3-state h-8 rounded-full border px-2.5 text-[12px] font-medium tabular-nums"
                      style={{
                        backgroundColor:
                          config.fps === f
                            ? "var(--md-sys-color-primary-container)"
                            : "transparent",
                        color:
                          config.fps === f
                            ? "var(--md-sys-color-on-primary-container)"
                            : "var(--md-sys-color-on-surface-variant)",
                        borderColor:
                          config.fps === f
                            ? "transparent"
                            : "var(--md-sys-color-outline-variant)",
                      }}
                    >
                      {f}
                    </button>
                  ))}
                  </div>
              }
            />

            {showHdrFpsWarning && (
              <div
                className="mb-3 mt-1 flex items-start gap-2 rounded-[14px] border px-3.5 py-2.5 text-[12px] leading-snug"
                style={{
                  backgroundColor: "rgba(255, 183, 77, 0.08)",
                  borderColor: "rgba(255, 183, 77, 0.28)",
                  color: "#FFD8A8",
                }}
              >
                <AlertTriangle size={15} className="mt-0.5 shrink-0" />
                <span>
                  При активном HDR Windows захват 16-битного кадра через ffmpeg упирается
                  в ≈ 48–50 FPS (OpenCL, ровный темп без провалов и засветов). Для честных
                  120–240 FPS без нагрузки на PCIe отключите HDR (Win+Alt+B).
                </span>
              </div>
            )}

            <SettingRow
              title="Кодек"
              description="Auto выбирает AV1 NVENC (при поддержке), затем HEVC / H.264"
              control={
                <M3Select<CodecPref>
                  className="min-w-[165px]"
                  value={config.codec}
                  ariaLabel="Кодек"
                  onChange={(v) => patch({ codec: v })}
                  options={[
                    { value: "auto", label: "Auto" },
                    { value: "av1", label: "AV1" },
                    { value: "hevc", label: "HEVC (H.265)" },
                    { value: "h264", label: "H.264" },
                  ]}
                />
              }
            />

            <SettingRow
              title="Качество / Битрейт"
              control={
                <div className="flex items-center gap-2">
                  <M3Select<QualityPreset>
                    className="min-w-[175px]"
                    value={config.quality_preset}
                    ariaLabel="Качество или битрейт"
                    onChange={(v) => patch({ quality_preset: v })}
                    options={[
                      { value: "high", label: "Высокое (CQ 21)" },
                      { value: "balanced", label: "Баланс (CQ 24)" },
                      { value: "compact", label: "Компакт (CQ 28)" },
                      { value: "custom", label: "Свой битрейт" },
                    ]}
                  />
                  {config.quality_preset === "custom" && (
                    <div className="flex items-center gap-1.5">
                      <input
                        type="number"
                        min={2}
                        max={200}
                        value={config.manual_bitrate_mbps}
                        onChange={(e) =>
                          patch({ manual_bitrate_mbps: Math.max(2, Math.min(200, Number(e.target.value) || 12)) })
                        }
                        className="w-16 rounded-[10px] border px-2 py-1.5 text-center text-[13px] outline-none"
                        style={{
                          backgroundColor: "var(--md-sys-color-surface-container-high)",
                          borderColor: "var(--md-sys-color-outline-variant)",
                          color: "var(--md-sys-color-on-surface)",
                        }}
                      />
                      <span className="text-[12px] text-[#CAC4D0]">Мбит/с</span>
                    </div>
                  )}
                </div>
              }
            />

            <SettingRow
              title="Режим 4:3 / нестандартных разрешений"
              description="Корректная обработка CS2 Stretched (1280×960 / 1440×1080) без чёрных полос"
              control={
                <M3Select<AspectMode>
                  className="min-w-[260px]"
                  value={config.aspect_mode}
                  ariaLabel="Режим 4:3"
                  onChange={(v) => patch({ aspect_mode: v })}
                  options={[
                    { value: "stretch16x9", label: "Растянуть до 16:9 (CS2 Stretched)" },
                    { value: "original", label: "Оригинальные пропорции" },
                  ]}
                />
              }
            />
          </div>
        </section>

        {/* Audio Section */}
        <section
          className="anim-fade-up relative focus-within:z-20 rounded-[20px] border p-5"
          style={{
            backgroundColor: "var(--md-sys-color-surface-container-low)",
            borderColor: "rgba(208, 188, 255, 0.08)",
          }}
        >
          <div className="mb-3 flex items-center gap-2">
            <Volume2 size={17} style={{ color: "var(--md-sys-color-primary)" }} />
            <h3 className="text-[15px] font-semibold">Раздельный звук (WASAPI)</h3>
          </div>

          <div
            className="divide-y divide-[rgba(208,188,255,0.10)]"
          >
            <SettingRow
              title="Источники записи"
              description="Микрофон пишется во 2-ю дорожку: слышно в плеере ouClip и при экспорте/отправке (обычный плеер Windows играет только 1-ю)"
              control={
                <M3Select<AudioMode>
                  className="min-w-[250px]"
                  value={config.audio_mode}
                  ariaLabel="Источники записи"
                  onChange={(v) => patch({ audio_mode: v })}
                  options={[
                    { value: "system_and_mic", label: "Система + микрофон (2 дорожки)" },
                    { value: "system_only", label: "Только система (1 дорожка)" },
                  ]}
                />
              }
            />

            <SettingRow
              title="Устройство вывода (Loopback)"
              control={
                <M3Select
                  className="min-w-[260px] max-w-[320px]"
                  value={config.system_device_id ?? ""}
                  ariaLabel="Устройство вывода"
                  onChange={(v) => patch({ system_device_id: v || null })}
                  options={[
                    { value: "", label: "По умолчанию (система)" },
                    ...audioOutputs.map((d) => ({ value: d.id, label: d.name })),
                  ]}
                />
              }
            />

            {config.audio_mode === "system_and_mic" && (
              <>
                <SettingRow
                  title="Микрофон"
                  control={
                    <M3Select
                      className="min-w-[260px] max-w-[320px]"
                      value={config.mic_device_id ?? ""}
                      ariaLabel="Микрофон"
                      onChange={(v) => patch({ mic_device_id: v || null })}
                      options={[
                        { value: "", label: "По умолчанию (система)" },
                        ...audioInputs.map((d) => ({ value: d.id, label: d.name })),
                      ]}
                    />
                  }
                />

                <SettingRow
                  title="Шумоподавление микрофона"
                  description="Встроенная нейросеть RNNoise (офлайн, 0% CPU в играх) — можно записать 5 с и сравнить A/B"
                  control={
                    <M3Select<MicDenoise>
                      className="min-w-[260px]"
                      value={config.mic_denoise}
                      ariaLabel="Шумоподавление микрофона"
                      onChange={(v) => void handleDenoiseChange(v)}
                      options={[
                        { value: "off", label: "Выключено" },
                        { value: "light", label: "Лёгкое (гул ПК)" },
                        { value: "medium", label: "Баланс (RNNoise)" },
                        { value: "strong", label: "Сильное (студийное, RNNoise)" },
                        { value: "krisp", label: "ИИ-подавление (как Krisp)" },
                      ]}
                    />
                  }
                />

                <div className="flex flex-wrap items-center justify-between gap-2 py-3">
                  <div className="text-[12px]" style={{ color: "var(--md-sys-color-on-surface-variant)" }}>
                    {micRecording
                      ? `Идёт запись микрофона… осталось ${micCountdown} с`
                      : micRendering
                        ? "Применение фильтра…"
                        : micPreview
                          ? "Сравните звучание; смена режима обновляет фильтр мгновенно"
                          : "Запишите короткий образец, чтобы проверить уровень шумоподавления"}
                  </div>
                  <div className="flex flex-wrap items-center gap-1.5">
                    <button
                      type="button"
                      disabled={micRecording}
                      onClick={() => void handleRecordMicPreview()}
                      className="m3-state inline-flex h-8 items-center gap-1.5 rounded-full border px-3 text-[12px] font-medium"
                      style={{
                        backgroundColor: micRecording
                          ? "rgba(242, 184, 181, 0.16)"
                          : "var(--md-sys-color-surface-container-high)",
                        borderColor: micRecording
                          ? "rgba(242, 184, 181, 0.45)"
                          : "var(--md-sys-color-outline-variant)",
                        color: micRecording
                          ? "var(--md-sys-color-error)"
                          : "var(--md-sys-color-on-surface)",
                      }}
                    >
                      <Mic size={13} />
                      {micRecording ? `Запись ${micCountdown} с…` : "Тест (5 с)"}
                    </button>

                    {micPreview && (
                      <>
                        <button
                          type="button"
                          onClick={() => playMicPreview("raw")}
                          className="m3-state inline-flex h-8 items-center gap-1.5 rounded-full border px-3 text-[12px] font-medium"
                          style={{
                            backgroundColor:
                              micPlayingMode === "raw"
                                ? "var(--md-sys-color-secondary-container)"
                                : "transparent",
                            borderColor:
                              micPlayingMode === "raw"
                                ? "transparent"
                                : "var(--md-sys-color-outline-variant)",
                            color:
                              micPlayingMode === "raw"
                                ? "var(--md-sys-color-on-secondary-container)"
                                : "var(--md-sys-color-on-surface-variant)",
                          }}
                        >
                          {micPlayingMode === "raw" ? (
                            <Square size={11} fill="currentColor" />
                          ) : (
                            <Play size={11} fill="currentColor" />
                          )}
                          Оригинал
                        </button>

                        <button
                          type="button"
                          disabled={micRendering}
                          onClick={() => playMicPreview("filtered")}
                          className="m3-state inline-flex h-8 items-center gap-1.5 rounded-full px-3 text-[12px] font-medium"
                          style={{
                            backgroundColor:
                              micPlayingMode === "filtered"
                                ? "var(--md-sys-color-primary)"
                                : "var(--md-sys-color-primary-container)",
                            color:
                              micPlayingMode === "filtered"
                                ? "var(--md-sys-color-on-primary)"
                                : "var(--md-sys-color-on-primary-container)",
                          }}
                        >
                          {micPlayingMode === "filtered" ? (
                            <Square size={11} fill="currentColor" />
                          ) : (
                            <Play size={11} fill="currentColor" />
                          )}
                          С фильтром
                        </button>
                      </>
                    )}
                  </div>
                  <audio
                    ref={micAudioRef}
                    crossOrigin="anonymous"
                    onEnded={() => setMicPlayingMode(null)}
                    className="hidden"
                  />
                </div>
              </>
            )}

            <SettingRow
              title="Громкость по умолчанию"
              control={
                <div className="flex flex-wrap items-center gap-4">
                  <label className="flex items-center gap-2 text-[12px] text-[#CAC4D0]">
                    Система
                    <input
                      type="range"
                      min={0}
                      max={2}
                      step={0.05}
                      value={config.default_system_volume}
                      onChange={(e) => patch({ default_system_volume: parseFloat(e.target.value) })}
                      className="m3-slider w-20"
                    />
                    <span className="w-8 tabular-nums">
                      {Math.round(config.default_system_volume * 100)}%
                    </span>
                  </label>
                  {config.audio_mode === "system_and_mic" && (
                    <label className="flex items-center gap-2 text-[12px] text-[#CAC4D0]">
                      Микрофон
                      <input
                        type="range"
                        min={0}
                        max={3}
                        step={0.05}
                        value={config.default_mic_volume}
                        onChange={(e) => patch({ default_mic_volume: parseFloat(e.target.value) })}
                        className="m3-slider w-20"
                      />
                      <span className="w-8 tabular-nums">
                        {Math.round(config.default_mic_volume * 100)}%
                      </span>
                    </label>
                  )}
                </div>
              }
            />
          </div>
        </section>

        {/* System, Hotkeys, Overlay & Storage */}
        <section
          className="anim-fade-up relative focus-within:z-20 rounded-[20px] border p-5"
          style={{
            backgroundColor: "var(--md-sys-color-surface-container-low)",
            borderColor: "rgba(208, 188, 255, 0.08)",
          }}
        >
          <div className="mb-3 flex items-center gap-2">
            <HardDrive size={17} style={{ color: "var(--md-sys-color-primary)" }} />
            <h3 className="text-[15px] font-semibold">Система, хоткеи и хранилище</h3>
          </div>

          <div
            className="divide-y divide-[rgba(208,188,255,0.10)]"
          >
            <SettingRow
              title="Невидимый на записи оверлей"
              description="WDA_EXCLUDEFROMCAPTURE · всплывает на 2 сек без звука и без постоянных точек"
              control={
                <div className="flex items-center gap-3">
                  <button
                    type="button"
                    onClick={() => void ipc.testOverlay()}
                    className="m3-state inline-flex h-7 items-center gap-1 rounded-full border px-2.5 text-[12px]"
                    style={{
                      borderColor: "var(--md-sys-color-outline-variant)",
                      color: "var(--md-sys-color-on-surface-variant)",
                      backgroundColor: "transparent",
                    }}
                  >
                    <Eye size={12} />
                    Тест
                  </button>
                  <M3Switch
                    checked={config.show_overlay}
                    onChange={(v) => patch({ show_overlay: v })}
                    label="Невидимый на записи оверлей"
                  />
                </div>
              }
            />

            <SettingRow
              title="Автозапуск с Windows"
              control={
                <M3Switch
                  checked={config.autostart}
                  onChange={(v) => patch({ autostart: v })}
                  label="Автозапуск с Windows"
                />
              }
            />

            <SettingRow
              title="Запускать свёрнутым в трей"
              control={
                <M3Switch
                  checked={config.start_minimized}
                  onChange={(v) => patch({ start_minimized: v })}
                  label="Запускать свёрнутым в трей"
                />
              }
            />

            <SettingRow
              title="Лимит файла для Discord (МБ)"
              control={
                <div className="flex items-center gap-1.5">
                  {DISCORD_PRESETS.map((lim) => (
                    <button
                      key={lim}
                      type="button"
                      onClick={() => patch({ discord_limit_mb: lim })}
                      className="m3-state h-8 rounded-full border px-2.5 text-[12px] font-medium"
                      style={{
                        backgroundColor:
                          Math.abs(config.discord_limit_mb - lim) < 0.05
                            ? "var(--md-sys-color-primary-container)"
                            : "transparent",
                        color:
                          Math.abs(config.discord_limit_mb - lim) < 0.05
                            ? "var(--md-sys-color-on-primary-container)"
                            : "var(--md-sys-color-on-surface-variant)",
                        borderColor:
                          Math.abs(config.discord_limit_mb - lim) < 0.05
                            ? "transparent"
                            : "var(--md-sys-color-outline-variant)",
                      }}
                    >
                      {String(lim).replace(".", ",")} МБ
                    </button>
                  ))}
                  <input
                    type="number"
                    step={0.5}
                    min={2}
                    max={500}
                    value={config.discord_limit_mb}
                    onChange={(e) =>
                      patch({
                        discord_limit_mb: Math.max(
                          2,
                          Math.min(500, parseFloat(e.target.value) || 19.5)
                        ),
                      })
                    }
                    className="w-16 rounded-[10px] border px-2 py-1 text-center text-[12.5px] outline-none"
                    style={{
                      backgroundColor: "var(--md-sys-color-surface-container-high)",
                      borderColor: "var(--md-sys-color-outline-variant)",
                      color: "var(--md-sys-color-on-surface)",
                    }}
                  />
                </div>
              }
            />

            <div className="py-3">
              <div className="flex flex-wrap items-center justify-between gap-3">
                <div className="min-w-0">
                  <div
                    className="text-[14px] font-medium leading-snug"
                    style={{ color: "var(--md-sys-color-on-surface)" }}
                  >
                    Глобальные хоткеи
                  </div>
                  <div
                    className="mt-0.5 text-[12.5px] leading-snug"
                    style={{ color: "var(--md-sys-color-on-surface-variant)" }}
                  >
                    Нажми кнопку и зажми нужные клавиши (Esc — отмена)
                  </div>
                </div>
                <div className="flex flex-wrap justify-end gap-2.5">
                  <HotkeyRecorder
                    label="Откат"
                    value={config.replay_hotkey}
                    hasConflict={hotkeyWarnings.some((w) => w.startsWith("Откат"))}
                    onChange={(v) => onUpdateHotkeys({ ...config, replay_hotkey: v })}
                  />
                  <HotkeyRecorder
                    label="Запись"
                    value={config.record_hotkey}
                    hasConflict={hotkeyWarnings.some((w) => w.startsWith("Запись"))}
                    onChange={(v) => onUpdateHotkeys({ ...config, record_hotkey: v })}
                  />
                  <HotkeyRecorder
                    label="Буфер"
                    value={config.toggle_buffer_hotkey}
                    hasConflict={hotkeyWarnings.some((w) => w.startsWith("Буфер"))}
                    onChange={(v) => onUpdateHotkeys({ ...config, toggle_buffer_hotkey: v })}
                  />
                </div>
              </div>
              {hotkeyWarnings.length > 0 && (
                <div
                  className="mt-2.5 space-y-1 rounded-[12px] border px-3.5 py-2 text-[12px]"
                  style={{
                    backgroundColor: "rgba(140, 29, 24, 0.24)",
                    borderColor: "rgba(242, 184, 181, 0.35)",
                    color: "var(--md-sys-color-error)",
                  }}
                >
                  {hotkeyWarnings.map((w, idx) => (
                    <div key={idx} className="flex items-center gap-2">
                      <AlertTriangle size={13} className="shrink-0" />
                      <span>{w}</span>
                    </div>
                  ))}
                </div>
              )}
            </div>

            <SettingRow
              title="Папка клипов"
              description={config.clips_dir}
              control={
                <div className="flex items-center gap-2">
                  <button
                    type="button"
                    onClick={() => void pickClipsFolder()}
                    className="m3-state inline-flex h-8 items-center gap-1.5 rounded-full border px-3 text-[12.5px]"
                    style={{
                      borderColor: "var(--md-sys-color-outline-variant)",
                      color: "var(--md-sys-color-on-surface)",
                      backgroundColor: "var(--md-sys-color-surface-container-high)",
                    }}
                  >
                    Изменить
                  </button>
                  <button
                    type="button"
                    onClick={() => void ipc.openClipFolder()}
                    aria-label="Открыть папку клипов"
                    className="m3-state inline-flex h-8 w-8 items-center justify-center rounded-full border"
                    style={{
                      borderColor: "var(--md-sys-color-outline-variant)",
                      color: "var(--md-sys-color-on-surface-variant)",
                      backgroundColor: "transparent",
                    }}
                  >
                    <FolderOpen size={14} />
                  </button>
                </div>
              }
            />

            <SettingRow
              title="Автоудаление старых клипов"
              description="При превышении лимита места на диске"
              control={
                <div className="flex items-center gap-3">
                  {config.auto_cleanup && (
                    <label className="flex items-center gap-1.5 text-[12.5px] text-[#CAC4D0]">
                      <input
                        type="number"
                        min={5}
                        max={2000}
                        value={config.max_storage_gb}
                        onChange={(e) =>
                          patch({ max_storage_gb: Math.max(5, Number(e.target.value) || 50) })
                        }
                        className="w-16 rounded-[10px] border px-2 py-1 text-center outline-none"
                        style={{
                          backgroundColor: "var(--md-sys-color-surface-container-high)",
                          borderColor: "var(--md-sys-color-outline-variant)",
                          color: "var(--md-sys-color-on-surface)",
                        }}
                      />
                      ГБ
                    </label>
                  )}
                  <M3Switch
                    checked={config.auto_cleanup}
                    onChange={(v) => patch({ auto_cleanup: v })}
                    label="Автоудаление старых клипов"
                  />
                </div>
              }
            />
          </div>
        </section>

        {/* About & Updates */}
        <section
          className="anim-fade-up relative focus-within:z-20 rounded-[20px] border p-5"
          style={{
            backgroundColor: "var(--md-sys-color-surface-container-low)",
            borderColor: "rgba(208, 188, 255, 0.08)",
          }}
        >
          <div className="flex flex-wrap items-center justify-between gap-4">
            <div>
              <h3 className="text-[15px] font-semibold">О программе и обновления</h3>
              <p
                className="mt-0.5 text-[12.5px]"
                style={{ color: "var(--md-sys-color-on-surface-variant)" }}
              >
                ouClip v{appVersion} · ffmpeg {hardware.ffmpeg_version ?? "не найден"} ·{" "}
                {updateInfo?.has_update
                  ? `Доступна новая версия v${updateInfo.latest_version}`
                  : "Установлена актуальная версия"}
              </p>
            </div>
            <div className="flex items-center gap-2">
              <button
                type="button"
                onClick={onOpenWhatsNew}
                className="m3-state inline-flex h-9 items-center rounded-full border px-4 text-[12.5px] font-medium"
                style={{
                  borderColor: "var(--md-sys-color-outline-variant)",
                  color: "var(--md-sys-color-on-surface)",
                  backgroundColor: "transparent",
                }}
              >
                Что нового
              </button>
              <button
                type="button"
                disabled={checkingUpdate}
                onClick={() => void runUpdateCheck()}
                className="m3-state inline-flex h-9 items-center gap-2 rounded-full px-4 text-[12.5px] font-semibold"
                style={{
                  backgroundColor: "var(--md-sys-color-secondary-container)",
                  color: "var(--md-sys-color-on-secondary-container)",
                }}
              >
                <RefreshCw size={14} className={checkingUpdate ? "animate-spin" : ""} />
                {checkingUpdate ? "Проверка…" : "Проверить обновления"}
              </button>
            </div>
          </div>
        </section>
      </div>
    </div>
  );
}
