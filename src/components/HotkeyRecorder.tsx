import { useEffect, useRef, useState } from "react";
import { Keyboard, X } from "lucide-react";
import { ipc } from "../lib/ipc";

interface HotkeyRecorderProps {
  label: string;
  value: string;
  hasConflict?: boolean;
  onChange: (next: string) => void;
}

function normalizeEventKey(code: string): string | null {
  if (/^F([1-9]|1[0-9]|2[0-4])$/.test(code)) return code;
  if (/^Key([A-Z])$/.test(code)) return code.slice(3);
  if (/^Digit([0-9])$/.test(code)) return code.slice(5);
  if (/^Numpad([0-9])$/.test(code)) return code;
  const map: Record<string, string> = {
    Space: "Space",
    Tab: "Tab",
    Enter: "Enter",
    Insert: "Insert",
    Delete: "Delete",
    Home: "Home",
    End: "End",
    PageUp: "PageUp",
    PageDown: "PageDown",
    ArrowUp: "ArrowUp",
    ArrowDown: "ArrowDown",
    ArrowLeft: "ArrowLeft",
    ArrowRight: "ArrowRight",
    Backquote: "Backquote",
    Minus: "Minus",
    Equal: "Equal",
    BracketLeft: "BracketLeft",
    BracketRight: "BracketRight",
    Backslash: "Backslash",
    Semicolon: "Semicolon",
    Quote: "Quote",
    Comma: "Comma",
    Period: "Period",
    Slash: "Slash",
    NumpadAdd: "NumpadAdd",
    NumpadSubtract: "NumpadSubtract",
    NumpadMultiply: "NumpadMultiply",
    NumpadDivide: "NumpadDivide",
    NumpadDecimal: "NumpadDecimal",
    Pause: "Pause",
    PrintScreen: "PrintScreen",
  };
  return map[code] ?? null;
}

function formatLiveDisplay(combo: string): string {
  if (!combo.trim()) return "Не назначено";
  return combo
    .split("+")
    .map((p) => p.trim())
    .map((p) => {
      if (p.toLowerCase() === "control") return "Ctrl";
      if (p.toLowerCase() === "super") return "Win";
      return p;
    })
    .join(" + ");
}

function modsFromEvent(e: KeyboardEvent): string[] {
  const mods: string[] = [];
  if (e.ctrlKey) mods.push("Ctrl");
  if (e.altKey) mods.push("Alt");
  if (e.shiftKey) mods.push("Shift");
  if (e.metaKey) mods.push("Win");
  return mods;
}

export function HotkeyRecorder({ label, value, hasConflict, onChange }: HotkeyRecorderProps) {
  const [recording, setRecording] = useState(false);
  const [liveMods, setLiveMods] = useState<string[]>([]);
  const rootRef = useRef<HTMLDivElement>(null);
  const committedRef = useRef(false);

  const stopRecording = (restoreHotkeys: boolean) => {
    setRecording(false);
    setLiveMods([]);
    if (restoreHotkeys) {
      void ipc.setHotkeysPaused(false);
    }
  };

  useEffect(() => {
    if (!recording) return;
    committedRef.current = false;
    void ipc.setHotkeysPaused(true);

    const onKeyDown = (e: KeyboardEvent) => {
      e.preventDefault();
      e.stopPropagation();

      if (e.code === "Escape") {
        stopRecording(true);
        return;
      }

      if ((e.code === "Backspace" || e.code === "Delete") && !e.ctrlKey && !e.altKey && !e.shiftKey && !e.metaKey) {
        committedRef.current = true;
        stopRecording(false);
        onChange("");
        return;
      }

      const mods = modsFromEvent(e);
      setLiveMods(mods);

      if (
        e.key === "Control" ||
        e.key === "Alt" ||
        e.key === "Shift" ||
        e.key === "Meta" ||
        e.code.startsWith("Control") ||
        e.code.startsWith("Alt") ||
        e.code.startsWith("Shift") ||
        e.code.startsWith("Meta")
      ) {
        return;
      }

      const mainKey = normalizeEventKey(e.code);
      if (!mainKey) return;

      const combo = [...mods, mainKey].join("+");
      committedRef.current = true;
      setRecording(false);
      setLiveMods([]);
      onChange(combo);
    };

    const onKeyUp = (e: KeyboardEvent) => {
      if (committedRef.current) return;
      e.preventDefault();
      setLiveMods(modsFromEvent(e));
    };

    const onMouseDown = (e: MouseEvent) => {
      if (!rootRef.current?.contains(e.target as Node)) {
        stopRecording(true);
      }
    };

    window.addEventListener("keydown", onKeyDown, true);
    window.addEventListener("keyup", onKeyUp, true);
    document.addEventListener("mousedown", onMouseDown);
    return () => {
      window.removeEventListener("keydown", onKeyDown, true);
      window.removeEventListener("keyup", onKeyUp, true);
      document.removeEventListener("mousedown", onMouseDown);
    };
  }, [recording, onChange]);

  const liveLabel =
    liveMods.length > 0 ? `${liveMods.join(" + ")} + …` : "Нажми клавиши…";

  return (
    <div ref={rootRef} className="flex items-center gap-1.5">
      <span className="text-[12px]" style={{ color: "var(--md-sys-color-on-surface-variant)" }}>
        {label}
      </span>
      <div className="relative flex items-center">
        <button
          type="button"
          onClick={() => (recording ? stopRecording(true) : setRecording(true))}
          aria-pressed={recording}
          aria-label={`Назначить хоткей: ${label}`}
          title={
            recording
              ? "Зажми модификаторы и нажми клавишу (Esc — отмена)"
              : "Нажми, чтобы переназначить комбинацию"
          }
          className="m3-state inline-flex h-8 min-w-[116px] items-center justify-center gap-1.5 rounded-full border px-3 text-[12px] font-semibold whitespace-nowrap"
          style={{
            backgroundColor: recording
              ? "var(--md-sys-color-primary-container)"
              : hasConflict
                ? "rgba(140, 29, 24, 0.36)"
                : "var(--md-sys-color-surface-container-high)",
            borderColor: recording
              ? "var(--md-sys-color-primary)"
              : hasConflict
                ? "var(--md-sys-color-error)"
                : "var(--md-sys-color-outline-variant)",
            color: recording
              ? "var(--md-sys-color-on-primary-container)"
              : hasConflict
                ? "var(--md-sys-color-error)"
                : "var(--md-sys-color-on-surface)",
          }}
        >
          <Keyboard size={12} className="shrink-0 opacity-80" />
          <span>{recording ? liveLabel : formatLiveDisplay(value)}</span>
        </button>

        {!recording && value && (
          <button
            type="button"
            onClick={() => onChange("")}
            aria-label={`Очистить хоткей ${label}`}
            title="Очистить"
            className="ml-1 inline-flex h-6 w-6 items-center justify-center rounded-full bg-transparent opacity-60 transition-opacity hover:opacity-100"
            style={{ color: "var(--md-sys-color-on-surface-variant)" }}
          >
            <X size={12} />
          </button>
        )}
      </div>
    </div>
  );
}
