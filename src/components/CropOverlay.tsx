import { useRef, useState } from "react";
import { RotateCcw } from "lucide-react";
import type { CropRect } from "../types";

export type CropPreset = "free" | "16:9" | "9:16" | "1:1";

interface CropOverlayProps {
  crop: CropRect;
  onChange: (next: CropRect) => void;
  preset: CropPreset;
  videoAspect: number;
}

type HandleMode = "move" | "nw" | "ne" | "sw" | "se";

export function CropOverlay({ crop, onChange, preset, videoAspect }: CropOverlayProps) {
  const boxRef = useRef<HTMLDivElement>(null);
  const [dragging, setDragging] = useState(false);

  const startDrag = (e: React.PointerEvent, mode: HandleMode) => {
    e.stopPropagation();
    e.preventDefault();
    const container = boxRef.current;
    if (!container) return;
    const rect = container.getBoundingClientRect();
    const startX = e.clientX;
    const startY = e.clientY;
    const origin = { ...crop };
    setDragging(true);

    const targetRatio =
      preset === "16:9"
        ? 16 / 9 / videoAspect
        : preset === "9:16"
          ? 9 / 16 / videoAspect
          : preset === "1:1"
            ? 1 / videoAspect
            : null;

    const onMove = (ev: PointerEvent) => {
      const dx = (ev.clientX - startX) / rect.width;
      const dy = (ev.clientY - startY) / rect.height;

      let { x, y, w, h } = origin;
      if (mode === "move") {
        x = Math.min(Math.max(0, origin.x + dx), 1 - origin.w);
        y = Math.min(Math.max(0, origin.y + dy), 1 - origin.h);
      } else {
        if (mode === "se") {
          w = Math.min(Math.max(0.12, origin.w + dx), 1 - origin.x);
          h = targetRatio ? w / targetRatio : Math.min(Math.max(0.12, origin.h + dy), 1 - origin.y);
          if (y + h > 1) {
            h = 1 - y;
            if (targetRatio) w = h * targetRatio;
          }
        } else if (mode === "sw") {
          const right = origin.x + origin.w;
          w = Math.min(Math.max(0.12, origin.w - dx), right);
          x = right - w;
          h = targetRatio ? w / targetRatio : Math.min(Math.max(0.12, origin.h + dy), 1 - origin.y);
          if (y + h > 1) {
            h = 1 - y;
            if (targetRatio) {
              w = h * targetRatio;
              x = right - w;
            }
          }
        } else if (mode === "ne") {
          const bottom = origin.y + origin.h;
          w = Math.min(Math.max(0.12, origin.w + dx), 1 - origin.x);
          h = targetRatio ? w / targetRatio : Math.min(Math.max(0.12, origin.h - dy), bottom);
          y = bottom - h;
          if (y < 0) {
            y = 0;
            h = bottom;
            if (targetRatio) w = h * targetRatio;
          }
        } else if (mode === "nw") {
          const right = origin.x + origin.w;
          const bottom = origin.y + origin.h;
          w = Math.min(Math.max(0.12, origin.w - dx), right);
          h = targetRatio ? w / targetRatio : Math.min(Math.max(0.12, origin.h - dy), bottom);
          x = right - w;
          y = bottom - h;
          if (y < 0) {
            y = 0;
            h = bottom;
            if (targetRatio) {
              w = h * targetRatio;
              x = right - w;
            }
          }
        }
      }

      onChange({
        x: Math.max(0, Math.min(0.88, x)),
        y: Math.max(0, Math.min(0.88, y)),
        w: Math.max(0.12, Math.min(1, w)),
        h: Math.max(0.12, Math.min(1, h)),
      });
    };

    const onUp = () => {
      setDragging(false);
      window.removeEventListener("pointermove", onMove);
      window.removeEventListener("pointerup", onUp);
    };

    window.addEventListener("pointermove", onMove);
    window.addEventListener("pointerup", onUp);
  };

  return (
    <div ref={boxRef} className="absolute inset-0 z-20 select-none">
      {/* Darkened mask outside crop area using box-shadow */}
      <div
        onPointerDown={(e) => startDrag(e, "move")}
        className={`absolute border-2 ${dragging ? "cursor-grabbing" : "cursor-grab"}`}
        style={{
          left: `${crop.x * 100}%`,
          top: `${crop.y * 100}%`,
          width: `${crop.w * 100}%`,
          height: `${crop.h * 100}%`,
          borderColor: "var(--md-sys-color-primary)",
          boxShadow: "0 0 0 9999px rgba(10, 8, 14, 0.58)",
        }}
      >
        {/* Rule-of-thirds guides */}
        <div className="pointer-events-none absolute inset-0 grid grid-cols-3 grid-rows-3">
          {Array.from({ length: 9 }).map((_, idx) => (
            <div key={idx} className="border border-white/15" />
          ))}
        </div>

        {/* Corner handles */}
        {(["nw", "ne", "sw", "se"] as HandleMode[]).map((corner) => (
          <div
            key={corner}
            onPointerDown={(e) => startDrag(e, corner)}
            className="absolute h-4 w-4 rounded-full border-2"
            style={{
              backgroundColor: "var(--md-sys-color-primary)",
              borderColor: "var(--md-sys-color-surface)",
              left: corner.includes("w") ? -8 : undefined,
              right: corner.includes("e") ? -8 : undefined,
              top: corner.includes("n") ? -8 : undefined,
              bottom: corner.includes("s") ? -8 : undefined,
              cursor: corner === "nw" || corner === "se" ? "nwse-resize" : "nesw-resize",
            }}
          />
        ))}
      </div>
    </div>
  );
}

interface CropToolbarProps {
  preset: CropPreset;
  active: boolean;
  onSelectPreset: (p: CropPreset) => void;
  onReset: () => void;
}

export function CropToolbar({ preset, active, onSelectPreset, onReset }: CropToolbarProps) {
  const presets: { id: CropPreset; label: string }[] = [
    { id: "free", label: "Свободно" },
    { id: "16:9", label: "16:9" },
    { id: "9:16", label: "9:16" },
    { id: "1:1", label: "1:1" },
  ];

  return (
    <div className="flex flex-wrap items-center gap-1.5">
      {presets.map((p) => (
        <button
          key={p.id}
          type="button"
          onClick={() => onSelectPreset(p.id)}
          className="m3-state h-7 rounded-full border px-3 text-[12px] font-medium"
          style={{
            backgroundColor:
              active && preset === p.id
                ? "var(--md-sys-color-primary-container)"
                : "transparent",
            color:
              active && preset === p.id
                ? "var(--md-sys-color-on-primary-container)"
                : "var(--md-sys-color-on-surface-variant)",
            borderColor:
              active && preset === p.id
                ? "transparent"
                : "var(--md-sys-color-outline-variant)",
          }}
        >
          {p.label}
        </button>
      ))}
      <button
        type="button"
        onClick={onReset}
        className="m3-state inline-flex h-7 items-center gap-1 rounded-full px-2.5 text-[12px]"
        style={{ color: "var(--md-sys-color-on-surface-variant)" }}
      >
        <RotateCcw size={12} />
        Сброс
      </button>
    </div>
  );
}
