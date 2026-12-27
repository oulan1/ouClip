import { Sparkles, X } from "lucide-react";

interface WhatsNewModalProps {
  version: string;
  notes: string;
  onDismiss: () => void;
}

export function WhatsNewModal({ version, notes, onDismiss }: WhatsNewModalProps) {
  const lines = notes
    .split(/\r?\n/)
    .map((l) => l.trim())
    .filter((l) => l.length > 0 && !l.startsWith("# Changelog"));

  return (
    <div
      className="fixed inset-0 z-[110] flex items-center justify-center p-4 backdrop-blur-sm"
      style={{ backgroundColor: "rgba(10, 8, 14, 0.62)" }}
      role="dialog"
      aria-modal="true"
      aria-labelledby="whats-new-title"
    >
      <div
        className="anim-scale-in w-full max-w-[460px] rounded-[24px] border p-6"
        style={{
          backgroundColor: "var(--md-sys-color-surface-container-high)",
          borderColor: "rgba(208, 188, 255, 0.2)",
          boxShadow: "var(--md-sys-elevation-3)",
        }}
      >
        <div className="flex items-start justify-between gap-3">
          <div className="flex items-center gap-3">
            <div
              className="flex h-10 w-10 items-center justify-center rounded-[14px]"
              style={{
                backgroundColor: "var(--md-sys-color-primary-container)",
                color: "var(--md-sys-color-on-primary-container)",
              }}
            >
              <Sparkles size={20} />
            </div>
            <div>
              <h2
                id="whats-new-title"
                className="text-[17px] font-semibold leading-tight"
                style={{ color: "var(--md-sys-color-on-surface)" }}
              >
                Обновлено до v{version}
              </h2>
              <p
                className="text-[12.5px]"
                style={{ color: "var(--md-sys-color-on-surface-variant)" }}
              >
                Что нового в ouClip
              </p>
            </div>
          </div>

          <button
            type="button"
            onClick={onDismiss}
            aria-label="Закрыть окно обновлений"
            className="m3-state inline-flex h-8 w-8 items-center justify-center rounded-full bg-transparent"
            style={{ color: "var(--md-sys-color-on-surface-variant)" }}
          >
            <X size={18} />
          </button>
        </div>

        <div
          className="m3-scroll mt-4 max-h-[260px] space-y-2 rounded-[16px] p-4 text-[13px] leading-relaxed"
          style={{
            backgroundColor: "var(--md-sys-color-surface-container)",
            color: "var(--md-sys-color-on-surface-variant)",
          }}
        >
          {lines.map((line, i) => {
            if (line.startsWith("## ")) {
              return (
                <div
                  key={i}
                  className="pt-1 font-semibold first:pt-0"
                  style={{ color: "var(--md-sys-color-primary)" }}
                >
                  {line.replace(/^##\s+/, "")}
                </div>
              );
            }
            const clean = line.replace(/^[-*]\s+/, "").replace(/\*\*/g, "");
            return (
              <div key={i} className="flex items-start gap-2">
                <span
                  className="mt-2 h-1.5 w-1.5 shrink-0 rounded-full"
                  style={{ backgroundColor: "var(--md-sys-color-primary)" }}
                />
                <span>{clean}</span>
              </div>
            );
          })}
        </div>

        <div className="mt-5 flex justify-end">
          <button
            type="button"
            onClick={onDismiss}
            className="m3-state inline-flex h-9 items-center rounded-full px-5 text-[13px] font-semibold"
            style={{
              backgroundColor: "var(--md-sys-color-primary)",
              color: "var(--md-sys-color-on-primary)",
            }}
          >
            Скрыть
          </button>
        </div>
      </div>
    </div>
  );
}
