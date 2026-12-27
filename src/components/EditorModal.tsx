import { useEffect, useRef, useState } from "react";
import {
  Camera,
  Check,
  Copy,
  Crop,
  Film,
  FolderOpen,
  Maximize2,
  MessageSquareShare,
  Mic,
  MicOff,
  Minimize2,
  Pause,
  Play,
  RotateCcw,
  Save,
  Send,
  Shrink,
  Trash2,
  Volume2,
  X,
} from "lucide-react";
import { CropOverlay, CropToolbar, type CropPreset } from "./CropOverlay";
import { TrimTimeline } from "./TrimTimeline";
import {
  formatBytes,
  formatDurationPrecise,
  formatTimeHM,
  humanEncoderLabel,
} from "../lib/format";
import { ipc } from "../lib/ipc";
import type { AudioTracksPayload, ClipMeta, CropRect } from "../types";

interface EditorModalProps {
  clip: ClipMeta;
  discordLimitMb: number;
  onClose: () => void;
  onClipUpdated: (clip: ClipMeta) => void;
  onNewClipCreated: (clip: ClipMeta) => void;
  onDelete: (clip: ClipMeta) => void;
  onToast: (text: string, tone?: "default" | "success" | "error") => void;
}

const FULL_CROP: CropRect = { x: 0, y: 0, w: 1, h: 1 };

