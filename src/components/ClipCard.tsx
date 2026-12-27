import { AudioLines, Play, Send, Trash2, MessageSquareShare } from "lucide-react";
import { formatBytes, formatDuration, formatTimeHM, gameAccentColor } from "../lib/format";
import type { ClipMeta } from "../types";

interface ClipCardProps {
  clip: ClipMeta;
  onOpen: (clip: ClipMeta) => void;
  onQuickDiscord: (clip: ClipMeta) => void;
  onQuickTelegram: (clip: ClipMeta) => void;
  onDelete: (clip: ClipMeta) => void;
  busyId: string | null;
}

export function ClipCard({
  clip,
  onOpen,
  onQuickDiscord,
  onQuickTelegram,
  onDelete,
  busyId,
}: ClipCardProps) {
  const [c1, c2] = gameAccentColor(clip.game);
  const isBusy = busyId === clip.id;

  return (
    <article
      className="group relative aspect-video overflow-hidden rounded-[16px] border transition-transform duration-200 will-change-transform hover:-translate-y-0.5"
      style={{
        backgroundColor: "var(--md-sys-color-surface-container-high)",
        borderColor: "rgba(208, 188, 255, 0.08)",
        transitionTimingFunction: "var(--md-sys-motion-easing)",
      }}
    >
      {/* Clean preview surface */}
      <button
        type="button"
        onClick={() => onOpen(clip)}
        aria-label={`Открыть клип ${clip.game} ${formatTimeHM(clip.recorded_at)}`}
        className="relative block h-full w-full bg-transparent p-0 text-left"
      >
        {clip.thumb_url ? (
          <img
            src={clip.thumb_url}
            alt={clip.game}
            draggable={false}
            loading="lazy"
            className="h-full w-full object-cover transition-transform duration-300 group-hover:scale-[1.03]"
            style={{ transitionTimingFunction: "var(--md-sys-motion-easing)" }}
          />
        ) : (
          <div
            className="flex h-full w-full items-center justify-center transition-transform duration-300 group-hover:scale-[1.03]"
            style={{
              background: `linear-gradient(135deg, ${c1} 0%, ${c2} 100%)`,
              transitionTimingFunction: "var(--md-sys-motion-easing)",
            }}
          >
            <div className="flex flex-col items-center gap-1.5 opacity-70">
              <div
                className="flex h-10 w-10 items-center justify-center rounded-full"
                style={{ backgroundColor: "rgba(20, 18, 24, 0.45)" }}
              >
                <Play size={18} fill="currentColor" style={{ color: "var(--md-sys-color-on-primary-container)" }} />
              </div>
              <span className="max-w-[160px] truncate text-[11px] font-medium text-[#EADDFF]">
                {clip.game}
              </span>
            </div>
          </div>
        )}

        {/* Top-left subtle kind/tracks indicator (always clean and minimal) */}
        <div className="pointer-events-none absolute left-2.5 top-2.5 flex items-center gap-1.5">
          {clip.has_mic_track && (
            <span
              title={clip.mic_muted ? "2 дорожки (микрофон выключен)" : "2 дорожки (система + микрофон)"}
              className="inline-flex h-6 items-center gap-1 rounded-full px-2 text-[11px] font-medium backdrop-blur-md"
              style={{
                backgroundColor: "rgba(20, 18, 24, 0.72)",
                color: clip.mic_muted
                  ? "var(--md-sys-color-outline)"
                  : "var(--md-sys-color-primary)",
              }}
            >
              <AudioLines size={12} />
              2
            </span>
          )}
          {clip.kind === "manual" && (
            <span
              className="inline-flex h-6 items-center rounded-full px-2 text-[10.5px] font-medium backdrop-blur-md"
              style={{
                backgroundColor: "rgba(20, 18, 24, 0.72)",
                color: "var(--md-sys-color-tertiary)",
              }}
            >
              REC
            </span>
          )}
        </div>

        {/* Bottom-right duration badge (hidden on hover so quick action pills never overlap) */}
        <span
          className="pointer-events-none absolute bottom-2.5 right-2.5 rounded-full px-2 py-0.5 text-[11.5px] font-semibold tabular-nums backdrop-blur-md transition-opacity duration-150 group-hover:invisible group-hover:opacity-0 group-focus-within:invisible group-focus-within:opacity-0"
          style={{
            backgroundColor: "rgba(15, 13, 19, 0.8)",
            color: "#F2ECF7",
          }}
        >
          {formatDuration(clip.duration_sec)}
        </span>

        {/* Hover darkening veil + metadata */}
        <div
          className="pointer-events-none absolute inset-0 flex flex-col justify-end p-3 opacity-0 transition-opacity duration-200 group-hover:opacity-100 group-focus-within:opacity-100"
          style={{
            background:
              "linear-gradient(180deg, rgba(15,13,19,0.22) 0%, rgba(15,13,19,0.52) 45%, rgba(15,13,19,0.92) 100%)",
            transitionTimingFunction: "var(--md-sys-motion-easing)",
          }}
        >
          <div className="pr-28">
            <div className="truncate text-[13.5px] font-semibold text-[#F4EFF9]">
              {clip.game}
            </div>
            <div className="mt-0.5 flex items-center gap-1.5 whitespace-nowrap text-[11.5px] text-[#CAC4D0]">
              <span>{formatTimeHM(clip.recorded_at)}</span>
              <span>·</span>
              <span className="tabular-nums">{formatBytes(clip.size_bytes)}</span>
              <span>·</span>
              <span className="tabular-nums">{formatDuration(clip.duration_sec)}</span>
            </div>
          </div>
        </div>
      </button>

      {/* Quick 1-click hover actions */}
      <div className="absolute bottom-2.5 right-2.5 z-10 flex items-center gap-1.5 opacity-0 transition-all duration-200 translate-y-1 group-hover:translate-y-0 group-hover:opacity-100 group-focus-within:opacity-100">
        <button
          type="button"
          disabled={isBusy}
          onClick={(e) => {
            e.stopPropagation();
            onQuickDiscord(clip);
          }}
          title="В Discord (≤ лимит МБ)"
          aria-label="Отправить в Discord"
          className="m3-state inline-flex h-7 w-7 items-center justify-center rounded-full border backdrop-blur-md"
          style={{
            backgroundColor: "rgba(96, 68, 168, 0.96)",
            borderColor: "rgba(234, 221, 255, 0.35)",
            color: "#F3ECFF",
          }}
        >
          <MessageSquareShare size={13} />
        </button>
        <button
          type="button"
          disabled={isBusy}
          onClick={(e) => {
            e.stopPropagation();
            onQuickTelegram(clip);
          }}
          title="В Telegram"
          aria-label="Отправить в Telegram"
          className="m3-state inline-flex h-7 w-7 items-center justify-center rounded-full border backdrop-blur-md"
          style={{
            backgroundColor: "rgba(56, 52, 66, 0.96)",
            borderColor: "rgba(230, 224, 233, 0.28)",
            color: "#F4EFF9",
          }}
        >
          <Send size={13} />
        </button>
        <button
          type="button"
          disabled={isBusy}
          onClick={(e) => {
            e.stopPropagation();
            onDelete(clip);
          }}
          title="Удалить"
          aria-label="Удалить клип"
          className="m3-state inline-flex h-7 w-7 items-center justify-center rounded-full border backdrop-blur-md"
          style={{
            backgroundColor: "rgba(155, 36, 30, 0.96)",
            borderColor: "rgba(249, 222, 220, 0.28)",
            color: "#FCE8E6",
          }}
        >
          <Trash2 size={13} />
        </button>
      </div>

      {/* Processing indicator */}
      {isBusy && (
        <div
          className="absolute inset-0 flex items-center justify-center backdrop-blur-sm"
          style={{ backgroundColor: "rgba(20, 18, 24, 0.65)" }}
        >
          <span
            className="rounded-full px-3 py-1 text-[12px] font-medium"
            style={{
              backgroundColor: "var(--md-sys-color-primary-container)",
              color: "var(--md-sys-color-on-primary-container)",
            }}
          >
            Обработка…
          </span>
        </div>
      )}
    </article>
  );
}
