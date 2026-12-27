import { X } from "lucide-react";
import type { ToastMessage } from "../types";

interface ToastHostProps {
  toasts: ToastMessage[];
  onDismiss: (id: number) => void;
}

export function ToastHost({ toasts, onDismiss }: ToastHostProps) {
  if (toasts.length === 0) return null;

  return (
    <div
      className="pointer-events-none fixed bottom-5 left-1/2 z-[120] flex -translate-x-1/2 flex-col items-center gap-2"
      aria-live="polite"
    >
      {toasts.map((t) => (
        <div
          key={t.id}
          className="pointer-events-auto anim-overlay-in flex max-w-[520px] items-center gap-3 rounded-[14px] border px-4 py-2.5 text-[13px] font-medium"
          style={{
            backgroundColor:
              t.tone === "error"
                ? "var(--md-sys-color-error-container)"
                : "var(--md-sys-color-surface-container-highest)",
            color:
              t.tone === "error"
                ? "var(--md-sys-color-on-error-container)"
                : "var(--md-sys-color-on-surface)",
            borderColor:
              t.tone === "success"
                ? "rgba(159, 224, 166, 0.35)"
                : "rgba(208, 188, 255, 0.18)",
            boxShadow: "var(--md-sys-elevation-2)",
          }}
        >
          <span>{t.text}</span>
          {t.actionLabel && t.onAction && (
            <button
              type="button"
              onClick={() => {
                t.onAction?.();
                onDismiss(t.id);
              }}
              className="m3-state rounded-full px-2.5 py-0.5 text-[12.5px] font-semibold bg-transparent"
              style={{ color: "var(--md-sys-color-primary)" }}
            >
              {t.actionLabel}
            </button>
          )}
          <button
            type="button"
            onClick={() => onDismiss(t.id)}
            aria-label="Закрыть уведомление"
            className="bg-transparent p-0.5 opacity-70 hover:opacity-100"
            style={{ color: "inherit" }}
          >
            <X size={14} />
          </button>
        </div>
      ))}
    </div>
  );
}