export function EditorModal({
  clip,
  discordLimitMb,
  onClose,
  onClipUpdated,
  onNewClipCreated,
  onDelete,
  onToast,
}: EditorModalProps) {
  const videoRef = useRef<HTMLVideoElement>(null);
  const sysAudioRef = useRef<HTMLAudioElement>(null);
  const micAudioRef = useRef<HTMLAudioElement>(null);
  const audioCtxRef = useRef<AudioContext | null>(null);
  const sysGainRef = useRef<GainNode | null>(null);
  const micGainRef = useRef<GainNode | null>(null);

  const [playing, setPlaying] = useState(false);
  const [duration, setDuration] = useState(Math.max(0.5, clip.duration_sec));
  const [currentTime, setCurrentTime] = useState(0);
  const [trimStart, setTrimStart] = useState(0);
  const [trimEnd, setTrimEnd] = useState(Math.max(0.5, clip.duration_sec));

  const [cropActive, setCropActive] = useState(false);
  const [cropPreset, setCropPreset] = useState<CropPreset>("free");
  const [crop, setCrop] = useState<CropRect>(FULL_CROP);

  const [micMuted, setMicMuted] = useState(clip.mic_muted);
  const [sysVolume, setSysVolume] = useState(clip.sys_volume);
  const [micVolume, setMicVolume] = useState(clip.mic_volume);
  const [tracks, setTracks] = useState<AudioTracksPayload | null>(null);
  const [tracksLoading, setTracksLoading] = useState(false);

  const [editingGame, setEditingGame] = useState(false);
  const [gameDraft, setGameDraft] = useState(clip.game);
  const [busyAction, setBusyAction] = useState<string | null>(null);
  const [isFullscreen, setIsFullscreen] = useState(false);
  const isFullscreenRef = useRef(false);

  const setFullscreenMode = (next: boolean) => {
    isFullscreenRef.current = next;
    setIsFullscreen(next);
    void ipc.setFullscreen(next);
  };

  useEffect(() => {
    return () => {
      if (isFullscreenRef.current) {
        void ipc.setFullscreen(false);
      }
    };
  }, []);

  const audioDirty =
    micMuted !== clip.mic_muted ||
    Math.abs(sysVolume - clip.sys_volume) > 0.01 ||
    Math.abs(micVolume - clip.mic_volume) > 0.01;

  // Prepare dual-track audio streams via fast `-c copy` extraction if clip has 2 tracks.
  useEffect(() => {
    let cancelled = false;
    if (!clip.has_mic_track) {
      setTracks({ has_mic_track: false, system_url: null, mic_url: null });
      return;
    }
    setTracksLoading(true);
    ipc
      .prepareAudioTracks(clip.id)
      .then((res) => {
        if (!cancelled) setTracks(res);
      })
      .catch((err) => {
        if (!cancelled) onToast(`Не удалось загрузить 2 дорожки: ${err}`, "error");
      })
      .finally(() => {
        if (!cancelled) setTracksLoading(false);
      });
    return () => {
      cancelled = true;
    };
  }, [clip.id, clip.has_mic_track, onToast]);

  // Wire Web Audio GainNodes for live >100% boost and instant mic mute toggling.
  useEffect(() => {
    if (!tracks?.has_mic_track || !tracks.system_url || !tracks.mic_url) return;
    const sysEl = sysAudioRef.current;
    const micEl = micAudioRef.current;
    if (!sysEl || !micEl || audioCtxRef.current) return;

    try {
      const ctx = new AudioContext();
      const sSrc = ctx.createMediaElementSource(sysEl);
      const mSrc = ctx.createMediaElementSource(micEl);
      const sGain = ctx.createGain();
      const mGain = ctx.createGain();
      sSrc.connect(sGain).connect(ctx.destination);
      mSrc.connect(mGain).connect(ctx.destination);
      audioCtxRef.current = ctx;
      sysGainRef.current = sGain;
      micGainRef.current = mGain;
      sGain.gain.value = sysVolume;
      mGain.gain.value = micMuted ? 0 : micVolume;
    } catch {
      // Fallback to direct HTMLMediaElement volume if AudioContext cannot bind.
    }

    return () => {
      if (audioCtxRef.current) {
        void audioCtxRef.current.close();
        audioCtxRef.current = null;
        sysGainRef.current = null;
        micGainRef.current = null;
      }
    };
  }, [tracks]);

  useEffect(() => {
    if (sysGainRef.current) {
      sysGainRef.current.gain.value = sysVolume;
    } else if (sysAudioRef.current) {
      sysAudioRef.current.volume = Math.min(1, Math.max(0, sysVolume));
    }
    if (micGainRef.current) {
      micGainRef.current.gain.value = micMuted ? 0 : micVolume;
    } else if (micAudioRef.current) {
      micAudioRef.current.muted = micMuted;
      micAudioRef.current.volume = Math.min(1, Math.max(0, micVolume));
    }
    if (!tracks?.has_mic_track && videoRef.current) {
      videoRef.current.volume = Math.min(1, Math.max(0, sysVolume));
    }
  }, [sysVolume, micVolume, micMuted, tracks?.has_mic_track]);

  // Keyboard shortcuts inside editor (Space = play/pause, F = fullscreen, Esc = exit fullscreen / close).
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      const tag = (e.target as HTMLElement | null)?.tagName;
      if (tag === "INPUT" || tag === "TEXTAREA") return;
      if (e.key === "Escape") {
        if (isFullscreen) {
          setFullscreenMode(false);
        } else {
          onClose();
        }
        return;
      }
      if (e.key.toLowerCase() === "f") {
        e.preventDefault();
        setFullscreenMode(!isFullscreen);
        return;
      }
      if (e.key === " ") {
        e.preventDefault();
        togglePlay();
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  });

  const syncAudioTo = (time: number, forceSeek = false) => {
    if (!tracks?.has_mic_track) return;
    for (const el of [sysAudioRef.current, micAudioRef.current]) {
      if (!el) continue;
      // Never try to seek past an audio track's own EOF (prevents pause/resume stalls on older clips).
      const hasDur = Number.isFinite(el.duration) && el.duration > 0;
      if (hasDur && time >= el.duration - 0.05) {
        if (!el.paused) el.pause();
        continue;
      }
      if (forceSeek || Math.abs(el.currentTime - time) > 0.06) {
        try {
          el.currentTime = time;
        } catch {
          // Ignore before metadata loaded
        }
      }
    }
  };

  const togglePlay = () => {
    const v = videoRef.current;
    if (!v) return;
    if (audioCtxRef.current?.state === "suspended") {
      void audioCtxRef.current.resume().catch(() => {});
    }
    if (v.paused) {
      const target =
        v.currentTime < trimStart || v.currentTime >= trimEnd - 0.05
          ? trimStart
          : v.currentTime;
      if (Math.abs(v.currentTime - target) > 0.02) {
        v.currentTime = target;
      }
      syncAudioTo(target, true);
      void v.play().catch(() => {});
      if (tracks?.has_mic_track) {
        for (const el of [sysAudioRef.current, micAudioRef.current]) {
          if (!el) continue;
          const hasDur = Number.isFinite(el.duration) && el.duration > 0;
          if (!hasDur || target < el.duration - 0.05) {
            void el.play().catch(() => {});
          }
        }
      }
      setPlaying(true);
    } else {
      v.pause();
      sysAudioRef.current?.pause();
      micAudioRef.current?.pause();
      setPlaying(false);
    }
  };

  const handleSeek = (t: number) => {
    const v = videoRef.current;
    if (!v) return;
    const clamped = Math.max(0, Math.min(duration, t));
    v.currentTime = clamped;
    setCurrentTime(clamped);
    syncAudioTo(clamped, true);
  };

  const handleTimeUpdate = () => {
    const v = videoRef.current;
    if (!v) return;
    const t = v.currentTime;
    setCurrentTime(t);
    if (!v.paused) {
      syncAudioTo(t, false);
      if (t >= trimEnd) {
        v.pause();
        sysAudioRef.current?.pause();
        micAudioRef.current?.pause();
        v.currentTime = trimStart;
        syncAudioTo(trimStart, true);
        setPlaying(false);
      }
    }
  };

  const handleSaveAudioState = async (overrideMuted?: boolean) => {
    const nextMuted = overrideMuted ?? micMuted;
    setMicMuted(nextMuted);
    try {
      const updated = await ipc.saveClipAudioState(clip.id, nextMuted, sysVolume, micVolume);
      onClipUpdated(updated);
      onToast(
        nextMuted
          ? "Микрофон выключен (оригинал сохранён — можно вернуть)"
          : "Состояние звука сохранено",
        "success"
      );
    } catch (e) {
      onToast(`Ошибка сохранения: ${e}`, "error");
    }
  };

  const handleRenameSubmit = async () => {
    setEditingGame(false);
    const trimmed = gameDraft.trim();
    if (!trimmed || trimmed === clip.game) {
      setGameDraft(clip.game);
      return;
    }
    try {
      const updated = await ipc.renameClipGame(clip.id, trimmed);
      onClipUpdated(updated);
    } catch (e) {
      onToast(`${e}`, "error");
      setGameDraft(clip.game);
    }
  };

  const handleSelectCropPreset = (preset: CropPreset) => {
    setCropPreset(preset);
    setCropActive(true);
    const aspect = (clip.width || 16) / (clip.height || 9);
    if (preset === "free") {
      if (!cropActive) setCrop({ x: 0.1, y: 0.1, w: 0.8, h: 0.8 });
      return;
    }
    const target = preset === "16:9" ? 16 / 9 : preset === "9:16" ? 9 / 16 : 1;
    let w = 0.85;
    let h = (w * aspect) / target;
    if (h > 0.9) {
      h = 0.9;
      w = (h * target) / aspect;
    }
    setCrop({ x: (1 - w) / 2, y: (1 - h) / 2, w, h });
  };

  const handleResetCrop = () => {
    setCrop(FULL_CROP);
    setCropPreset("free");
    setCropActive(false);
  };

  const runExport = async (mode: "discord" | "telegram" | "copy" | "save_new" | "gif") => {
    setBusyAction(mode);
    try {
      const res = await ipc.exportClip({
        clip_id: clip.id,
        mode,
        trim_start: trimStart,
        trim_end: trimEnd,
        crop: cropActive ? crop : null,
        mic_muted: micMuted,
        sys_volume: sysVolume,
        mic_volume: micVolume,
        discord_limit_mb: mode === "discord" ? discordLimitMb : null,
      });
      if (res.new_clip) {
        onNewClipCreated(res.new_clip);
      }
      onToast(res.message, "success");
    } catch (e) {
      onToast(`${e}`, "error");
    } finally {
      setBusyAction(null);
    }
  };

  const handleCaptureFrame = async () => {
    setBusyAction("frame");
    try {
      await ipc.captureFrame(clip.id, currentTime);
      onToast("Кадр скопирован в буфер обмена (PNG)", "success");
    } catch (e) {
      onToast(`${e}`, "error");
    } finally {
      setBusyAction(null);
    }
  };

  const handleCompressInPlace = async () => {
    setBusyAction("compress");
    try {
      const [updated, saved] = await ipc.compressClipInPlace(clip.id);
      onClipUpdated(updated);
      onToast(`Сжато! Сэкономлено ${formatBytes(saved)}`, "success");
    } catch (e) {
      onToast(`${e}`, "error");
    } finally {
      setBusyAction(null);
    }
  };

  const videoAspect = (clip.width || 16) / (clip.height || 9);

  return (
    <div
      className={
        isFullscreen
          ? "fixed inset-0 z-[150] flex items-center justify-center bg-black p-0"
          : "fixed inset-0 z-[90] flex items-center justify-center p-4 backdrop-blur-md"
      }
      style={isFullscreen ? undefined : { backgroundColor: "rgba(10, 8, 14, 0.78)" }}
      role="dialog"
      aria-modal="true"
      aria-label={`Редактор клипа ${clip.game}`}
      onClick={isFullscreen ? undefined : onClose}
    >
      <div
        className={
          isFullscreen
            ? "flex h-screen w-screen flex-col overflow-hidden bg-black"
            : "anim-scale-in flex max-h-[95vh] w-full max-w-[1220px] flex-col overflow-hidden rounded-[24px] border"
        }
        style={
          isFullscreen
            ? undefined
            : {
                backgroundColor: "var(--md-sys-color-surface-container-low)",
                borderColor: "rgba(208, 188, 255, 0.16)",
                boxShadow: "var(--md-sys-elevation-3)",
              }
        }
        onClick={(e) => e.stopPropagation()}
      >
        {/* Top bar */}
        {!isFullscreen && (
        <div
          className="flex shrink-0 items-center justify-between gap-4 border-b px-5 py-2.5"
          style={{ borderColor: "var(--md-sys-color-outline-variant)" }}
        >
          <div className="min-w-0 flex-1">
            {editingGame ? (
              <input
                type="text"
                autoFocus
                value={gameDraft}
                onChange={(e) => setGameDraft(e.target.value)}
                onBlur={handleRenameSubmit}
                onKeyDown={(e) => {
                  if (e.key === "Enter") void handleRenameSubmit();
                  if (e.key === "Escape") {
                    setEditingGame(false);
                    setGameDraft(clip.game);
                  }
                }}
                className="w-64 rounded-[10px] border px-2.5 py-1 text-[15px] font-semibold outline-none"
                style={{
                  backgroundColor: "var(--md-sys-color-surface-container-high)",
                  borderColor: "var(--md-sys-color-primary)",
                  color: "var(--md-sys-color-on-surface)",
                }}
              />
            ) : (
              <button
                type="button"
                onClick={() => setEditingGame(true)}
                title="Нажми, чтобы переименовать"
                className="truncate bg-transparent p-0 text-left text-[16px] font-semibold hover:underline"
                style={{ color: "var(--md-sys-color-on-surface)" }}
              >
                {clip.game}
              </button>
            )}
            <div
              className="mt-0.5 flex flex-wrap items-center gap-2 text-[12px]"
              style={{ color: "var(--md-sys-color-on-surface-variant)" }}
            >
              <span>{formatTimeHM(clip.recorded_at)}</span>
              <span>·</span>
              <span className="tabular-nums">{formatBytes(clip.size_bytes)}</span>
              {clip.original_size_bytes && clip.original_size_bytes > clip.size_bytes && (
                <span style={{ color: "var(--md-sys-color-success)" }}>
                  (сжато на {formatBytes(clip.original_size_bytes - clip.size_bytes)})
                </span>
              )}
              <span>·</span>
              <span>
                {clip.width}×{clip.height} · {humanEncoderLabel(clip.codec)}
              </span>
              {clip.has_mic_track && (
                <>
                  <span>·</span>
                  <span style={{ color: "var(--md-sys-color-primary)" }}>
                    2 дорожки (система + микрофон)
                  </span>
                </>
              )}
            </div>
          </div>

          <button
            type="button"
            onClick={onClose}
            aria-label="Закрыть редактор"
            className="m3-state inline-flex h-9 w-9 shrink-0 items-center justify-center rounded-full bg-transparent"
            style={{ color: "var(--md-sys-color-on-surface-variant)" }}
          >
            <X size={20} />
          </button>
        </div>
        )}

        {/* Scrollable body */}
        <div className={isFullscreen ? "flex-1 overflow-hidden p-0" : "m3-scroll flex-1 space-y-2.5 p-3.5"}>
          {/* Video stage — enlarged preview + true fullscreen mode (F or double-click) */}
          <div className={isFullscreen ? "flex h-full w-full flex-col" : "flex flex-col items-center gap-2"}>
            <div
              className={
                isFullscreen
                  ? "relative flex h-screen w-screen flex-col items-center justify-center bg-black"
                  : "relative flex h-[min(50vh,520px)] min-h-[220px] w-full items-center justify-center overflow-hidden rounded-[16px] bg-black"
              }
            >
              <div
                className={
                  isFullscreen
                    ? "relative flex h-full w-full items-center justify-center"
                    : "relative h-full max-w-full"
                }
                style={isFullscreen ? undefined : { aspectRatio: `${videoAspect}` }}
                onDoubleClick={() => setFullscreenMode(!isFullscreen)}
              >
                {clip.video_url ? (
                  <video
                    ref={videoRef}
                    src={clip.video_url}
                    crossOrigin="anonymous"
                    muted={Boolean(tracks?.has_mic_track)}
                    playsInline
                    draggable={false}
                    onClick={togglePlay}
                    onPlay={() => setPlaying(true)}
                    onPause={() => setPlaying(false)}
                    onLoadedMetadata={(e) => {
                      const d = e.currentTarget.duration;
                      if (Number.isFinite(d) && d > 0.2) {
                        setDuration(d);
                        setTrimEnd((prev) => (prev <= 0.5 || prev > d ? d : prev));
                      }
                    }}
                    onTimeUpdate={handleTimeUpdate}
                    onEnded={() => setPlaying(false)}
                    className={
                      isFullscreen
                        ? "max-h-full max-w-full cursor-pointer object-contain"
                        : "h-full w-full cursor-pointer object-contain"
                    }
                  />
                ) : (
                  <div className="flex h-full w-full flex-col items-center justify-center gap-2 bg-[#1D1B20] text-[#CAC4D0]">
                    <Film size={32} className="opacity-60" />
                    <span className="text-[13px]">
                      Предпросмотр доступен в десктопном приложении ouClip
                    </span>
                  </div>
                )}

                {cropActive && !isFullscreen && (
                  <CropOverlay
                    crop={crop}
                    onChange={setCrop}
                    preset={cropPreset}
                    videoAspect={videoAspect}
                  />
                )}
              </div>

              {/* Floating fullscreen controls */}
              {isFullscreen && (
                <div
                  className="absolute bottom-4 left-1/2 flex w-[min(92vw,900px)] -translate-x-1/2 items-center gap-3 rounded-full border px-4 py-2 backdrop-blur-md"
                  style={{
                    backgroundColor: "rgba(20, 18, 24, 0.86)",
                    borderColor: "rgba(208, 188, 255, 0.28)",
                  }}
                >
                  <button
                    type="button"
                    onClick={togglePlay}
                    aria-label={playing ? "Пауза" : "Воспроизвести"}
                    className="m3-state inline-flex h-8 w-8 shrink-0 items-center justify-center rounded-full"
                    style={{
                      backgroundColor: "var(--md-sys-color-primary)",
                      color: "var(--md-sys-color-on-primary)",
                    }}
                  >
                    {playing ? <Pause size={15} /> : <Play size={15} fill="currentColor" />}
                  </button>
                  <input
                    type="range"
                    min={0}
                    max={duration}
                    step={0.05}
                    value={currentTime}
                    onChange={(e) => handleSeek(parseFloat(e.target.value))}
                    className="m3-slider flex-1"
                    aria-label="Перемотка видео"
                  />
                  <span className="shrink-0 text-[12px] tabular-nums text-[#E6E0E9]">
                    {formatDurationPrecise(currentTime)} / {formatDurationPrecise(duration)}
                  </span>
                  {clip.has_mic_track && (
                    <button
                      type="button"
                      onClick={() => setMicMuted((m) => !m)}
                      title={micMuted ? "Включить микрофон" : "Выключить микрофон"}
                      className="m3-state inline-flex h-8 w-8 shrink-0 items-center justify-center rounded-full"
                      style={{
                        backgroundColor: micMuted
                          ? "var(--md-sys-color-error-container)"
                          : "var(--md-sys-color-primary-container)",
                        color: micMuted
                          ? "var(--md-sys-color-on-error-container)"
                          : "var(--md-sys-color-on-primary-container)",
                      }}
                    >
                      {micMuted ? <MicOff size={14} /> : <Mic size={14} />}
                    </button>
                  )}
                  <button
                    type="button"
                    onClick={() => setFullscreenMode(false)}
                    aria-label="Выйти из полноэкранного режима"
                    title="Выйти (Esc / F)"
                    className="m3-state inline-flex h-8 w-8 shrink-0 items-center justify-center rounded-full"
                    style={{
                      backgroundColor: "var(--md-sys-color-surface-container-highest)",
                      color: "var(--md-sys-color-on-surface)",
                    }}
                  >
                    <Minimize2 size={15} />
                  </button>
                </div>
              )}

              {/* Hidden synchronized dual-audio elements */}
              {tracks?.has_mic_track && tracks.system_url && (
                <audio ref={sysAudioRef} src={tracks.system_url} crossOrigin="anonymous" preload="auto" />
              )}
              {tracks?.has_mic_track && tracks.mic_url && (
                <audio ref={micAudioRef} src={tracks.mic_url} crossOrigin="anonymous" preload="auto" />
              )}
            </div>

            {/* Playback + Crop controls */}
            {!isFullscreen && (
            <div className="flex w-full flex-wrap items-center justify-between gap-2">
              <div className="flex items-center gap-2">
                <button
                  type="button"
                  onClick={togglePlay}
                  aria-label={playing ? "Пауза" : "Воспроизвести"}
                  className="m3-state inline-flex h-8 items-center gap-1.5 rounded-full px-3.5 text-[12.5px] font-semibold"
                  style={{
                    backgroundColor: "var(--md-sys-color-primary)",
                    color: "var(--md-sys-color-on-primary)",
                  }}
                >
                  {playing ? <Pause size={14} /> : <Play size={14} fill="currentColor" />}
                  {playing ? "Пауза" : "Играть"}
                </button>
                <span
                  className="text-[12px] tabular-nums"
                  style={{ color: "var(--md-sys-color-on-surface-variant)" }}
                >
                  {formatDurationPrecise(currentTime)} / {formatDurationPrecise(duration)}
                </span>
                <button
                  type="button"
                  onClick={() => setFullscreenMode(true)}
                  title="На весь экран (F или двойной клик)"
                  aria-label="Открыть предпросмотр на весь экран"
                  className="m3-state inline-flex h-8 items-center gap-1.5 rounded-full border px-3 text-[12px] font-medium"
                  style={{
                    backgroundColor: "var(--md-sys-color-surface-container-high)",
                    color: "var(--md-sys-color-on-surface)",
                    borderColor: "var(--md-sys-color-outline-variant)",
                  }}
                >
                  <Maximize2 size={13} />
                  На весь экран
                </button>
              </div>

              <div className="flex flex-wrap items-center gap-2">
                <button
                  type="button"
                  onClick={() => setCropActive((v) => !v)}
                  className="m3-state inline-flex h-8 items-center gap-1.5 rounded-full border px-3 text-[12px] font-medium"
                  style={{
                    backgroundColor: cropActive
                      ? "var(--md-sys-color-secondary-container)"
                      : "transparent",
                    color: cropActive
                      ? "var(--md-sys-color-on-secondary-container)"
                      : "var(--md-sys-color-on-surface-variant)",
                    borderColor: cropActive
                      ? "transparent"
                      : "var(--md-sys-color-outline-variant)",
                  }}
                >
                  <Crop size={14} />
                  Кадрирование
                </button>
                {cropActive && (
                  <CropToolbar
                    preset={cropPreset}
                    active={cropActive}
                    onSelectPreset={handleSelectCropPreset}
                    onReset={handleResetCrop}
                  />
                )}
              </div>
            </div>
            )}
          </div>

          {!isFullscreen && (
          <>
          {/* Trim Timeline */}
          <TrimTimeline
            duration={duration}
            currentTime={currentTime}
            trimStart={trimStart}
            trimEnd={trimEnd}
            onChangeStart={setTrimStart}
            onChangeEnd={setTrimEnd}
            onSeek={handleSeek}
          />

          {/* Audio tracks panel */}
          <div
            className="rounded-[16px] border px-4 py-2.5"
            style={{
              backgroundColor: "var(--md-sys-color-surface-container)",
              borderColor: "var(--md-sys-color-outline-variant)",
            }}
          >
            <div className="flex flex-wrap items-center justify-between gap-3">
              <div className="flex flex-wrap items-center gap-4">
                {/* System Volume */}
                <div className="flex items-center gap-2.5">
                  <Volume2 size={16} style={{ color: "var(--md-sys-color-on-surface-variant)" }} />
                  <span className="text-[12.5px] font-medium">Система</span>
                  <input
                    type="range"
                    min={0}
                    max={2}
                    step={0.05}
                    value={sysVolume}
                    onChange={(e) => setSysVolume(parseFloat(e.target.value))}
                    className="m3-slider w-24"
                    aria-label="Громкость системы"
                  />
                  <span className="w-9 text-[12px] tabular-nums text-[#CAC4D0]">
                    {Math.round(sysVolume * 100)}%
                  </span>
                </div>

                {/* Microphone Track (reversible mute/restore) */}
                {clip.has_mic_track && (
                  <div className="flex items-center gap-2.5">
                    <button
                      type="button"
                      onClick={() => setMicMuted((m) => !m)}
                      className="m3-state inline-flex h-8 items-center gap-1.5 rounded-full border px-3 text-[12.5px] font-medium"
                      style={{
                        backgroundColor: micMuted
                          ? "var(--md-sys-color-error-container)"
                          : "var(--md-sys-color-primary-container)",
                        color: micMuted
                          ? "var(--md-sys-color-on-error-container)"
                          : "var(--md-sys-color-on-primary-container)",
                        borderColor: "transparent",
                      }}
                    >
                      {micMuted ? <MicOff size={14} /> : <Mic size={14} />}
                      {micMuted ? "Микрофон: Выкл" : "Микрофон: Вкл"}
                    </button>

                    <input
                      type="range"
                      min={0}
                      max={3}
                      step={0.05}
                      disabled={micMuted}
                      value={micVolume}
                      onChange={(e) => setMicVolume(parseFloat(e.target.value))}
                      className="m3-slider w-24 disabled:opacity-40"
                      aria-label="Громкость микрофона"
                    />
                    <span className="w-9 text-[12px] tabular-nums text-[#CAC4D0]">
                      {micMuted ? "0%" : `${Math.round(micVolume * 100)}%`}
                    </span>
                  </div>
                )}

                {tracksLoading && (
                  <span className="text-[12px] text-[#CAC4D0]">Разделение дорожек…</span>
                )}
              </div>

              <div className="flex items-center gap-2">
                {clip.has_mic_track && clip.mic_muted && (
                  <button
                    type="button"
                    onClick={() => void handleSaveAudioState(false)}
                    className="m3-state inline-flex h-8 items-center gap-1.5 rounded-full px-3 text-[12.5px] font-medium"
                    style={{
                      backgroundColor: "var(--md-sys-color-primary-container)",
                      color: "var(--md-sys-color-on-primary-container)",
                    }}
                  >
                    <RotateCcw size={13} />
                    Вернуть микрофон
                  </button>
                )}

                {(audioDirty || clip.has_mic_track) && (
                  <button
                    type="button"
                    disabled={!audioDirty}
                    onClick={() => void handleSaveAudioState()}
                    className="m3-state inline-flex h-8 items-center gap-1.5 rounded-full border px-3 text-[12.5px] font-medium"
                    style={{
                      backgroundColor: audioDirty
                        ? "var(--md-sys-color-secondary-container)"
                        : "transparent",
                      color: audioDirty
                        ? "var(--md-sys-color-on-secondary-container)"
                        : "var(--md-sys-color-on-surface-variant)",
                      borderColor: audioDirty
                        ? "transparent"
                        : "var(--md-sys-color-outline-variant)",
                    }}
                  >
                    <Check size={14} />
                    Сохранить состояние звука
                  </button>
                )}
              </div>
            </div>
          </div>

          {/* Action buttons (compact single row) */}
          <div className="flex flex-wrap items-center gap-1.5">
            <button
              type="button"
              disabled={busyAction !== null}
              onClick={() => void runExport("discord")}
              className="m3-state inline-flex h-8 items-center gap-1 whitespace-nowrap rounded-full px-2.5 text-[11.5px] font-semibold"
              style={{
                backgroundColor: "var(--md-sys-color-primary)",
                color: "var(--md-sys-color-on-primary)",
              }}
            >
              <MessageSquareShare size={13} />
              {busyAction === "discord"
                ? "Кодирование…"
                : `Discord (≤${String(discordLimitMb).replace(".", ",")})`}
            </button>

            <button
              type="button"
              disabled={busyAction !== null}
              onClick={() => void runExport("telegram")}
              className="m3-state inline-flex h-8 items-center gap-1 whitespace-nowrap rounded-full px-2.5 text-[11.5px] font-semibold"
              style={{
                backgroundColor: "var(--md-sys-color-primary-container)",
                color: "var(--md-sys-color-on-primary-container)",
              }}
            >
              <Send size={12} />
              {busyAction === "telegram" ? "Кодирование…" : "Telegram"}
            </button>

            <button
              type="button"
              disabled={busyAction !== null}
              onClick={() => void runExport("copy")}
              className="m3-state inline-flex h-8 items-center gap-1 whitespace-nowrap rounded-full border px-2.5 text-[11.5px] font-medium"
              style={{
                backgroundColor: "var(--md-sys-color-surface-container-high)",
                borderColor: "var(--md-sys-color-outline-variant)",
                color: "var(--md-sys-color-on-surface)",
              }}
            >
              <Copy size={12} />
              {busyAction === "copy" ? "Подготовка…" : "Копировать"}
            </button>

            <button
              type="button"
              disabled={busyAction !== null}
              onClick={() => void runExport("save_new")}
              className="m3-state inline-flex h-8 items-center gap-1 whitespace-nowrap rounded-full border px-2.5 text-[11.5px] font-medium"
              style={{
                backgroundColor: "var(--md-sys-color-surface-container-high)",
                borderColor: "var(--md-sys-color-outline-variant)",
                color: "var(--md-sys-color-on-surface)",
              }}
            >
              <Save size={12} />
              {busyAction === "save_new" ? "Сохранение…" : "Новый клип"}
            </button>

            <button
              type="button"
              disabled={busyAction !== null}
              onClick={() => void handleCaptureFrame()}
              className="m3-state inline-flex h-8 items-center gap-1 whitespace-nowrap rounded-full border px-2.5 text-[11.5px] font-medium"
              style={{
                backgroundColor: "var(--md-sys-color-surface-container-high)",
                borderColor: "var(--md-sys-color-outline-variant)",
                color: "var(--md-sys-color-on-surface)",
              }}
            >
              <Camera size={12} />
              Кадр
            </button>

            <button
              type="button"
              disabled={busyAction !== null}
              onClick={() => void runExport("gif")}
              className="m3-state inline-flex h-8 items-center gap-1 whitespace-nowrap rounded-full border px-2.5 text-[11.5px] font-medium"
              style={{
                backgroundColor: "var(--md-sys-color-surface-container-high)",
                borderColor: "var(--md-sys-color-outline-variant)",
                color: "var(--md-sys-color-on-surface)",
              }}
            >
              <Film size={12} />
              {busyAction === "gif" ? "GIF…" : "GIF"}
            </button>

            <button
              type="button"
              disabled={busyAction !== null}
              onClick={() => void handleCompressInPlace()}
              className="m3-state inline-flex h-8 items-center gap-1 whitespace-nowrap rounded-full border px-2.5 text-[11.5px] font-medium"
              style={{
                backgroundColor: "var(--md-sys-color-surface-container-high)",
                borderColor: "var(--md-sys-color-outline-variant)",
                color: "var(--md-sys-color-on-surface)",
              }}
            >
              <Shrink size={12} />
              {busyAction === "compress" ? "Сжатие…" : "Сжать"}
            </button>

            <button
              type="button"
              onClick={() => void ipc.openClipFolder(clip.id)}
              className="m3-state inline-flex h-8 items-center gap-1 whitespace-nowrap rounded-full border px-2.5 text-[11.5px] font-medium"
              style={{
                backgroundColor: "transparent",
                borderColor: "var(--md-sys-color-outline-variant)",
                color: "var(--md-sys-color-on-surface-variant)",
              }}
            >
              <FolderOpen size={12} />
              Папка
            </button>

            <button
              type="button"
              onClick={() => {
                onDelete(clip);
                onClose();
              }}
              className="m3-state ml-auto inline-flex h-8 items-center gap-1 whitespace-nowrap rounded-full px-2.5 text-[11.5px] font-medium"
              style={{
                backgroundColor: "rgba(140, 29, 24, 0.35)",
                color: "var(--md-sys-color-error)",
              }}
            >
              <Trash2 size={12} />
              Удалить
            </button>
          </div>
          </>
          )}
        </div>
      </div>
    </div>
  );
}
