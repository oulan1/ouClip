import { useCallback, useEffect, useRef, useState } from "react";
import { EditorModal } from "./components/EditorModal";
import { GalleryView } from "./components/GalleryView";
import { SettingsView } from "./components/SettingsView";
import { Titlebar } from "./components/Titlebar";
import { ToastHost } from "./components/ToastHost";
import { WhatsNewModal } from "./components/WhatsNewModal";
import { ipc } from "./lib/ipc";
import type {
  AppConfig,
  AudioDeviceInfo,
  CaptureStatus,
  ClipMeta,
  HardwareInfo,
  ToastMessage,
  UpdateInfo,
} from "./types";

export function App() {
  const [loading, setLoading] = useState(true);
  const [bootError, setBootError] = useState<string | null>(null);
  const [activeTab, setActiveTab] = useState<"gallery" | "settings">("gallery");
  const [appVersion, setAppVersion] = useState("1.0.0");
  const [config, setConfig] = useState<AppConfig | null>(null);
  const [hardware, setHardware] = useState<HardwareInfo | null>(null);
  const [status, setStatus] = useState<CaptureStatus | null>(null);
  const [audioOutputs, setAudioOutputs] = useState<AudioDeviceInfo[]>([]);
  const [audioInputs, setAudioInputs] = useState<AudioDeviceInfo[]>([]);
  const [clips, setClips] = useState<ClipMeta[]>([]);
  const [selectedClip, setSelectedClip] = useState<ClipMeta | null>(null);
  const [busyClipId, setBusyClipId] = useState<string | null>(null);

  const [updateInfo, setUpdateInfo] = useState<UpdateInfo | null>(null);
  const [updateProgress, setUpdateProgress] = useState<number | null>(null);

  const [showWhatsNew, setShowWhatsNew] = useState(false);
  const [whatsNewVersion, setWhatsNewVersion] = useState("1.0.0");
  const [whatsNewNotes, setWhatsNewNotes] = useState("");
  const [hotkeyWarnings, setHotkeyWarnings] = useState<string[]>([]);

  const [toasts, setToasts] = useState<ToastMessage[]>([]);
  const toastSeq = useRef(1);
  const saveConfigTimer = useRef<number | null>(null);

  const pushToast = useCallback(
    (
      text: string,
      tone: "default" | "success" | "error" = "default",
      action?: { label: string; onAction: () => void }
    ) => {
      const id = toastSeq.current++;
      setToasts((prev) => [
        ...prev.slice(-2),
        { id, text, tone, actionLabel: action?.label, onAction: action?.onAction },
      ]);
      window.setTimeout(() => {
        setToasts((prev) => prev.filter((t) => t.id !== id));
      }, action ? 6000 : 3500);
    },
    []
  );

  const dismissToast = useCallback((id: number) => {
    setToasts((prev) => prev.filter((t) => t.id !== id));
  }, []);

  const loadBootstrap = useCallback(async (isCancelled: () => boolean) => {
    setLoading(true);
    setBootError(null);
    let lastErr: unknown = null;
    for (let attempt = 0; attempt < 8; attempt++) {
      try {
        const data = await ipc.bootstrap();
        if (isCancelled()) return;
        setAppVersion(data.app_version);
        setConfig(data.config);
        setHardware(data.hardware);
        setStatus(data.status);
        setAudioOutputs(data.audio_outputs);
        setAudioInputs(data.audio_inputs);
        setClips(data.clips);
        setShowWhatsNew(data.show_whats_new);
        setWhatsNewVersion(data.whats_new_version);
        setWhatsNewNotes(data.whats_new_notes);
        setHotkeyWarnings(data.hotkey_warnings ?? []);
        setBootError(null);
        setLoading(false);
        return;
      } catch (err) {
        lastErr = err;
        await new Promise((r) => window.setTimeout(r, 300));
        if (isCancelled()) return;
      }
    }
    if (!isCancelled()) {
      setBootError(String(lastErr ?? "Неизвестная ошибка запуска"));
      setLoading(false);
    }
  }, []);

  useEffect(() => {
    let active = true;
    const unsubs: (() => void)[] = [];

    void loadBootstrap(() => !active);

    ipc
      .on<HardwareInfo>("hardware-updated", (hw) => {
        setHardware(hw);
      })
      .then((u) => unsubs.push(u));

    ipc
      .on<CaptureStatus>("capture-status", (st) => {
        setStatus(st);
      })
      .then((u) => unsubs.push(u));

    ipc
      .on<ClipMeta>("clip-saved", (meta) => {
        setClips((prev) => [meta, ...prev.filter((c) => c.id !== meta.id)]);
      })
      .then((u) => unsubs.push(u));

    ipc
      .on<number>("ffmpeg-progress", (pct) => {
        setStatus((prev) =>
          prev
            ? { ...prev, ffmpeg_downloading: pct < 100, ffmpeg_download_progress: pct }
            : prev
        );
      })
      .then((u) => unsubs.push(u));

    ipc
      .on<UpdateInfo>("update-available", (info) => {
        setUpdateInfo(info);
      })
      .then((u) => unsubs.push(u));

    ipc
      .on<number>("update-progress", (pct) => {
        setUpdateProgress(pct);
      })
      .then((u) => unsubs.push(u));

    ipc
      .on<string>("app-toast", (msg) => {
        pushToast(msg, "error");
      })
      .then((u) => unsubs.push(u));

    // Poll elapsed recording timer smoothly every second while recording.
    const ticker = window.setInterval(() => {
      setStatus((prev) => {
        if (!prev?.recording_active) return prev;
        return { ...prev, recording_elapsed_sec: prev.recording_elapsed_sec + 1 };
      });
    }, 1000);

    return () => {
      active = false;
      window.clearInterval(ticker);
      if (saveConfigTimer.current) window.clearTimeout(saveConfigTimer.current);
      for (const u of unsubs) u();
    };
  }, [loadBootstrap, pushToast]);

  const handleUpdateConfig = useCallback(
    (next: AppConfig) => {
      setConfig(next);
      if (saveConfigTimer.current) window.clearTimeout(saveConfigTimer.current);
      saveConfigTimer.current = window.setTimeout(async () => {
        try {
          const warnings = await ipc.saveConfig(next);
          setHotkeyWarnings(warnings);
          for (const w of warnings) pushToast(w, "error");
        } catch (err) {
          pushToast(`Ошибка сохранения настроек: ${err}`, "error");
        }
      }, 180);
    },
    [pushToast]
  );

  const handleUpdateHotkeys = useCallback(
    async (next: AppConfig) => {
      setConfig(next);
      if (saveConfigTimer.current) window.clearTimeout(saveConfigTimer.current);
      try {
        const warnings = await ipc.saveConfig(next);
        setHotkeyWarnings(warnings);
        if (warnings.length > 0) {
          pushToast(warnings[0], "error");
        } else {
          pushToast("Комбинация сохранена и активна", "success");
        }
      } catch (err) {
        pushToast(`Ошибка сохранения хоткеев: ${err}`, "error");
      }
    },
    [pushToast]
  );

  const handleClipUpdated = useCallback((updated: ClipMeta) => {
    setClips((prev) => prev.map((c) => (c.id === updated.id ? updated : c)));
    setSelectedClip((prev) => (prev?.id === updated.id ? updated : prev));
  }, []);

  const handleNewClipCreated = useCallback((created: ClipMeta) => {
    setClips((prev) => [created, ...prev.filter((c) => c.id !== created.id)]);
  }, []);

  const handleDeleteClip = useCallback(
    async (clip: ClipMeta) => {
      try {
        await ipc.deleteClip(clip.id);
        setClips((prev) => prev.filter((c) => c.id !== clip.id));
        pushToast(`Удалён клип «${clip.game}»`, "default", {
          label: "Отменить",
          onAction: () => {
            void ipc.undoDeleteClip().then((restored) => {
              if (restored) {
                setClips((prev) =>
                  [restored, ...prev].sort((a, b) =>
                    b.recorded_at.localeCompare(a.recorded_at)
                  )
                );
                pushToast("Клип восстановлен", "success");
              }
            });
          },
        });
      } catch (err) {
        pushToast(`Не удалось удалить: ${err}`, "error");
      }
    },
    [pushToast]
  );

  const handleQuickExport = useCallback(
    async (clip: ClipMeta, mode: "discord" | "telegram") => {
      setBusyClipId(clip.id);
      try {
        const res = await ipc.exportClip({
          clip_id: clip.id,
          mode,
          trim_start: 0,
          trim_end: clip.duration_sec,
          crop: null,
          mic_muted: clip.mic_muted,
          sys_volume: clip.sys_volume,
          mic_volume: clip.mic_volume,
          discord_limit_mb: mode === "discord" ? (config?.discord_limit_mb ?? 19.5) : null,
        });
        pushToast(res.message, "success");
      } catch (err) {
        pushToast(`${err}`, "error");
      } finally {
        setBusyClipId(null);
      }
    },
    [config?.discord_limit_mb, pushToast]
  );

  const handleEnsureFfmpeg = useCallback(async () => {
    try {
      const hw = await ipc.ensureFfmpeg();
      setHardware(hw);
      setStatus(await ipc.getStatus());
      pushToast("ffmpeg готов — аппаратный захват активирован", "success");
    } catch (err) {
      pushToast(`Ошибка загрузки ffmpeg: ${err}`, "error");
    }
  }, [pushToast]);

  const handleCheckUpdates = useCallback(async () => {
    try {
      const info = await ipc.checkUpdates();
      setUpdateInfo(info);
      if (info.has_update) {
        pushToast(`Доступна версия v${info.latest_version}! Нажми кнопку в шапке.`, "success");
      } else {
        pushToast("Установлена последняя версия ouClip", "default");
      }
    } catch (err) {
      pushToast(`${err}`, "error");
    }
  }, [pushToast]);

  const handleInstallUpdate = useCallback(async () => {
    if (!updateInfo?.download_url) return;
    setUpdateProgress(0);
    try {
      await ipc.installUpdate(updateInfo);
    } catch (err) {
      setUpdateProgress(null);
      pushToast(`Ошибка обновления: ${err}`, "error");
    }
  }, [updateInfo, pushToast]);

  const handleDismissWhatsNew = useCallback(() => {
    setShowWhatsNew(false);
    void ipc.markWhatsNewSeen();
  }, []);

  if (loading) {
    return (
      <div
        className="flex h-full w-full flex-col items-center justify-center gap-3 text-[14px]"
        style={{
          backgroundColor: "var(--md-sys-color-surface)",
          color: "var(--md-sys-color-on-surface-variant)",
        }}
      >
        <span>Загрузка ouClip…</span>
        <ToastHost toasts={toasts} onDismiss={dismissToast} />
      </div>
    );
  }

  if (bootError || !config || !hardware || !status) {
    return (
      <div
        className="flex h-full w-full flex-col items-center justify-center gap-4 p-6 text-center"
        style={{
          backgroundColor: "var(--md-sys-color-surface)",
          color: "var(--md-sys-color-on-surface)",
        }}
      >
        <div className="text-[16px] font-semibold">Не удалось инициализировать ouClip</div>
        <div
          className="max-w-lg rounded-[14px] border px-4 py-2.5 text-[12.5px]"
          style={{
            backgroundColor: "var(--md-sys-color-error-container)",
            borderColor: "rgba(242, 184, 181, 0.3)",
            color: "var(--md-sys-color-on-error-container)",
          }}
        >
          {bootError ?? "Отсутствуют данные конфигурации"}
        </div>
        <button
          type="button"
          onClick={() => void loadBootstrap(() => false)}
          className="m3-state inline-flex h-9 items-center rounded-full px-5 text-[13px] font-semibold"
          style={{
            backgroundColor: "var(--md-sys-color-primary)",
            color: "var(--md-sys-color-on-primary)",
          }}
        >
          Повторить
        </button>
        <ToastHost toasts={toasts} onDismiss={dismissToast} />
      </div>
    );
  }

  return (
    <div
      className="flex h-full w-full flex-col overflow-hidden"
      style={{ backgroundColor: "var(--md-sys-color-surface)" }}
    >
      <Titlebar
        activeTab={activeTab}
        onTabChange={setActiveTab}
        status={status}
        onSaveReplay={() => void ipc.saveReplay()}
        onToggleRecord={() => void ipc.toggleRecord()}
        onToggleBuffer={() => void ipc.toggleBuffer()}
        updateInfo={updateInfo}
        updateProgress={updateProgress}
        onInstallUpdate={() => void handleInstallUpdate()}
      />

      <main className="min-h-0 flex-1 overflow-hidden">
        {activeTab === "gallery" ? (
          <GalleryView
            clips={clips}
            status={status}
            replayHotkey={config.replay_hotkey}
            recordHotkey={config.record_hotkey}
            onOpenClip={setSelectedClip}
            onQuickDiscord={(c) => void handleQuickExport(c, "discord")}
            onQuickTelegram={(c) => void handleQuickExport(c, "telegram")}
            onDeleteClip={(c) => void handleDeleteClip(c)}
            onOpenFolder={() => void ipc.openClipFolder()}
            onEnsureFfmpeg={() => void handleEnsureFfmpeg()}
            busyClipId={busyClipId}
          />
        ) : (
          <SettingsView
            config={config}
            hardware={hardware}
            status={status}
            appVersion={appVersion}
            audioOutputs={audioOutputs}
            audioInputs={audioInputs}
            updateInfo={updateInfo}
            hotkeyWarnings={hotkeyWarnings}
            onUpdateConfig={handleUpdateConfig}
            onUpdateHotkeys={(next) => void handleUpdateHotkeys(next)}
            onCheckUpdates={handleCheckUpdates}
            onOpenWhatsNew={() => setShowWhatsNew(true)}
            onToast={pushToast}
          />
        )}
      </main>

      {selectedClip && (
        <EditorModal
          clip={selectedClip}
          discordLimitMb={config.discord_limit_mb}
          onClose={() => setSelectedClip(null)}
          onClipUpdated={handleClipUpdated}
          onNewClipCreated={handleNewClipCreated}
          onDelete={(c) => void handleDeleteClip(c)}
          onToast={pushToast}
        />
      )}

      {showWhatsNew && (
        <WhatsNewModal
          version={whatsNewVersion}
          notes={whatsNewNotes}
          onDismiss={handleDismissWhatsNew}
        />
      )}

      <ToastHost toasts={toasts} onDismiss={dismissToast} />
    </div>
  );
}
