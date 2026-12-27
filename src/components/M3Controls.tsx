import { useEffect, useRef, useState, type ReactNode } from "react";
import { Check, ChevronDown } from "lucide-react";

interface SwitchProps {
  checked: boolean;
  onChange: (checked: boolean) => void;
  label?: string;
  disabled?: boolean;
}

export function M3Switch({ checked, onChange, label, disabled }: SwitchProps) {
  return (
    <button
      type="button"
      role="switch"
      aria-checked={checked}
      aria-label={label}
      disabled={disabled}
      onClick={() => onChange(!checked)}
      className="relative inline-flex h-[30px] w-[52px] shrink-0 items-center rounded-full border-2 transition-colors duration-200 disabled:opacity-40"
      style={{
        backgroundColor: checked
          ? "var(--md-sys-color-primary)"
          : "var(--md-sys-color-surface-container-highest)",
        borderColor: checked
          ? "var(--md-sys-color-primary)"
          : "var(--md-sys-color-outline)",
      }}
    >
      <span
        className="pointer-events-none block rounded-full transition-all duration-200"
        style={{
          width: checked ? 22 : 16,
          height: checked ? 22 : 16,
          transform: checked ? "translateX(24px)" : "translateX(5px)",
          backgroundColor: checked
            ? "var(--md-sys-color-on-primary)"
            : "var(--md-sys-color-outline)",
          transitionTimingFunction: "var(--md-sys-motion-easing)",
        }}
      />
    </button>
  );
}

interface FilterChipProps {
  selected: boolean;
  onClick: () => void;
  children: ReactNode;
  icon?: ReactNode;
}

export function M3FilterChip({ selected, onClick, children, icon }: FilterChipProps) {
  return (
    <button
      type="button"
      onClick={onClick}
      aria-pressed={selected}
      className="m3-state inline-flex h-8 items-center gap-1.5 rounded-full border px-3.5 text-[13px] font-medium whitespace-nowrap"
      style={{
        backgroundColor: selected
          ? "var(--md-sys-color-secondary-container)"
          : "transparent",
        color: selected
          ? "var(--md-sys-color-on-secondary-container)"
          : "var(--md-sys-color-on-surface-variant)",
        borderColor: selected
          ? "transparent"
          : "var(--md-sys-color-outline-variant)",
      }}
    >
      {icon}
      {children}
    </button>
  );
}

interface SettingRowProps {
  title: string;
  description?: string;
  control: ReactNode;
}

export function SettingRow({ title, description, control }: SettingRowProps) {
  return (
    <div className="flex items-center justify-between gap-4 py-3 first:pt-1 last:pb-1">
      <div className="min-w-0">
        <div
          className="text-[14px] font-medium leading-snug"
          style={{ color: "var(--md-sys-color-on-surface)" }}
        >
          {title}
        </div>
        {description && (
          <div
            className="mt-0.5 text-[12.5px] leading-snug"
            style={{ color: "var(--md-sys-color-on-surface-variant)" }}
          >
            {description}
          </div>
        )}
      </div>
      <div className="shrink-0">{control}</div>
    </div>
  );
}

export interface SelectOption<T extends string | number> {
  value: T;
  label: string;
}

interface M3SelectProps<T extends string | number> {
  value: T;
  options: SelectOption<T>[];
  onChange: (value: T) => void;
  className?: string;
  ariaLabel?: string;
}

export function M3Select<T extends string | number>({
  value,
  options,
  onChange,
  className = "",
  ariaLabel,
}: M3SelectProps<T>) {
  const [open, setOpen] = useState(false);
  const rootRef = useRef<HTMLDivElement>(null);

  useEffect(() => {
    if (!open) return;
    const onPointerDown = (e: MouseEvent) => {
      if (!rootRef.current?.contains(e.target as Node)) {
        setOpen(false);
      }
    };
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape") setOpen(false);
    };
    document.addEventListener("mousedown", onPointerDown);
    document.addEventListener("keydown", onKeyDown);
    return () => {
      document.removeEventListener("mousedown", onPointerDown);
      document.removeEventListener("keydown", onKeyDown);
    };
  }, [open]);

  const current = options.find((o) => o.value === value) ?? options[0];

  return (
    <div ref={rootRef} className={`relative inline-block ${className}`}>
      <button
        type="button"
        aria-haspopup="listbox"
        aria-expanded={open}
        aria-label={ariaLabel}
        onClick={() => setOpen((o) => !o)}
        className="m3-state flex h-9 w-full items-center justify-between gap-2.5 rounded-[12px] border px-3 text-left text-[13px] font-medium"
        style={{
          backgroundColor: open
            ? "var(--md-sys-color-surface-container-highest)"
            : "var(--md-sys-color-surface-container-high)",
          borderColor: open
            ? "var(--md-sys-color-primary)"
            : "var(--md-sys-color-outline-variant)",
          color: "var(--md-sys-color-on-surface)",
        }}
      >
        <span className="truncate">{current?.label ?? ""}</span>
        <ChevronDown
          size={15}
          className={`shrink-0 transition-transform duration-150 ${open ? "rotate-180" : ""}`}
          style={{ color: "var(--md-sys-color-on-surface-variant)" }}
        />
      </button>

      {open && (
        <div
          role="listbox"
          className="anim-scale-in m3-scroll absolute right-0 top-[calc(100%+6px)] z-[100] max-h-[260px] min-w-full rounded-[14px] border p-1"
          style={{
            backgroundColor: "var(--md-sys-color-surface-container-high)",
            borderColor: "rgba(208, 188, 255, 0.22)",
            boxShadow: "var(--md-sys-elevation-3)",
          }}
        >
          {options.map((opt) => {
            const active = opt.value === value;
            return (
              <button
                key={String(opt.value)}
                type="button"
                role="option"
                aria-selected={active}
                onClick={() => {
                  onChange(opt.value);
                  setOpen(false);
                }}
                className="m3-state flex w-full items-center justify-between gap-3 rounded-[10px] px-3 py-2 text-left text-[13px] whitespace-nowrap"
                style={{
                  backgroundColor: active
                    ? "var(--md-sys-color-primary-container)"
                    : "transparent",
                  color: active
                    ? "var(--md-sys-color-on-primary-container)"
                    : "var(--md-sys-color-on-surface)",
                }}
              >
                <span className="truncate">{opt.label}</span>
                {active && <Check size={14} className="shrink-0" />}
              </button>
            );
          })}
        </div>
      )}
    </div>
  );
}
