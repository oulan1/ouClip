import {
  ArrowDownToLine,
  Circle,
  Film,
  Minus,
  Pause,
  Play,
  Settings,
  Square,
  Maximize2,
  X,
  History,
} from "lucide-react";
import { BrandLogo } from "./BrandLogo";
import { formatDuration, humanEncoderLabel } from "../lib/format";
import { ipc } from "../lib/ipc";
import type { CaptureStatus, UpdateInfo } from "../types";

interface TitlebarProps {
  activeTab: "gallery" | "settings";
  onTabChange: (tab: "gallery" | "settings") => void;
  status: CaptureStatus;
  onSaveReplay: () => void;
  onToggleRecord: () => void;
  onToggleBuffer: () => void;
  updateInfo: UpdateInfo | null;
  updateProgress: number | null;
  onInstallUpdate: () => void;
}

export function Titlebar({
  activeTab,
  onTabChange,
  status,
  onSaveReplay,
  onToggleRecord,
  onToggleBuffer,
  updateInfo,
  updateProgress,
  onInstallUpdate,
}: TitlebarProps) {
  const showUpdatePill = updateInfo?.has_update && !!updateInfo.download_url;

  return (
    <header
      data-tauri-drag-region
      className="flex h-12 shrink-0 items-center justify-between border-b px-3"
      style={{
        backgroundColor: "var(--md-sys-color-surface-container-low)",
        borderColor: "var(--md-sys-color-outline-variant)",
      }}
    >
      {/* Left: Brand + Primary Navigation */}
      <div className="flex items-center gap-3" data-tauri-drag-region>
        <div className="flex items-center gap-2 pr-1" data-tauri-drag-region>
          <BrandLogo size={24} />
          <span
            className="text-[15px] font-semibold tracking-tight"
            style={{ color: "var(--md-sys-color-on-surface)" }}
            data-tauri-drag-region
          >
            ouClip
          </span>
        </div>

        <nav
          className="flex items-center gap-1 rounded-full p-0.5"
          style={{ backgroundColor: "var(--md-sys-color-surface-container-high)" }}
          aria-label="Разделы"
        >
          <button
            type="button"
            onClick={() => onTabChange("gallery")}
            className="m3-state inline-flex h-7 items-center gap-1.5 rounded-full px-3 text-[12.5px] font-medium"
            style={{
              backgroundColor:
                activeTab === "gallery"
                  ? "var(--md-sys-color-primary-container)"
                  : "transparent",
              color:
                activeTab === "gallery"
                  ? "var(--md-sys-color-on-primary-container)"
                  : "var(--md-sys-color-on-surface-variant)",
            }}
          >
            <Film size={14} />
            Галерея
          </button>
          <button
            type="button"
            onClick={() => onTabChange("settings")}
            className="m3-state inline-flex h-7 items-center gap-1.5 rounded-full px-3 text-[12.5px] font-medium"
            style={{
              backgroundColor:
                activeTab === "settings"
                  ? "var(--md-sys-color-primary-container)"
                  : "transparent",
              color:
                activeTab === "settings"
                  ? "var(--md-sys-color-on-primary-container)"
                  : "var(--md-sys-color-on-surface-variant)",
            }}
          >
            <Settings size={14} />
            Настройки
          </button>
        </nav>
      </div>

      {/* Center: Compact Live Status Chip + Quick Actions */}
      <div className="flex items-center gap-2">
        <div
          className="flex h-8 items-center gap-2 rounded-full border pl-2.5 pr-1 text-[12px]"
          style={{
            backgroundColor: "var(--md-sys-color-surface-container)",
            borderColor: status.recording_active
              ? "var(--md-sys-color-error)"
              : status.buffer_active
                ? "rgba(208, 188, 255, 0.3)"
                : "var(--md-sys-color-outline-variant)",
          }}
        >
          <button
            type="button"
            onClick={onToggleBuffer}
            title={status.buffer_active ? "Приостановить буфер отката" : "Включить буфер отката"}
            aria-label={status.buffer_active ? "Приостановить буфер отката" : "Включить буфер отката"}
            className="inline-flex items-center gap-1.5 bg-transparent font-medium"
            style={{
              color: status.recording_active
                ? "var(--md-sys-color-error)"
                : status.buffer_active
                  ? "var(--md-sys-color-primary)"
                  : "var(--md-sys-color-on-surface-variant)",
            }}
          >
            <span
              className={`h-2 w-2 rounded-full ${
                status.recording_active || status.buffer_active ? "anim-rec-dot" : ""
              }`}
              style={{
                backgroundColor: status.recording_active
                  ? "var(--md-sys-color-error)"
                  : status.buffer_active
                    ? "var(--md-sys-color-success)"
                    : "var(--md-sys-color-outline)",
              }}
            />
            {status.recording_active ? (
              <span>Запись · {formatDuration(status.recording_elapsed_sec)}</span>
            ) : status.ffmpeg_downloading ? (
              <span>Загрузка ffmpeg {Math.round(status.ffmpeg_download_progress)}%</span>
            ) : status.buffer_active ? (
              <span>
                Откат · {humanEncoderLabel(status.active_encoder)} · {status.fps}
              </span>
            ) : (
              <span>Пауза</span>
            )}
          </button>

          <span
            className="mx-0.5 h-4 w-px"
            style={{ backgroundColor: "var(--md-sys-color-outline-variant)" }}
          />

          <button
            type="button"
            onClick={onToggleBuffer}
            title={status.buffer_active ? "Пауза буфера" : "Старт буфера"}
            aria-label={status.buffer_active ? "Пауза буфера" : "Старт буфера"}
            className="m3-state inline-flex h-6 w-6 items-center justify-center rounded-full bg-transparent"
            style={{ color: "var(--md-sys-color-on-surface-variant)" }}
          >
            {status.buffer_active ? <Pause size={13} /> : <Play size={13} />}
          </button>

          <button
            type="button"
            onClick={onSaveReplay}
            disabled={!status.buffer_active && status.buffer_duration_sec < 1}
            title="Сохранить откат (Alt + F10)"
            aria-label="Сохранить откат"
            className="m3-state inline-flex h-6 items-center gap-1 rounded-full px-2 text-[11.5px] font-medium"
            style={{
              backgroundColor: "var(--md-sys-color-secondary-container)",
              color: "var(--md-sys-color-on-secondary-container)",
            }}
          >
            <History size={12} />
            Откат
          </button>

          <button
            type="button"
            onClick={onToggleRecord}
            title={status.recording_active ? "Остановить запись (Alt + F9)" : "Начать запись (Alt + F9)"}
            aria-label={status.recording_active ? "Остановить запись" : "Начать запись"}
            className="m3-state inline-flex h-6 items-center gap-1 rounded-full px-2 text-[11.5px] font-medium"
            style={{
              backgroundColor: status.recording_active
                ? "var(--md-sys-color-error-container)"
                : "transparent",
              color: status.recording_active
                ? "var(--md-sys-color-on-error-container)"
                : "var(--md-sys-color-on-surface)",
            }}
          >
            {status.recording_active ? (
              <>
                <Square size={10} fill="currentColor" />
                Стоп
              </>
            ) : (
              <>
                <Circle size={10} style={{ color: "var(--md-sys-color-error)" }} fill="currentColor" />
                Запись
              </>
            )}
          </button>
        </div>

        {/* Dynamic Update Pill (visible only when newer GitHub Release exists) */}
        {showUpdatePill && updateInfo && (
          <button
            type="button"
            disabled={updateProgress !== null}
            onClick={onInstallUpdate}
            className="m3-state anim-scale-in inline-flex h-8 items-center gap-1.5 rounded-full px-3 text-[12px] font-semibold"
            style={{
              backgroundColor: "var(--md-sys-color-primary)",
              color: "var(--md-sys-color-on-primary)",
            }}
          >
            <ArrowDownToLine size={14} />
            {updateProgress !== null
              ? `Обновление ${updateProgress}%`
              : `Обновить v${updateInfo.latest_version}`}
          </button>
        )}
      </div>

      {/* Right: Window controls */}
      <div className="flex items-center gap-0.5">
        <button
          type="button"
          onClick={() => ipc.minimize()}
          aria-label="Свернуть"
          title="Свернуть"
          className="m3-state inline-flex h-8 w-8 items-center justify-center rounded-full bg-transparent"
          style={{ color: "var(--md-sys-color-on-surface-variant)" }}
        >
          <Minus size={15} />
        </button>
        <button
          type="button"
          onClick={() => ipc.toggleMaximize()}
          aria-label="Развернуть или восстановить"
          title="Развернуть / Восстановить"
          className="m3-state inline-flex h-8 w-8 items-center justify-center rounded-full bg-transparent"
          style={{ color: "var(--md-sys-color-on-surface-variant)" }}
        >
          <Maximize2 size={13} />
        </button>
        <button
          type="button"
          onClick={() => ipc.hideToTray()}
          aria-label="Свернуть в трей"
          title="Свернуть в трей"
          className="m3-state inline-flex h-8 w-8 items-center justify-center rounded-full bg-transparent hover:!text-[#F9DEDC] hover:!bg-[#8C1D18]"
          style={{ color: "var(--md-sys-color-on-surface-variant)" }}
        >
          <X size={16} />
        </button>
      </div>
    </header>
  );
}
