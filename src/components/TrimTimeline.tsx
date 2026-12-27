import { useRef } from "react";
import { formatDurationPrecise } from "../lib/format";

interface TrimTimelineProps {
  duration: number;
  currentTime: number;
  trimStart: number;
  trimEnd: number;
  onChangeStart: (t: number) => void;
  onChangeEnd: (t: number) => void;
  onSeek: (t: number) => void;
}

export function TrimTimeline({
  duration,
  currentTime,
  trimStart,
  trimEnd,
  onChangeStart,
  onChangeEnd,
  onSeek,
}: TrimTimelineProps) {
  const trackRef = useRef<HTMLDivElement>(null);
  const safeDur = Math.max(0.1, duration);

  const ratioFromClientX = (clientX: number) => {
    const el = trackRef.current;
    if (!el) return 0;
    const rect = el.getBoundingClientRect();
    return Math.max(0, Math.min(1, (clientX - rect.left) / rect.width));
  };

  const startScrub = (e: React.PointerEvent, kind: "playhead" | "start" | "end") => {
    e.preventDefault();
    e.stopPropagation();

    const apply = (clientX: number) => {
      const t = ratioFromClientX(clientX) * safeDur;
      if (kind === "start") {
        const next = Math.min(t, trimEnd - 0.3);
        onChangeStart(Math.max(0, next));
        onSeek(Math.max(0, next));
      } else if (kind === "end") {
        const next = Math.max(t, trimStart + 0.3);
        onChangeEnd(Math.min(safeDur, next));
        onSeek(Math.min(safeDur, next));
      } else {
        onSeek(t);
      }
    };

    apply(e.clientX);
    const onMove = (ev: PointerEvent) => apply(ev.clientX);
    const onUp = () => {
      window.removeEventListener("pointermove", onMove);
      window.removeEventListener("pointerup", onUp);
    };
    window.addEventListener("pointermove", onMove);
    window.addEventListener("pointerup", onUp);
  };

  const startPct = (trimStart / safeDur) * 100;
  const endPct = (trimEnd / safeDur) * 100;
  const playPct = (Math.max(0, Math.min(safeDur, currentTime)) / safeDur) * 100;

  return (
    <div className="space-y-1.5">
      <div
        ref={trackRef}
        onPointerDown={(e) => startScrub(e, "playhead")}
        className="relative h-10 cursor-pointer rounded-[12px] border"
        style={{
          backgroundColor: "var(--md-sys-color-surface-container-highest)",
          borderColor: "var(--md-sys-color-outline-variant)",
        }}
      >
        {/* Subtle decorative filmstrip ticks */}
        <div className="pointer-events-none absolute inset-0 flex items-center justify-between px-2 opacity-20">
          {Array.from({ length: 32 }).map((_, i) => (
            <div
              key={i}
              className="w-[2px] rounded-full"
              style={{
                height: i % 4 === 0 ? "58%" : "30%",
                backgroundColor: "var(--md-sys-color-on-surface-variant)",
              }}
            />
          ))}
        </div>

        {/* Dimmed trimmed-out edges */}
        <div
          className="pointer-events-none absolute inset-y-0 left-0 rounded-l-[11px]"
          style={{
            width: `${startPct}%`,
            backgroundColor: "rgba(15, 13, 19, 0.72)",
          }}
        />
        <div
          className="pointer-events-none absolute inset-y-0 right-0 rounded-r-[11px]"
          style={{
            width: `${Math.max(0, 100 - endPct)}%`,
            backgroundColor: "rgba(15, 13, 19, 0.72)",
          }}
        />

        {/* Selected segment highlight */}
        <div
          className="pointer-events-none absolute inset-y-0 border-y-2"
          style={{
            left: `${startPct}%`,
            width: `${Math.max(0, endPct - startPct)}%`,
            borderColor: "var(--md-sys-color-primary)",
            backgroundColor: "rgba(208, 188, 255, 0.14)",
          }}
        />

        {/* Playhead (hidden thumb while resting flush on trim handles) */}
        <div
          className="pointer-events-none absolute inset-y-0 z-10 w-[2px]"
          style={{
            left: `${playPct}%`,
            backgroundColor: "#FFFFFF",
            opacity: playPct <= startPct + 0.6 || playPct >= endPct - 0.6 ? 0.0 : 1,
          }}
        >
          <div
            className="absolute -top-1 left-1/2 h-2.5 w-2.5 -translate-x-1/2 rounded-full"
            style={{ backgroundColor: "#FFFFFF" }}
          />
        </div>

        {/* Left Trim Handle */}
        <button
          type="button"
          aria-label="Начало обрезки"
          onPointerDown={(e) => startScrub(e, "start")}
          className="absolute inset-y-[-2px] z-20 flex w-3.5 -translate-x-1/2 cursor-ew-resize items-center justify-center rounded-l-[8px]"
          style={{
            left: `${startPct}%`,
            backgroundColor: "var(--md-sys-color-primary)",
          }}
        >
          <span className="h-4 w-[2px] rounded-full bg-[#381E72]" />
        </button>

        {/* Right Trim Handle */}
        <button
          type="button"
          aria-label="Конец обрезки"
          onPointerDown={(e) => startScrub(e, "end")}
          className="absolute inset-y-[-2px] z-20 flex w-3.5 -translate-x-1/2 cursor-ew-resize items-center justify-center rounded-r-[8px]"
          style={{
            left: `${endPct}%`,
            backgroundColor: "var(--md-sys-color-primary)",
          }}
        >
          <span className="h-4 w-[2px] rounded-full bg-[#381E72]" />
        </button>
      </div>

      <div
        className="flex items-center justify-between text-[12px] tabular-nums"
        style={{ color: "var(--md-sys-color-on-surface-variant)" }}
      >
        <span>Начало: {formatDurationPrecise(trimStart)}</span>
        <span style={{ color: "var(--md-sys-color-primary)" }} className="font-medium">
          Отрезок: {formatDurationPrecise(Math.max(0, trimEnd - trimStart))}
        </span>
        <span>Конец: {formatDurationPrecise(trimEnd)}</span>
      </div>
    </div>
  );
}
