import { useMemo, useState } from "react";
import { Download, FolderOpen, Film, Search, X } from "lucide-react";
import {
  formatBytes,
  formatDateGroupKey,
  formatDateGroupSubtitle,
  formatDateGroupTitle,
} from "../lib/format";
import { ClipCard } from "./ClipCard";
import { M3FilterChip } from "./M3Controls";
import type { CaptureStatus, ClipMeta } from "../types";

interface GalleryViewProps {
  clips: ClipMeta[];
  status: CaptureStatus;
  replayHotkey: string;
  recordHotkey: string;
  onOpenClip: (clip: ClipMeta) => void;
  onQuickDiscord: (clip: ClipMeta) => void;
  onQuickTelegram: (clip: ClipMeta) => void;
  onDeleteClip: (clip: ClipMeta) => void;
  onOpenFolder: () => void;
  onEnsureFfmpeg: () => void;
  busyClipId: string | null;
}

type TypeFilter = "all" | "replay" | "manual";

export function GalleryView({
  clips,
  status,
  replayHotkey,
  recordHotkey,
  onOpenClip,
  onQuickDiscord,
  onQuickTelegram,
  onDeleteClip,
  onOpenFolder,
  onEnsureFfmpeg,
  busyClipId,
}: GalleryViewProps) {
  const [query, setQuery] = useState("");
  const [typeFilter, setTypeFilter] = useState<TypeFilter>("all");
  const [gameFilter, setGameFilter] = useState<string>("all");

  const uniqueGames = useMemo(() => {
    const counts = new Map<string, number>();
    for (const c of clips) {
      counts.set(c.game, (counts.get(c.game) ?? 0) + 1);
    }
    return [...counts.entries()].sort((a, b) => b[1] - a[1]).slice(0, 6);
  }, [clips]);

  const filtered = useMemo(() => {
    const q = query.trim().toLowerCase();
    return clips.filter((c) => {
      if (typeFilter !== "all" && c.kind !== typeFilter) return false;
      if (gameFilter !== "all" && c.game !== gameFilter) return false;
      if (q && !`${c.game} ${c.filename} ${c.process_name}`.toLowerCase().includes(q)) {
        return false;
      }
      return true;
    });
  }, [clips, query, typeFilter, gameFilter]);

  const groupedByDate = useMemo(() => {
    const map = new Map<
      string,
      { key: string; title: string; subtitle: string | null; totalBytes: number; items: ClipMeta[] }
    >();
    for (const c of filtered) {
      const key = formatDateGroupKey(c.recorded_at);
      let grp = map.get(key);
      if (!grp) {
        grp = {
          key,
          title: formatDateGroupTitle(c.recorded_at),
          subtitle: formatDateGroupSubtitle(c.recorded_at),
          totalBytes: 0,
          items: [],
        };
        map.set(key, grp);
      }
      grp.items.push(c);
      grp.totalBytes += c.size_bytes;
    }
    return [...map.values()].sort((a, b) => b.key.localeCompare(a.key));
  }, [filtered]);

  return (
    <div className="m3-scroll h-full px-5 py-4">
      <div className="mx-auto max-w-[1440px] space-y-4 pb-8">
        {/* First-launch ffmpeg banner if missing */}
        {!status.ffmpeg_ready && (
          <div
            className="flex flex-wrap items-center justify-between gap-3 rounded-[20px] border px-5 py-3.5"
            style={{
              backgroundColor: "var(--md-sys-color-primary-container)",
              borderColor: "rgba(208, 188, 255, 0.25)",
              color: "var(--md-sys-color-on-primary-container)",
            }}
          >
            <div className="min-w-0">
              <div className="text-[14px] font-semibold">
                {status.ffmpeg_downloading
                  ? `Скачивание ffmpeg.exe… ${Math.round(status.ffmpeg_download_progress)}%`
                  : "Нужен бинарник ffmpeg.exe для аппаратного захвата"}
              </div>
              <div className="text-[12.5px] opacity-85">
                {status.ffmpeg_downloading
                  ? "Разовая загрузка в %LOCALAPPDATA%\\ouClip\\bin — никаких драйверов и лишних программ"
                  : "Системный ffmpeg не найден. ouClip скачает официальную сборку автоматически."}
              </div>
            </div>
            {!status.ffmpeg_downloading && (
              <button
                type="button"
                onClick={onEnsureFfmpeg}
                className="m3-state inline-flex h-9 items-center gap-2 rounded-full px-4 text-[13px] font-semibold"
                style={{
                  backgroundColor: "var(--md-sys-color-primary)",
                  color: "var(--md-sys-color-on-primary)",
                }}
              >
                <Download size={15} />
                Скачать ffmpeg
              </button>
            )}
          </div>
        )}

        {/* Top search & filters bar */}
        <div className="flex flex-wrap items-center justify-between gap-3">
          <div className="flex flex-wrap items-center gap-2">
            <div
              className="flex h-9 w-[260px] items-center gap-2 rounded-full border px-3.5 transition-colors focus-within:border-[#D0BCFF]"
              style={{
                backgroundColor: "var(--md-sys-color-surface-container-high)",
                borderColor: "var(--md-sys-color-outline-variant)",
              }}
            >
              <Search size={15} style={{ color: "var(--md-sys-color-on-surface-variant)" }} />
              <input
                type="text"
                value={query}
                onChange={(e) => setQuery(e.target.value)}
                placeholder="Поиск по игре или файлу…"
                className="w-full bg-transparent text-[13px] outline-none placeholder:text-[#938F99]"
                style={{ color: "var(--md-sys-color-on-surface)" }}
              />
              {query && (
                <button
                  type="button"
                  onClick={() => setQuery("")}
                  aria-label="Очистить поиск"
                  className="bg-transparent p-0.5"
                  style={{ color: "var(--md-sys-color-on-surface-variant)" }}
                >
                  <X size={13} />
                </button>
              )}
            </div>

            <div className="flex flex-wrap items-center gap-1.5">
              <M3FilterChip selected={typeFilter === "all"} onClick={() => setTypeFilter("all")}>
                Все
              </M3FilterChip>
              <M3FilterChip
                selected={typeFilter === "replay"}
                onClick={() => setTypeFilter("replay")}
              >
                Откаты
              </M3FilterChip>
              <M3FilterChip
                selected={typeFilter === "manual"}
                onClick={() => setTypeFilter("manual")}
              >
                Записи
              </M3FilterChip>

              {uniqueGames.length > 1 && (
                <span
                  className="mx-1 h-4 w-px"
                  style={{ backgroundColor: "var(--md-sys-color-outline-variant)" }}
                />
              )}

              {uniqueGames.length > 1 &&
                uniqueGames.map(([game]) => (
                  <M3FilterChip
                    key={game}
                    selected={gameFilter === game}
                    onClick={() => setGameFilter(gameFilter === game ? "all" : game)}
                  >
                    {game}
                  </M3FilterChip>
                ))}
            </div>
          </div>

          <button
            type="button"
            onClick={onOpenFolder}
            className="m3-state inline-flex h-8 items-center gap-1.5 rounded-full border px-3 text-[12.5px] font-medium"
            style={{
              backgroundColor: "var(--md-sys-color-surface-container)",
              borderColor: "var(--md-sys-color-outline-variant)",
              color: "var(--md-sys-color-on-surface-variant)",
            }}
          >
            <FolderOpen size={14} />
            Папка клипов
          </button>
        </div>

        {/* Date-grouped M3 sections */}
        {groupedByDate.length > 0 ? (
          <div className="space-y-4">
            {groupedByDate.map((group) => (
              <section
                key={group.key}
                className="anim-fade-up rounded-[20px] border p-4 sm:p-5"
                style={{
                  backgroundColor: "var(--md-sys-color-surface-container-low)",
                  borderColor: "rgba(208, 188, 255, 0.06)",
                }}
              >
                <div className="mb-3.5 flex items-baseline justify-between gap-3">
                  <div className="flex items-baseline gap-2.5">
                    <h2
                      className="text-[18px] font-semibold tracking-tight"
                      style={{
                        color: "var(--md-sys-color-on-surface)",
                        fontFamily: "var(--md-sys-font-display)",
                      }}
                    >
                      {group.title}
                    </h2>
                    {group.subtitle && (
                      <span
                        className="text-[12.5px] font-medium"
                        style={{ color: "var(--md-sys-color-primary)" }}
                      >
                        {group.subtitle}
                      </span>
                    )}
                  </div>
                  <span
                    className="text-[12px] tabular-nums"
                    style={{ color: "var(--md-sys-color-on-surface-variant)" }}
                  >
                    {group.items.length} клип. · {formatBytes(group.totalBytes)}
                  </span>
                </div>

                <div className="grid grid-cols-1 gap-3.5 sm:grid-cols-2 lg:grid-cols-3 xl:grid-cols-4">
                  {group.items.map((clip) => (
                    <ClipCard
                      key={clip.id}
                      clip={clip}
                      onOpen={onOpenClip}
                      onQuickDiscord={onQuickDiscord}
                      onQuickTelegram={onQuickTelegram}
                      onDelete={onDeleteClip}
                      busyId={busyClipId}
                    />
                  ))}
                </div>
              </section>
            ))}
          </div>
        ) : (
          <div
            className="flex flex-col items-center justify-center rounded-[24px] border px-6 py-16 text-center"
            style={{
              backgroundColor: "var(--md-sys-color-surface-container-low)",
              borderColor: "var(--md-sys-color-outline-variant)",
            }}
          >
            <div
              className="mb-4 flex h-14 w-14 items-center justify-center rounded-[18px]"
              style={{
                backgroundColor: "var(--md-sys-color-secondary-container)",
                color: "var(--md-sys-color-on-secondary-container)",
              }}
            >
              <Film size={26} />
            </div>
            <h3
              className="text-[16px] font-semibold"
              style={{ color: "var(--md-sys-color-on-surface)" }}
            >
              {clips.length === 0 ? "Пока нет сохранённых клипов" : "По фильтру ничего не найдено"}
            </h3>
            <p
              className="mt-1.5 max-w-md text-[13px] leading-relaxed"
              style={{ color: "var(--md-sys-color-on-surface-variant)" }}
            >
              {clips.length === 0
                ? `Нажми ${replayHotkey} для мгновенного повтора или ${recordHotkey} для ручной записи экрана.`
                : "Попробуй сбросить строку поиска или переключить фильтры."}
            </p>
          </div>
        )}
      </div>
    </div>
  );
}
