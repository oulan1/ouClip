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

  useEffect(() => {
    let active = true;
    const unsubs: (() => void)[] = [];

    ipc
      .bootstrap()
      .then((data) => {
        if (!active) return;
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
        setLoading(false);
      })
      .catch((err) => {
        if (!active) return;
        pushToast(`Ошибка запуска: ${err}`, "error");
        setLoading(false);
      });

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
  }, [pushToast]);

  const handleUpdateConfig = useCallback(
    (next: AppConfig) => {
      setConfig(next);
      if (saveConfigTimer.current) window.clearTimeout(saveConfigTimer.current);
      saveConfigTimer.current = window.setTimeout(async () => {
        try {
          const warnings = await ipc.saveConfig(next);
          for (const w of warnings) pushToast(w, "error");
        } catch (err) {
          pushToast(`Ошибка сохранения настроек: ${err}`, "error");
        }
      }, 180);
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

  if (loading || !config || !hardware || !status) {
    return (
      <div
        className="flex h-full w-full items-center justify-center text-[14px]"
        style={{
          backgroundColor: "var(--md-sys-color-surface)",
          color: "var(--md-sys-color-on-surface-variant)",
        }}
      >
        Загрузка ouClip…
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
            appVersion={appVersion}
            audioOutputs={audioOutputs}
            audioInputs={audioInputs}
            updateInfo={updateInfo}
            onUpdateConfig={handleUpdateConfig}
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
